//! Builtin transport adapter — subscribe model with per-subscriber
//! concurrency and fifo mode, built on top of the worker's own
//! [`QueueStore`].
//!
//! Ported from the engine builtin `iii-queue` worker:
//! - `engine/src/workers/queue/adapters/builtin/adapter.rs` (the
//!   `QueueAdapter` impl, `FunctionHandler`, `SubscriptionConfig` mapping).
//! - `engine/src/builtins/queue.rs` (`QueueConfig` defaults, the
//!   `Worker`/`FifoWorker`/`GroupedFifoWorker` consumer loops).
//!
//! Consumers are event-driven, not polled (a deliberate departure from the
//! engine's `poll_interval_ms` loops): a consumer that finds its queue empty
//! parks on the store's [`QueueStore::ready_signal`] — fired by enqueue,
//! retrying nack, requeue, and redrive — and, when a retry backoff is
//! pending, on a one-shot timer for exactly that job's due time
//! ([`QueueStore::next_ready_delay`]). The signal's `Notified` future is
//! enabled before the `dequeue` that comes back empty, so a job enqueued in
//! between is never missed.
//!
//! Fan-out model (matches the engine exactly — see
//! `engine/src/workers/queue/adapters/builtin/adapter.rs:196-337`):
//! - Each `(topic, id)` subscription gets its own internal queue named
//!   `format!("{topic}::{id}")`; `topic_subscriptions` tracks which
//!   subscription ids the topic routes to: every subscription with a
//!   consumer, and every unsubscribed one within its retention (see
//!   `unsubscribe`). A file-backed store keeps the map, and a restarted worker
//!   routes by it until its subscribers are back
//!   ([`BuiltinAdapter::restore_routes`]).
//! - `enqueue` pushes a **separate copy** of the message onto every
//!   subscription's internal queue when the topic has subscribers
//!   (`adapter.rs:203-215`, broadcast — N subscribers each receive every
//!   message, they do not compete for one shared queue); with no
//!   subscribers it enqueues straight onto the bare topic name
//!   (`adapter.rs:216-218`), where it sits until a subscriber later
//!   attaches (same buffering behavior as the engine).
//! - `redrive_dlq`, `redrive_dlq_message`, `discard_dlq_message`,
//!   `dlq_count`/`topic_stats`, and `dlq_peek` all resolve a bare topic
//!   name the same way: if it has subscribers, operate on/aggregate over
//!   every subscriber's internal queue (`adapter.rs:310-384,586-637`);
//!   otherwise operate on the bare topic directly. This lets service
//!   functions and operators keep passing the bare topic name for these
//!   ops regardless of how many subscribers exist.
//! - `list_topics` mirrors `adapter.rs:558-584`: topics are enumerated
//!   from the subscription registry (`topic_subscriptions`), not by scanning
//!   every key the store happens to hold — a topic that only ever had a
//!   bare, subscriber-less `enqueue` does not appear (same as the engine).
//!
//! Deliberate deviations from the engine port:
//! - No `GroupedFifoWorker` (fifo + concurrency > 1, partitioned by
//!   `job.group_id`). This store's `Job` carries no group id, so fifo mode
//!   always processes strictly one job at a time regardless of the
//!   configured concurrency.
//! - Retries reuse [`QueueStore::nack_job`] (which already implements the
//!   engine's exponential backoff and DLQ-at-exhaustion) instead of the
//!   engine's `FifoWorker`, which retries a failed job in-place, blocking
//!   its single worker slot until it succeeds or is exhausted. Using
//!   `nack` for both modes means a retried fifo job goes back into the
//!   shared queue with a delay and may be interleaved with newer arrivals,
//!   rather than blocking the whole subscription on one job. Fifo
//!   *ordering* for jobs that succeed on their first attempt is unaffected
//!   (the consumer is single-threaded and never dequeues the next job before
//!   the current one is acked or nacked).
//! - Duplicate `(topic, id)` subscriptions warn and no-op instead of
//!   silently replacing the old subscription's map entry and leaking its
//!   consumer task (the actual, un-guarded, engine builtin behavior).
//!   Redis and RabbitMQ adapters in the engine already guard this way;
//!   this port applies the same guard to the builtin adapter to preserve
//!   the "one subscription per (topic, id)" invariant.

use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::Duration;

use anyhow::Context;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::futures::Notified;
use tokio::sync::oneshot::error::TryRecvError;
use tokio::sync::{Mutex, OwnedSemaphorePermit, RwLock, Semaphore, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::Instant;

use crate::adapter::{
    FixData, Found, FunctionQueueConfig, LeftBehind, QueueAdapter, QueueMessage, Stage, TopicInfo,
};
use crate::fx::OnMessage;
use crate::store::{Job, Look, QueueStore, TopicRoutes, TopicStats};
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber, topic_of};
use crate::tries::{self, Delivery, Try};
use iii_sdk::fx::{Call, Fx};

/// `engine/src/builtins/queue.rs` `QueueConfig::default()` (max_attempts).
const DEFAULT_MAX_RETRIES: u32 = 3;
/// `engine/src/builtins/queue.rs` `QueueConfig::default()` (backoff_ms).
const DEFAULT_BACKOFF_MS: u64 = 1000;
/// `engine/src/builtins/queue.rs` `QueueConfig::default()` (concurrency).
const DEFAULT_CONCURRENCY: u32 = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Concurrent,
    Fifo,
}

/// Per-subscription settings resolved from [`SubscriberQueueConfig`],
/// shared (read-only) across a subscription's consumer task(s).
struct PollerConfig {
    /// The internal queue this subscription's consumer reads from —
    /// `format!("{topic}::{id}")`, not the bare topic name (see
    /// the module doc's fan-out model).
    queue_name: String,
    /// The `queue::on-message` observer each message goes to.
    subscriber: Subscriber,
    max_retries: u32,
    backoff_ms: u64,
}

/// A tracked `(topic, id)` subscription and its consumer task.
struct Subscription {
    cancel: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

/// An unsubscribed `(topic, id)` whose queue the topic still routes to,
/// until `deadline`, when `timer` stops the routing.
struct Retention {
    /// Tells this retention's timer apart from an earlier one for the same
    /// `(topic, id)`.
    generation: u64,
    deadline: Instant,
    timer: JoinHandle<Option<()>>,
}

type SubscriptionKey = (String, String);

/// Builtin transport adapter: subscriptions are backed by in-process,
/// event-driven consumer tasks over the worker's [`QueueStore`].
pub struct BuiltinAdapter {
    store: Arc<dyn QueueStore>,
    invoker: Arc<dyn Invoker>,
    /// The subscriptions with a consumer. Lock order: `subscriptions`,
    /// `retained`, `saving_routes`, `topic_subscriptions`.
    subscriptions: Mutex<HashMap<SubscriptionKey, Subscription>>,
    /// topic -> set of subscription ids the topic routes to. Resolves a bare
    /// topic name to its subscribers' internal queue names
    /// (`format!("{topic}::{id}")`) for fan-out enqueue and all DLQ/stat ops.
    topic_subscriptions: Arc<Mutex<TopicRoutes>>,
    /// Held while the routes are written to the store ([`save_routes`]).
    /// `true` after a write that failed.
    saving_routes: Arc<Mutex<bool>>,
    /// The unsubscribed subscriptions the topic still routes to, until their
    /// retention ends.
    retained: Arc<Mutex<HashMap<SubscriptionKey, Retention>>>,
    retention_counter: AtomicU64,
    function_queue_configs: RwLock<HashMap<String, FunctionQueueConfig>>,
    function_deliveries: Arc<Mutex<HashMap<u64, Arc<FunctionDelivery>>>>,
    // Serializes stop/recovery batches. Never held by ACK/NACK, which take
    // only a delivery's operation lock after releasing the deliveries map.
    function_consumers: Arc<Mutex<Vec<FunctionConsumerHandle>>>,
    delivery_counter: Arc<AtomicU64>,
    consumer_counter: AtomicU64,
    /// Why the deliveries about to be NACKed failed, until their NACK keeps
    /// it with the job.
    failures: Mutex<HashMap<u64, Vec<Try>>>,
}

#[derive(Debug)]
struct FunctionDelivery {
    delivery_id: u64,
    consumer_id: u64,
    queue_name: String,
    job: Job,
    backoff_ms: u64,
    _permit: OwnedSemaphorePermit,
    operation: Mutex<()>,
    settled: AtomicBool,
}

struct FunctionConsumerHandle {
    queue_name: String,
    state: Arc<FunctionConsumerState>,
    task: JoinHandle<()>,
}

struct FunctionConsumerState {
    consumer_id: u64,
    // Set before natural rx-drop cleanup; aborted tasks are identified by
    // their finished handle. Neither kind can produce another delivery.
    stopped: AtomicBool,
}

#[derive(Debug, Serialize, Deserialize)]
struct FunctionQueueEnvelope {
    function_id: String,
    data: Value,
    message_id: String,
    max_retries: u32,
    backoff_ms: u64,
    traceparent: Option<String>,
    baggage: Option<String>,
    #[serde(default)]
    namespace: Option<String>,
    priority: Option<u8>,
}

/// What every [`FunctionQueueEnvelope`] has, and what it may have.
const ENVELOPE_ALWAYS: [&str; 5] = [
    "function_id",
    "data",
    "message_id",
    "max_retries",
    "backoff_ms",
];
const ENVELOPE_MAYBE: [&str; 4] = ["traceparent", "baggage", "namespace", "priority"];

/// Whether a payload looks like a named queue's envelope. Anybody can publish
/// one that does: whether a job is a call is what [`Job::is_call`] says.
pub(crate) fn has_envelope(payload: &Value) -> bool {
    payload.as_object().is_some_and(|fields| {
        ENVELOPE_ALWAYS
            .iter()
            .all(|name| fields.contains_key(*name))
    })
}

/// Whether a payload nobody says is a named queue's is one's envelope, and
/// nothing else that looks like it.
pub(crate) fn is_envelope(payload: &Value) -> bool {
    has_envelope(payload)
        && payload.as_object().is_some_and(|fields| {
            fields.keys().all(|name| {
                let name = name.as_str();
                ENVELOPE_ALWAYS.contains(&name) || ENVELOPE_MAYBE.contains(&name)
            })
        })
}

/// Why a published message that is in the named queue `queue` runs nothing.
fn published_to_a_queue(queue: &str) -> String {
    format!("It was published to '{queue}', which is a named queue: it names no function to run")
}

/// The internal queue name a subscription's messages, acks/nacks, and DLQ
/// entries live under.
fn internal_queue_name(topic: &str, subscription_id: &str) -> String {
    format!("{topic}::{subscription_id}")
}

/// An instant no retention reaches, for a `retain` too long to add to `now`.
fn far_future(now: Instant) -> Instant {
    now + Duration::from_secs(86_400 * 365 * 30)
}

/// The topic stops routing to the subscription `id`'s queue.
fn stop_routing(routes: &mut TopicRoutes, topic: &str, id: &str) {
    if let Some(subscription_ids) = routes.get_mut(topic) {
        subscription_ids.remove(id);
        if subscription_ids.is_empty() {
            routes.remove(topic);
        }
    }
}

/// Keep the routes for the next process. Called after each change of `routes`
/// (`changed`), and again at a later call when the last write failed,
/// one write at a time and each of the routes as they are then, so the last
/// write holds the last change.
async fn save_routes(
    store: &dyn QueueStore,
    routes: &Mutex<TopicRoutes>,
    saving: &Mutex<bool>,
    changed: bool,
) {
    let mut unsaved = saving.lock().await;
    if !changed && !*unsaved {
        return;
    }
    let routes = routes.lock().await.clone();
    let saved = store.save_routes(&routes).await;
    *unsaved = saved.is_err();
    if let Err(error) = saved {
        tracing::error!(error = %error, "the topics' subscribers were not saved: until they are, a restart of the queue worker does not know the latest of them");
    }
}

/// At `deadline`, stop routing to the retained subscription `key`, unless a
/// subscribe or a later unsubscribe replaced this retention meanwhile. Both
/// maps change under both locks, with no await in between, so an abort never
/// leaves one updated without the other.
async fn end_retention(
    deadline: Instant,
    key: SubscriptionKey,
    generation: u64,
    retained: Weak<Mutex<HashMap<SubscriptionKey, Retention>>>,
    routes: Arc<Mutex<TopicRoutes>>,
    store: Arc<dyn QueueStore>,
    saving: Arc<Mutex<bool>>,
) -> Option<()> {
    tokio::time::sleep_until(deadline).await;
    // Gone with its adapter: the routes are another adapter's to write.
    let retained = retained.upgrade()?;
    {
        let mut retained = retained.lock().await;
        if retained.get(&key).map(|retention| retention.generation) != Some(generation) {
            return None;
        }
        let mut routes = routes.lock().await;
        retained.remove(&key);
        stop_routing(&mut routes, &key.0, &key.1);
    }
    save_routes(store.as_ref(), &routes, &saving, true).await;
    tracing::debug!(topic = %key.0, id = %key.1, "Retention ended; the topic stops routing to the subscription's queue");
    Some(())
}

impl BuiltinAdapter {
    pub fn new(store: Arc<dyn QueueStore>, invoker: Arc<dyn Invoker>) -> Self {
        Self {
            store,
            invoker,
            subscriptions: Mutex::new(HashMap::new()),
            topic_subscriptions: Arc::new(Mutex::new(TopicRoutes::new())),
            saving_routes: Arc::new(Mutex::new(false)),
            retained: Arc::new(Mutex::new(HashMap::new())),
            retention_counter: AtomicU64::new(1),
            function_queue_configs: RwLock::new(HashMap::new()),
            function_deliveries: Arc::new(Mutex::new(HashMap::new())),
            function_consumers: Arc::new(Mutex::new(Vec::new())),
            delivery_counter: Arc::new(AtomicU64::new(1)),
            consumer_counter: AtomicU64::new(1),
            failures: Mutex::new(HashMap::new()),
        }
    }

    /// Route each topic to the queues it routed to when the last process ended,
    /// for `retain`. The queue worker restarts apart from its subscribers, so a
    /// message can be published before they are back: it waits in their queues,
    /// where a subscribe of the same `(topic, id)` finds it. One that does not
    /// come back within `retain` is treated as unsubscribed.
    pub async fn restore_routes(&self, retain: Duration) -> anyhow::Result<()> {
        let saved = self.store.saved_routes().await?;
        let mut retained = self.retained.lock().await;
        for (topic, ids) in &saved {
            for id in ids {
                self.retain_route(&mut retained, (topic.clone(), id.clone()), retain);
            }
        }
        *self.topic_subscriptions.lock().await = saved;
        Ok(())
    }

    /// Start the time `retain` after which the topic stops routing to the
    /// subscription `key`, in place of one that ends later.
    fn retain_route(
        &self,
        retained: &mut HashMap<SubscriptionKey, Retention>,
        key: SubscriptionKey,
        retain: Duration,
    ) {
        let now = Instant::now();
        let deadline = now.checked_add(retain).unwrap_or_else(|| far_future(now));
        if retained
            .get(&key)
            .is_some_and(|retention| retention.deadline <= deadline)
        {
            return;
        }
        if let Some(retention) = retained.remove(&key) {
            retention.timer.abort();
        }
        let generation = self.retention_counter.fetch_add(1, Ordering::SeqCst);
        let timer = tokio::spawn(end_retention(
            deadline,
            key.clone(),
            generation,
            Arc::downgrade(&self.retained),
            Arc::clone(&self.topic_subscriptions),
            Arc::clone(&self.store),
            Arc::clone(&self.saving_routes),
        ));
        retained.insert(
            key,
            Retention {
                generation,
                deadline,
                timer,
            },
        );
    }

    async fn save_routes(&self, changed: bool) {
        save_routes(
            self.store.as_ref(),
            &self.topic_subscriptions,
            &self.saving_routes,
            changed,
        )
        .await;
    }

    /// The store queues a topic name covers: one per subscription, plus the
    /// bare name, which holds a function queue of the same name and what was
    /// published while the topic had no subscriber.
    async fn store_queues(&self, topic: &str) -> Vec<String> {
        let subscription_ids = self.topic_subscriptions.lock().await.get(topic).cloned();
        subscription_ids
            .unwrap_or_default()
            .iter()
            .map(|subscription_id| internal_queue_name(topic, subscription_id))
            .chain(std::iter::once(topic.to_string()))
            .collect()
    }
}

#[async_trait]
impl QueueAdapter for BuiltinAdapter {
    fn function_queues(
        self: std::sync::Arc<Self>,
    ) -> Option<std::sync::Arc<dyn crate::adapter::FunctionQueues>> {
        Some(self)
    }

    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        _traceparent: Option<String>,
        _baggage: Option<String>,
    ) -> anyhow::Result<()> {
        // This store's `Job` carries no trace context yet, so traceparent/
        // baggage are accepted (for trait parity) but dropped.
        //
        // Fan-out mirrors `adapter.rs:196-219`: a topic with subscribers
        // gets a separate copy pushed onto EACH subscriber's own internal
        // queue (broadcast); a topic with none enqueues straight onto the
        // bare topic name.
        // Snapshot the routing set and release the adapter-wide lock BEFORE
        // touching the store: a FileStore enqueue is blocking file I/O, and
        // one slow disk write must delay this topic only, not every publish
        // and un/subscribe on the worker.
        let subscription_ids = self.topic_subscriptions.lock().await.get(topic).cloned();
        match subscription_ids {
            Some(subscription_ids) if !subscription_ids.is_empty() => {
                for (stored, subscription_id) in subscription_ids.iter().enumerate() {
                    let queue_name = internal_queue_name(topic, subscription_id);
                    // The publisher sends the message again, so the first
                    // failure ends the fan-out: fewer subscriptions get it twice.
                    self.store
                        .enqueue(&queue_name, data.clone())
                        .await
                        .with_context(|| {
                            format!(
                                "the message was stored for {stored} of the {} subscribers of topic '{topic}'",
                                subscription_ids.len()
                            )
                        })?;
                }
            }
            _ => {
                self.store
                    .enqueue(topic, data)
                    .await
                    .with_context(|| format!("the message was not stored on topic '{topic}'"))?;
            }
        }
        Ok(())
    }

    async fn subscribe(
        &self,
        topic: &str,
        id: &str,
        subscriber: Subscriber,
        queue_config: Option<SubscriberQueueConfig>,
    ) {
        let key = (topic.to_string(), id.to_string());
        let mut subs = self.subscriptions.lock().await;
        if subs.contains_key(&key) {
            tracing::warn!(topic = %topic, id = %id, "Already subscribed to topic");
            return;
        }

        // No clamp: the engine has none either — `concurrency: 0` means
        // consumption is paused (the semaphore never yields a permit).
        let concurrency = queue_config
            .as_ref()
            .and_then(|c| c.concurrency)
            .unwrap_or(DEFAULT_CONCURRENCY);
        let max_retries = queue_config
            .as_ref()
            .and_then(|c| c.max_retries)
            .unwrap_or(DEFAULT_MAX_RETRIES);
        let backoff_ms = queue_config
            .as_ref()
            .and_then(|c| c.backoff_delay_ms)
            .unwrap_or(DEFAULT_BACKOFF_MS);
        let mode = match queue_config.as_ref().and_then(|c| c.queue_mode.as_deref()) {
            Some("fifo") => Mode::Fifo,
            _ => Mode::Concurrent,
        };

        let queue_name = internal_queue_name(topic, id);

        // A retained subscription's queue still receives the topic: its
        // pending stop is cancelled, and the consumer below takes everything
        // the queue holds, including what arrived while it had none.
        if let Some(retention) = self.retained.lock().await.remove(&key) {
            retention.timer.abort();
        }
        let new_route = self
            .topic_subscriptions
            .lock()
            .await
            .entry(topic.to_string())
            .or_default()
            .insert(id.to_string());
        self.save_routes(new_route).await;

        let subscriber_id = subscriber.id().to_string();
        let cfg = PollerConfig {
            queue_name,
            subscriber,
            max_retries,
            backoff_ms,
        };

        let sub = spawn_poller(
            Arc::clone(&self.store),
            Arc::clone(&self.invoker),
            cfg,
            mode,
            concurrency,
        );
        subs.insert(key, sub);

        tracing::debug!(topic = %topic, id = %id, subscriber = %subscriber_id, ?mode, "Subscribed to queue via BuiltinAdapter");
    }

    async fn unsubscribe(&self, topic: &str, id: &str, retain: Duration) {
        let key = (topic.to_string(), id.to_string());
        // Held through the routing update, so a same-key subscribe sees
        // either the subscription or its retention, never neither.
        let mut subs = self.subscriptions.lock().await;
        let removed = subs.remove(&key);
        let mut retained = self.retained.lock().await;
        if removed.is_none() && !retained.contains_key(&key) {
            tracing::warn!(topic = %topic, id = %id, "No subscription found to unsubscribe");
            return;
        }

        // Stop consuming and DETACH the poller instead of awaiting it: the
        // in-flight delivery still runs to completion and acks (dropping a
        // JoinHandle detaches the task; aborting it would risk duplicate
        // execution on redelivery), but callers — the subscribers hold
        // their registrations lock across this call — return after the map
        // updates instead of blocking for up to one whole invocation. The
        // store state stays untouched: the backlog, DLQ, and stats are the
        // durable data a later same-id resubscribe reattaches to —
        // unsubscribe fires on every routine subscriber disconnect, so
        // destroying them here would wipe exactly what a durable subscriber
        // exists to keep. A same-id resubscribe racing the detached drain is
        // safe: two pollers on one store queue still deliver each job once.
        if let Some(sub) = removed {
            let _ = sub.cancel.send(());
            drop(sub.task);
        }

        // The topic keeps routing to the queue until the retention ends;
        // an earlier pending stop stands.
        if retain.is_zero() {
            if let Some(retention) = retained.remove(&key) {
                retention.timer.abort();
            }
            stop_routing(&mut *self.topic_subscriptions.lock().await, topic, id);
            self.save_routes(true).await;
            tracing::debug!(topic = %topic, id = %id, "Unsubscribed from queue");
        } else {
            self.retain_route(&mut retained, key, retain);
            self.save_routes(false).await;
            tracing::debug!(topic = %topic, id = %id, ?retain, "Unsubscribed from queue; its queue keeps receiving the topic");
        }
    }

    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
        let mut total = 0u64;
        for queue_name in self.store_queues(topic).await {
            total += self.store.redrive_dlq(&queue_name).await?;
        }
        Ok(total)
    }

    async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        for queue_name in self.store_queues(topic).await {
            if self
                .store
                .redrive_dlq_message(&queue_name, message_id)
                .await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        for queue_name in self.store_queues(topic).await {
            if self
                .store
                .discard_dlq_message(&queue_name, message_id)
                .await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        let mut found = Vec::new();
        for queue_name in self.store_queues(topic).await {
            found.extend(
                self.store
                    .redrive_dlq_messages(&queue_name, message_ids)
                    .await?,
            );
        }
        Ok(found.into())
    }

    async fn discard_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        let mut found = Vec::new();
        for queue_name in self.store_queues(topic).await {
            found.extend(
                self.store
                    .discard_dlq_messages(&queue_name, message_ids)
                    .await?,
            );
        }
        Ok(found.into())
    }

    async fn dlq_find(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<Value>> {
        let mut found = Vec::new();
        for queue_name in self.store_queues(topic).await {
            let jobs = self.store.find_dlq_messages(&queue_name, message_ids).await;
            for job in jobs {
                found.push(serde_json::to_value(job)?);
            }
        }
        Ok(found.into())
    }

    async fn left_behind(&self) -> Vec<LeftBehind> {
        // Before the routes: a subscriber that arrives meanwhile is seen.
        let holding = self.store.holding().await;
        let mut taken_from: HashSet<String> = self
            .function_queue_configs
            .read()
            .await
            .keys()
            .cloned()
            .collect();
        for (topic, ids) in self.topic_subscriptions.lock().await.iter() {
            // The bare name of a topic counts with it, as in `store_queues`.
            taken_from.insert(topic.clone());
            taken_from.extend(ids.iter().map(|id| internal_queue_name(topic, id)));
        }
        holding
            .into_iter()
            .filter(|queue| !taken_from.contains(queue))
            .map(|queue| LeftBehind {
                topic: topic_of(&queue).to_string(),
                queue,
            })
            .collect()
    }

    async fn is_only_a_queue(&self, topic: &str) -> bool {
        let named = self.function_queue_configs.read().await.contains_key(topic);
        named && !self.topic_subscriptions.lock().await.contains_key(topic)
    }

    async fn abilities(&self) -> crate::adapter::Abilities {
        crate::adapter::Abilities {
            dead: true,
            totals: true,
            waiting: true,
            replace: true,
        }
    }

    async fn waiting(&self, topic: &str, look: Look<'_>) -> Option<crate::store::Waiting> {
        let mut all = crate::store::Waiting::default();
        for queue_name in self.store_queues(topic).await {
            let one = self.store.waiting(&queue_name, look).await;
            all.running.extend(one.running);
            all.running_since = all.running_since.into_iter().chain(one.running_since).min();
            all.waiting += one.waiting;
            all.retrying += one.retrying;
            all.jobs.extend(one.jobs);
        }
        // Each queue comes in this order; together they are not in it.
        let now = crate::tries::now_ms();
        all.jobs.sort_by_key(|job| {
            let later = job.ready_at_ms > now;
            (!later, if later { job.ready_at_ms } else { 0 })
        });
        if let Look::First(limit) = look {
            all.jobs.truncate(limit);
        }
        Some(all)
    }

    async fn replace_dlq_message(
        &self,
        topic: &str,
        message_id: &str,
        fixed: &FixData<'_>,
    ) -> anyhow::Result<bool> {
        for queue_name in self.store_queues(topic).await {
            let configs = self.function_queue_configs.read().await;
            let named = configs.contains_key(&queue_name);
            drop(configs);
            // A call is in its envelope: only the data in it changes, never
            // the function. Every other message is the data itself.
            let with_data = |job: &Job| match (job.is_call(), named) {
                (true, true) => {
                    let mut envelope = job.payload.clone();
                    envelope["data"] = fixed(&job.payload["data"])?;
                    Ok(envelope)
                }
                (true, false) => anyhow::bail!(
                    "'{queue_name}' is a named queue that is not set up now: define it first"
                ),
                (false, true) => anyhow::bail!(published_to_a_queue(&queue_name)),
                (false, false) => fixed(&job.payload),
            };
            if self
                .store
                .replace_dlq_message(&queue_name, message_id, &with_data)
                .await?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
        Ok(self.topic_stats(topic).await?.dlq_depth)
    }

    async fn dlq_peek(&self, topic: &str, offset: u64, limit: u64) -> anyhow::Result<Vec<Value>> {
        let mut jobs: Vec<Job> = Vec::new();
        for queue_name in self.store_queues(topic).await {
            jobs.extend(
                self.store
                    .dlq_messages(&queue_name, offset.saturating_add(limit))
                    .await,
            );
        }
        Ok(jobs
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .map(|job| serde_json::to_value(job).unwrap_or(Value::Null))
            .collect())
    }

    async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
        // Enumerated from the subscription registry, not by scanning every
        // key the store happens to hold — mirrors `adapter.rs:558-584`.
        let topic_subscriptions = self.topic_subscriptions.lock().await.clone();
        let mut infos = Vec::with_capacity(topic_subscriptions.len());
        for (topic, subscription_ids) in &topic_subscriptions {
            // The bare name counts too: a same-named function queue is not listed apart.
            let mut depth = self.store.topic_stats(topic).await.depth;
            for subscription_id in subscription_ids {
                let queue_name = internal_queue_name(topic, subscription_id);
                depth += self.store.topic_stats(&queue_name).await.depth;
            }
            infos.push(TopicInfo {
                name: topic.clone(),
                depth,
            });
        }
        let existing = infos
            .iter()
            .map(|info| info.name.clone())
            .collect::<HashSet<_>>();
        let function_queues = self
            .function_queue_configs
            .read()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for queue_name in function_queues {
            if !existing.contains(&queue_name) {
                infos.push(TopicInfo {
                    name: queue_name.clone(),
                    depth: self.store.topic_stats(&queue_name).await.depth,
                });
            }
        }
        infos.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(infos)
    }

    async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
        let mut aggregate = TopicStats::default();
        for queue_name in self.store_queues(topic).await {
            let stats = self.store.topic_stats(&queue_name).await;
            aggregate.depth += stats.depth;
            aggregate.dlq_depth += stats.dlq_depth;
            aggregate.delivered += stats.delivered;
            aggregate.failed += stats.failed;
        }
        Ok(aggregate)
    }

    async fn shutdown(&self) {
        // Shutdown is process exit: pollers are aborted, and any in-flight
        // delivery is abandoned mid-invocation ON PURPOSE — its job is
        // already recorded in-flight in the store, and recovery on the next
        // open redelivers it (at-least-once). Draining here instead could
        // hang exit behind one blocked invocation. Contrast `unsubscribe`,
        // where the process keeps running and the drain preserves acks.
        let subs = self.subscriptions.lock().await.drain().collect::<Vec<_>>();
        let tasks = subs
            .into_iter()
            .map(|(_, sub)| {
                let _ = sub.cancel.send(());
                sub.task.abort();
                sub.task
            })
            .collect::<Vec<_>>();
        for task in tasks {
            let _ = task.await;
        }
        // Pending retention timers end with the adapter.
        let retentions = self
            .retained
            .lock()
            .await
            .drain()
            .map(|(_, retention)| retention.timer)
            .collect::<Vec<_>>();
        for timer in &retentions {
            timer.abort();
        }
        for timer in retentions {
            let _ = timer.await;
        }

        let consumers = self
            .function_consumers
            .lock()
            .await
            .drain(..)
            .collect::<Vec<_>>();
        for consumer in &consumers {
            consumer.task.abort();
        }
        for consumer in consumers {
            if !consumer.task.is_finished() {
                let _ = consumer.task.await;
            }
        }

        let deliveries = self
            .function_deliveries
            .lock()
            .await
            .values()
            .cloned()
            .collect();
        if let Err(err) =
            requeue_function_deliveries(&self.store, &self.function_deliveries, deliveries).await
        {
            tracing::error!(error = %err, "failed to requeue builtin function queue deliveries during shutdown");
        }
    }
}

#[allow(clippy::too_many_arguments)]
#[async_trait::async_trait]
impl crate::adapter::FunctionQueues for BuiltinAdapter {
    async fn note_failures(&self, _queue_name: &str, delivery_id: u64, failed: Vec<Try>) {
        self.failures.lock().await.insert(delivery_id, failed);
    }

    async fn note_stage(&self, queue_name: &str, delivery_id: u64, stage: Stage) {
        let deliveries = self.function_deliveries.lock().await;
        let Some(delivery) = deliveries.get(&delivery_id).cloned() else {
            return;
        };
        drop(deliveries);
        let _operation = delivery.operation.lock().await;
        // Settled, the job may be another delivery's already.
        if !delivery.settled.load(Ordering::Acquire) {
            self.store
                .runs(queue_name, &delivery.job.id, stage == Stage::Runs);
        }
    }

    async fn publish_to_function_queue(
        &self,
        queue_name: &str,
        function_id: &str,
        data: Value,
        message_id: &str,
        max_retries: u32,
        backoff_ms: u64,
        traceparent: Option<String>,
        baggage: Option<String>,
        namespace: Option<String>,
        priority: Option<u8>,
    ) -> anyhow::Result<()> {
        // The runtime has checked the ids, and holds the lock that a definition needs.
        let envelope = FunctionQueueEnvelope {
            function_id: function_id.to_string(),
            data,
            message_id: message_id.to_string(),
            max_retries,
            backoff_ms,
            traceparent,
            baggage,
            namespace,
            priority,
        };
        self.store
            .enqueue_call(queue_name, serde_json::to_value(envelope)?)
            .await?;
        Ok(())
    }

    async fn setup_function_queue(
        &self,
        queue_name: &str,
        config: &FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        config.validate(queue_name).map_err(anyhow::Error::msg)?;
        self.function_queue_configs
            .write()
            .await
            .insert(queue_name.to_string(), config.clone());
        Ok(())
    }

    async fn consume_function_queue(
        &self,
        queue_name: &str,
        prefetch: u32,
    ) -> anyhow::Result<mpsc::Receiver<QueueMessage>> {
        // The definition only gates consumption here: the builtin consumer is
        // event-driven, so the (deprecated) `poll_interval_ms` is unused.
        if !self
            .function_queue_configs
            .read()
            .await
            .contains_key(queue_name)
        {
            anyhow::bail!("function queue '{queue_name}' has not been set up");
        }

        let state = Arc::new(FunctionConsumerState {
            consumer_id: self.consumer_counter.fetch_add(1, Ordering::Relaxed),
            stopped: AtomicBool::new(false),
        });
        // Register the handle before the task can inspect stopped consumers.
        let mut consumers = self.function_consumers.lock().await;
        let task_consumers = Arc::clone(&self.function_consumers);
        let task_state = Arc::clone(&state);
        let (tx, rx) = mpsc::channel(prefetch.max(1) as usize);
        let store = Arc::clone(&self.store);
        let deliveries = Arc::clone(&self.function_deliveries);
        let delivery_counter = Arc::clone(&self.delivery_counter);
        let queue_name = queue_name.to_string();
        let task_queue_name = queue_name.clone();
        let task = tokio::spawn(async move {
            run_function_queue_consumer(
                store,
                deliveries,
                delivery_counter,
                task_consumers,
                task_state,
                task_queue_name,
                tx,
            )
            .await;
        });
        consumers.push(FunctionConsumerHandle {
            queue_name,
            state,
            task,
        });
        Ok(rx)
    }

    async fn stop_function_queue_consumer(&self, queue_name: &str) -> anyhow::Result<()> {
        let mut consumers = self.function_consumers.lock().await;
        for handle in consumers.iter().filter(|h| h.queue_name == queue_name) {
            handle.task.abort();
        }
        for handle in consumers.iter_mut().filter(|h| h.queue_name == queue_name) {
            // A failed cleanup retains the handle after joining it. Never
            // poll a completed JoinHandle again on the next stop/shutdown.
            if !handle.task.is_finished() {
                let _ = (&mut handle.task).await;
            }
        }
        // Retain stopped handles on failure so both another stop and a
        // replacement consumer can still identify the orphaned deliveries.
        requeue_stopped_function_consumers(
            &self.store,
            &self.function_deliveries,
            &mut consumers,
            queue_name,
        )
        .await
    }

    async fn forget_function_queue(&self, queue_name: &str) -> anyhow::Result<()> {
        self.function_queue_configs.write().await.remove(queue_name);
        Ok(())
    }

    async fn ack_function_queue(&self, queue_name: &str, delivery_id: u64) -> anyhow::Result<()> {
        let delivery = self
            .function_deliveries
            .lock()
            .await
            .get(&delivery_id)
            .cloned();
        let Some(delivery) = delivery else {
            return Ok(());
        };
        let _operation = delivery.operation.lock().await;
        if delivery.settled.load(Ordering::Acquire) {
            return Ok(());
        }
        if delivery.queue_name != queue_name {
            anyhow::bail!("delivery {delivery_id} does not belong to queue '{queue_name}'");
        }
        let acked = self.store.ack_job(queue_name, &delivery.job.id).await;
        // Done with the delivery even when the store rejected the ACK: see
        // `abandon_failed_settlement`.
        delivery.settled.store(true, Ordering::Release);
        self.function_deliveries.lock().await.remove(&delivery_id);
        acked.map_err(abandon_failed_settlement)
    }

    async fn nack_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
        attempt: u32,
        max_retries: u32,
    ) -> anyhow::Result<()> {
        // Taken first: a delivery that is gone leaves nothing behind.
        let failed = self.failures.lock().await.remove(&delivery_id);
        let delivery = self
            .function_deliveries
            .lock()
            .await
            .get(&delivery_id)
            .cloned();
        let Some(delivery) = delivery else {
            return Ok(());
        };
        let _operation = delivery.operation.lock().await;
        if delivery.settled.load(Ordering::Acquire) {
            return Ok(());
        }
        if delivery.queue_name != queue_name {
            anyhow::bail!("delivery {delivery_id} does not belong to queue '{queue_name}'");
        }
        // QueueStore counts total attempts, while the public function-queue
        // config counts retries after the initial delivery.
        let mut job = delivery.job.clone();
        job.attempts = job.attempts.max(attempt);
        tries::note(&mut job.tries, failed.into_iter().flatten());
        let nacked = self
            .store
            .nack_job(
                queue_name,
                job,
                max_retries.saturating_add(1),
                delivery.backoff_ms,
            )
            .await;
        // Done with the delivery even when the store rejected the NACK: see
        // `abandon_failed_settlement`.
        delivery.settled.store(true, Ordering::Release);
        self.function_deliveries.lock().await.remove(&delivery_id);
        nacked.map_err(abandon_failed_settlement)
    }
}

/// A function-queue ACK/NACK the store rejected is not retried by its caller,
/// so the delivery is dropped anyway: holding it would keep its outstanding
/// permit and, once every permit is held, stall the consumer. The store left
/// the job in flight, exactly as its journal records it, so it is redelivered
/// after a restart.
fn abandon_failed_settlement(err: anyhow::Error) -> anyhow::Error {
    err.context("queue store rejected the settlement; the job stays in flight until restart")
}

/// Pause before a consumer retries after its store rejected a dequeue (for
/// example, a journal append failed), so a persistent fault does not spin.
const STORE_ERROR_RETRY_DELAY: Duration = Duration::from_secs(1);

async fn run_function_queue_consumer(
    store: Arc<dyn QueueStore>,
    deliveries: Arc<Mutex<HashMap<u64, Arc<FunctionDelivery>>>>,
    delivery_counter: Arc<AtomicU64>,
    consumers: Arc<Mutex<Vec<FunctionConsumerHandle>>>,
    state: Arc<FunctionConsumerState>,
    queue_name: String,
    tx: mpsc::Sender<QueueMessage>,
) {
    let outstanding = Arc::new(Semaphore::new(tx.max_capacity()));
    let ready = store.ready_signal(&queue_name);
    loop {
        let permit = tokio::select! {
            // A closed channel wins over a free permit: no job is taken for it.
            biased;
            _ = tx.closed() => break,
            permit = outstanding.clone().acquire_owned() => {
                permit.expect("the semaphore is never closed")
            }
        };

        // Register before cleanup as well as dequeue: a naturally stopped
        // consumer can signal failed cleanup even when no job became ready.
        let notified = ready.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let mut consumers = consumers.lock().await;
        let recovered =
            requeue_stopped_function_consumers(&store, &deliveries, &mut consumers, &queue_name)
                .await;
        if let Err(err) = recovered {
            drop(consumers);
            drop(permit);
            tracing::error!(queue = %queue_name, error = %err, "builtin function queue cleanup failed; retrying");
            tokio::select! {
                _ = tx.closed() => break,
                _ = tokio::time::sleep(STORE_ERROR_RETRY_DELAY) => continue,
            }
        }

        // Do not dequeue a partially restored newest-first batch from a
        // different consumer. Release the registry before waiting on readiness.
        let dequeued = store.dequeue(&queue_name).await;
        drop(consumers);
        let job = match dequeued {
            Ok(Some(job)) => job,
            Ok(None) => {
                drop(permit);
                tokio::select! {
                    _ = tx.closed() => break,
                    _ = wait_until_ready(&store, &queue_name, notified) => continue,
                }
            }
            Err(err) => {
                drop(permit);
                tracing::error!(queue = %queue_name, error = %err, "builtin function queue dequeue failed; retrying");
                tokio::select! {
                    _ = tx.closed() => break,
                    _ = tokio::time::sleep(STORE_ERROR_RETRY_DELAY) => continue,
                }
            }
        };

        // Published before the queue was there, or while it was being made. Run
        // as a call, it could name any function.
        if !job.is_call() {
            tracing::warn!(queue = %queue_name, "a published message was in a named queue; it goes to its dead letters");
            let mut job = job;
            let why = Delivery::begin().failed(&published_to_a_queue(&queue_name));
            tries::note(&mut job.tries, [why]);
            if let Err(err) = store.nack_job(&queue_name, job, 1, 0).await {
                tracing::error!(queue = %queue_name, error = %err, "failed to dead-letter a published message in a builtin function queue");
            }
            continue;
        }

        let envelope: FunctionQueueEnvelope = match serde_json::from_value(job.payload.clone()) {
            Ok(envelope) => envelope,
            Err(err) => {
                tracing::error!(queue = %queue_name, error = %err, "invalid builtin function queue envelope");
                if let Err(err) = store.nack_job(&queue_name, job, 1, 0).await {
                    tracing::error!(queue = %queue_name, error = %err, "failed to dead-letter invalid builtin function queue envelope");
                }
                continue;
            }
        };
        let delivery_id = delivery_counter.fetch_add(1, Ordering::Relaxed);
        let message = QueueMessage {
            delivery_id,
            function_id: envelope.function_id,
            data: envelope.data,
            attempt: job.attempts,
            message_id: Some(envelope.message_id),
            traceparent: envelope.traceparent,
            baggage: envelope.baggage,
            namespace: envelope.namespace,
        };
        deliveries.lock().await.insert(
            delivery_id,
            Arc::new(FunctionDelivery {
                delivery_id,
                consumer_id: state.consumer_id,
                queue_name: queue_name.clone(),
                job,
                backoff_ms: envelope.backoff_ms,
                _permit: permit,
                operation: Mutex::new(()),
                settled: AtomicBool::new(false),
            }),
        );

        if tx.send(message).await.is_err() {
            break;
        }
    }

    state.stopped.store(true, Ordering::Release);
    if let Err(err) = requeue_stopped_function_consumers(
        &store,
        &deliveries,
        &mut *consumers.lock().await,
        &queue_name,
    )
    .await
    {
        tracing::error!(queue = %queue_name, error = %err, "failed to requeue builtin function queue deliveries after consumer stopped");
    }
    // Wake replacements parked on an empty queue even if requeue failed.
    ready.notify_waiters();
}

/// Caller holds the consumers lock across the whole batch so concurrent
/// replacements cannot interleave newest-first requeues and reverse FIFO.
/// Delivery operation locks serialize each requeue with late ACK/NACK; the
/// deliveries map is never held while acquiring an operation lock.
async fn requeue_stopped_function_consumers(
    store: &Arc<dyn QueueStore>,
    deliveries: &Arc<Mutex<HashMap<u64, Arc<FunctionDelivery>>>>,
    consumers: &mut Vec<FunctionConsumerHandle>,
    queue_name: &str,
) -> anyhow::Result<()> {
    let stopped_ids = consumers
        .iter()
        .filter(|h| {
            h.queue_name == queue_name
                && (h.state.stopped.load(Ordering::Acquire) || h.task.is_finished())
        })
        .map(|h| h.state.consumer_id)
        .collect::<HashSet<_>>();
    if stopped_ids.is_empty() {
        return Ok(());
    }
    let pending = deliveries
        .lock()
        .await
        .values()
        .filter(|d| stopped_ids.contains(&d.consumer_id))
        .cloned()
        .collect();
    requeue_function_deliveries(store, deliveries, pending).await?;
    consumers.retain(|h| !stopped_ids.contains(&h.state.consumer_id));
    Ok(())
}

async fn requeue_function_deliveries(
    store: &Arc<dyn QueueStore>,
    active_deliveries: &Arc<Mutex<HashMap<u64, Arc<FunctionDelivery>>>>,
    mut deliveries: Vec<Arc<FunctionDelivery>>,
) -> anyhow::Result<()> {
    // `QueueStore::requeue_job` pushes to the front. Requeue newest-first to
    // restore the consumer's original delivery order ahead of waiting jobs.
    deliveries.sort_by_key(|delivery| std::cmp::Reverse(delivery.delivery_id));
    for delivery in deliveries {
        let _operation = delivery.operation.lock().await;
        if delivery.settled.load(Ordering::Acquire) {
            active_deliveries.lock().await.remove(&delivery.delivery_id);
            continue;
        }
        if let Err(err) = store
            .requeue_job(&delivery.queue_name, delivery.job.clone())
            .await
        {
            tracing::error!(queue = %delivery.queue_name, error = %err, "failed to requeue unacknowledged function queue delivery");
            // Keep this and all older deliveries pending: requeueing an
            // older job now would put it behind this job on retry. They stay
            // ACKable/in flight, including unattempted queues at shutdown.
            return Err(err);
        }
        delivery.settled.store(true, Ordering::Release);
        active_deliveries.lock().await.remove(&delivery.delivery_id);
    }
    Ok(())
}

/// Park an idle consumer until its queue may hold a dequeueable job: the
/// store signals a change (enqueue, retrying nack, requeue, redrive), or the
/// earliest delayed job — a retry backoff — reaches its due time. With
/// nothing waiting it parks on the signal alone; there is no periodic
/// re-check. `notified` must have been enabled before the caller's empty
/// `dequeue`.
async fn wait_until_ready(
    store: &Arc<dyn QueueStore>,
    queue_name: &str,
    notified: Pin<&mut Notified<'_>>,
) {
    match store.next_ready_delay(queue_name).await {
        Some(due_in) => {
            tokio::select! {
                _ = notified => {}
                _ = tokio::time::sleep(due_in) => {}
            }
        }
        None => notified.await,
    }
}

fn spawn_poller(
    store: Arc<dyn QueueStore>,
    invoker: Arc<dyn Invoker>,
    cfg: PollerConfig,
    mode: Mode,
    concurrency: u32,
) -> Subscription {
    let (cancel, cancelled) = oneshot::channel();
    let task = tokio::spawn(async move {
        match mode {
            Mode::Fifo => run_fifo(store, invoker, cfg, cancelled).await,
            Mode::Concurrent => run_concurrent(store, invoker, cfg, concurrency, cancelled).await,
        }
    });
    Subscription { cancel, task }
}

/// Strictly one in-flight invocation, processed in dequeue order. Mirrors
/// the engine's `FifoWorker` (`concurrency <= 1` case) without the inline
/// retry-in-place behavior — see the module doc's "Deliberate deviations".
async fn run_fifo(
    store: Arc<dyn QueueStore>,
    invoker: Arc<dyn Invoker>,
    cfg: PollerConfig,
    mut cancelled: oneshot::Receiver<()>,
) {
    let ready = store.ready_signal(&cfg.queue_name);
    loop {
        // Cancellation is honored only between jobs: an in-flight invocation
        // runs to completion and acks/nacks (killing it mid-call risks a
        // duplicate execution on redelivery), and a dequeue is never dropped
        // mid-await (it mutates store state across await points).
        if !matches!(cancelled.try_recv(), Err(TryRecvError::Empty)) {
            return;
        }
        // Registered before the dequeue so a concurrent enqueue cannot slip
        // between "queue is empty" and "park".
        let notified = ready.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        match store.dequeue(&cfg.queue_name).await {
            Ok(Some(job)) => process_job(&store, &invoker, &cfg, job).await,
            Ok(None) => {
                tokio::select! {
                    biased;
                    _ = &mut cancelled => return,
                    _ = wait_until_ready(&store, &cfg.queue_name, notified) => {}
                }
            }
            Err(err) => {
                tracing::error!(queue = %cfg.queue_name, error = %err, "queue dequeue failed; retrying");
                tokio::select! {
                    biased;
                    _ = &mut cancelled => return,
                    _ = tokio::time::sleep(STORE_ERROR_RETRY_DELAY) => {}
                }
            }
        }
    }
}

/// Up to `concurrency` in-flight invocations. Mirrors the engine's
/// `Worker`: a semaphore permit is held for the lifetime of each handler
/// invocation, gating how many jobs are processed concurrently.
async fn run_concurrent(
    store: Arc<dyn QueueStore>,
    invoker: Arc<dyn Invoker>,
    cfg: PollerConfig,
    concurrency: u32,
    mut cancelled: oneshot::Receiver<()>,
) {
    let semaphore = Arc::new(Semaphore::new(concurrency as usize));
    let ready = store.ready_signal(&cfg.queue_name);
    let cfg = Arc::new(cfg);
    let mut tasks = JoinSet::new();

    loop {
        while tasks.try_join_next().is_some() {}
        // The permit wait is the one cancellable await (`concurrency: 0`
        // parks here forever); a dequeue is never dropped mid-await, and
        // spawned invocations run to completion — see the drain below.
        let permit = tokio::select! {
            biased;
            _ = &mut cancelled => break,
            permit = Arc::clone(&semaphore).acquire_owned() => {
                permit.expect("the semaphore is never closed")
            }
        };

        // Registered before the dequeue so a concurrent enqueue cannot slip
        // between "queue is empty" and "park".
        let notified = ready.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        match store.dequeue(&cfg.queue_name).await {
            Ok(Some(job)) => {
                let store = Arc::clone(&store);
                let invoker = Arc::clone(&invoker);
                let cfg = Arc::clone(&cfg);
                tasks.spawn(async move {
                    process_job(&store, &invoker, &cfg, job).await;
                    drop(permit);
                });
            }
            Ok(None) => {
                drop(permit);
                tokio::select! {
                    biased;
                    _ = &mut cancelled => break,
                    _ = wait_until_ready(&store, &cfg.queue_name, notified) => {}
                }
            }
            Err(err) => {
                drop(permit);
                tracing::error!(queue = %cfg.queue_name, error = %err, "queue dequeue failed; retrying");
                tokio::select! {
                    biased;
                    _ = &mut cancelled => break,
                    _ = tokio::time::sleep(STORE_ERROR_RETRY_DELAY) => {}
                }
            }
        }
    }

    // Drain: every in-flight delivery finishes its invocation and acks or
    // nacks. Aborting here would kill invocations whose side effects may
    // already have applied, turning teardown into duplicate executions on
    // redelivery.
    while tasks.join_next().await.is_some() {}
}

async fn process_job(
    store: &Arc<dyn QueueStore>,
    invoker: &Arc<dyn Invoker>,
    cfg: &PollerConfig,
    mut job: Job,
) {
    let delivery = Delivery::begin();
    let result = cfg
        .subscriber
        .deliver(invoker.as_ref(), job.payload.clone())
        .await
        .fx::<Call<OnMessage>>();

    let settled = match result {
        Ok(_) => store.ack_job(&cfg.queue_name, &job.id).await,
        Err(error) => {
            tries::note(&mut job.tries, [delivery.failed(&error)]);
            store
                .nack_job(&cfg.queue_name, job, cfg.max_retries, cfg.backoff_ms)
                .await
        }
    };
    if let Err(err) = settled {
        // The store changed nothing: the job stays in flight and is
        // redelivered after a restart, exactly as the journal records it.
        tracing::error!(queue = %cfg.queue_name, error = %err, "failed to settle queue job; it stays in flight until restart");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::FunctionQueues;
    use crate::store::{FixPayload, InMemoryStore, Waiting};
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use std::future::Future;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;
    use tokio::time::{Instant, sleep};

    async fn wait_until<F, Fut>(mut pred: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if pred().await {
                return;
            }
            sleep(Duration::from_millis(10)).await;
        }
        assert!(pred().await, "condition did not become true before timeout");
    }

    fn function_queue_config() -> FunctionQueueConfig {
        FunctionQueueConfig {
            concurrency: 1,
            backoff_ms: 1,
            ..FunctionQueueConfig::default()
        }
    }

    #[test]
    fn legacy_function_queue_envelope_has_no_namespace() {
        let envelope: FunctionQueueEnvelope = serde_json::from_value(serde_json::json!({
            "function_id": "harness::turn",
            "data": {"session_id": "s1"},
            "message_id": "receipt-1",
            "max_retries": 3,
            "backoff_ms": 1000,
            "traceparent": null,
            "baggage": null,
            "priority": null
        }))
        .unwrap();

        assert_eq!(envelope.namespace, None);
    }

    #[tokio::test]
    async fn function_queue_publish_consume_and_ack() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let config = function_queue_config();
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        assert_eq!(adapter.list_topics().await.unwrap()[0].name, "turns");
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();

        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                json!({"session_id": "s1"}),
                "receipt-1",
                config.max_retries,
                config.backoff_ms,
                Some("trace".to_string()),
                Some("bag".to_string()),
                Some("my-harness-ns".to_string()),
                None,
            )
            .await
            .unwrap();

        let message = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.function_id, "harness::turn");
        assert_eq!(message.message_id.as_deref(), Some("receipt-1"));
        assert_eq!(message.traceparent.as_deref(), Some("trace"));
        assert_eq!(message.baggage.as_deref(), Some("bag"));
        assert_eq!(message.namespace.as_deref(), Some("my-harness-ns"));
        adapter
            .ack_function_queue("turns", message.delivery_id)
            .await
            .unwrap();
        assert_eq!(store.topic_stats("turns").await.delivered, 1);
        adapter.shutdown().await;
    }

    /// Makes every journal append of the file store in `dir` fail (EISDIR)
    /// until the returned closure restores it.
    #[cfg(unix)]
    fn break_journal(dir: &std::path::Path) -> impl FnOnce() {
        let journal = dir.join("queue_store.journal");
        let saved = dir.join("journal.saved");
        std::fs::rename(&journal, &saved).unwrap();
        std::fs::create_dir(&journal).unwrap();
        move || {
            std::fs::remove_dir(&journal).unwrap();
            std::fs::rename(&saved, &journal).unwrap();
        }
    }

    #[cfg(unix)]
    async fn file_backed_function_queue(
        dir: &std::path::Path,
    ) -> (Arc<dyn QueueStore>, BuiltinAdapter) {
        let store: Arc<dyn QueueStore> = Arc::new(
            crate::store::FileStore::open_dir(dir, 60_000)
                .await
                .unwrap(),
        );
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        adapter
            .setup_function_queue("turns", &function_queue_config())
            .await
            .unwrap();
        (store, adapter)
    }

    #[cfg(unix)]
    async fn publish_turn(adapter: &BuiltinAdapter, receipt: &str) {
        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                json!({}),
                receipt,
                3,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
    }

    /// A rejected ACK must not hold the delivery's permit: with one permit,
    /// the consumer would otherwise never take another message.
    #[cfg(unix)]
    #[tokio::test]
    async fn failed_function_queue_ack_releases_the_consumer_permit() {
        let dir = std::env::temp_dir().join(format!("queue-ack-permit-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();

        publish_turn(&adapter, "first").await;
        let first = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();

        let restore = break_journal(&dir);
        assert!(
            adapter
                .ack_function_queue("turns", first.delivery_id)
                .await
                .is_err()
        );
        restore();
        assert_eq!(store.topic_stats("turns").await.delivered, 0);

        publish_turn(&adapter, "second").await;
        let second = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
            .await
            .expect("a failed ACK must not stall the consumer")
            .unwrap();
        assert_eq!(second.message_id.as_deref(), Some("second"));
        adapter.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A delivery whose requeue the store rejected is still in flight there,
    /// so a later ACK must still reach the store.
    #[cfg(unix)]
    #[tokio::test]
    async fn failed_requeue_keeps_the_delivery_ackable() {
        let dir = std::env::temp_dir().join(format!("queue-requeue-ack-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();

        publish_turn(&adapter, "only").await;
        let message = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();

        let restore = break_journal(&dir);
        assert!(adapter.stop_function_queue_consumer("turns").await.is_err());
        restore();

        adapter
            .ack_function_queue("turns", message.delivery_id)
            .await
            .unwrap();
        assert_eq!(store.topic_stats("turns").await.delivered, 1);
        adapter.shutdown().await;
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn failed_stop_cleanup_is_retried_by_stop() {
        let dir = std::env::temp_dir().join(format!("queue-stop-retry-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        let mut receiver = adapter.consume_function_queue("turns", 2).await.unwrap();
        publish_turn(&adapter, "first").await;
        publish_turn(&adapter, "second").await;
        receiver.recv().await.unwrap();
        receiver.recv().await.unwrap();
        publish_turn(&adapter, "waiting").await;

        let restore = break_journal(&dir);
        assert!(adapter.stop_function_queue_consumer("turns").await.is_err());
        assert!(
            adapter.stop_function_queue_consumer("turns").await.is_err(),
            "pending cleanup must not report success while the journal is broken"
        );
        restore();
        adapter.stop_function_queue_consumer("turns").await.unwrap();
        assert_eq!(store.topic_stats("turns").await.depth, 3);

        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        for receipt in ["first", "second", "waiting"] {
            let message = tokio::time::timeout(Duration::from_secs(5), replacement.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(message.message_id.as_deref(), Some(receipt));
            adapter
                .ack_function_queue("turns", message.delivery_id)
                .await
                .unwrap();
        }
        adapter.shutdown().await;
        assert_eq!(store.topic_stats("turns").await.depth, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn failed_stop_cleanup_is_retried_by_replacement() {
        let dir =
            std::env::temp_dir().join(format!("queue-replacement-retry-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        publish_turn(&adapter, "only").await;
        let original = receiver.recv().await.unwrap();
        let restore = break_journal(&dir);
        assert!(adapter.stop_function_queue_consumer("turns").await.is_err());
        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        // Poll the replacement while the journal is still broken. The timeout
        // advances virtual time through several backoffs, with no wall sleeps.
        assert!(
            tokio::time::timeout(Duration::from_secs(3), replacement.recv())
                .await
                .is_err()
        );
        assert!(
            adapter
                .function_deliveries
                .lock()
                .await
                .contains_key(&original.delivery_id)
        );
        restore();
        let message = tokio::time::timeout(Duration::from_secs(5), replacement.recv())
            .await
            .expect("replacement must recover orphaned delivery without another stop")
            .unwrap();
        assert_eq!(message.message_id, original.message_id);
        assert_ne!(message.delivery_id, original.delivery_id);
        adapter
            .ack_function_queue("turns", message.delivery_id)
            .await
            .unwrap();
        adapter.shutdown().await;
        assert_eq!(store.topic_stats("turns").await.depth, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn failed_stop_cleanup_isolates_active_consumers_and_other_queues() {
        let dir =
            std::env::temp_dir().join(format!("queue-cleanup-isolation-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        adapter
            .setup_function_queue("other", &function_queue_config())
            .await
            .unwrap();
        let mut other = adapter.consume_function_queue("other", 1).await.unwrap();
        adapter
            .publish_to_function_queue(
                "other",
                "f",
                json!({}),
                "other",
                3,
                10,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let other_message = other.recv().await.unwrap();
        let mut active = adapter.consume_function_queue("turns", 1).await.unwrap();
        publish_turn(&adapter, "active").await;
        let active_message = active.recv().await.unwrap();
        let mut abandoned = adapter.consume_function_queue("turns", 1).await.unwrap();
        publish_turn(&adapter, "abandoned").await;
        let abandoned_message = abandoned.recv().await.unwrap();
        let restore = break_journal(&dir);
        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(3), replacement.recv())
                .await
                .is_err()
        );
        drop(abandoned);
        // Wait for natural rx-drop cleanup to finish, not an arbitrary sleep.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if adapter
                    .function_consumers
                    .lock()
                    .await
                    .iter()
                    .any(|h| h.task.is_finished())
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(3), replacement.recv())
                .await
                .is_err()
        );
        restore();
        let recovered = tokio::time::timeout(Duration::from_secs(5), replacement.recv())
            .await
            .expect("natural cleanup failure must be recoverable")
            .unwrap();
        assert_eq!(recovered.message_id, abandoned_message.message_id);
        let deliveries = adapter.function_deliveries.lock().await;
        assert!(deliveries.contains_key(&active_message.delivery_id));
        assert!(deliveries.contains_key(&other_message.delivery_id));
        drop(deliveries);
        assert_eq!(store.topic_stats("other").await.depth, 0);
        adapter
            .ack_function_queue("turns", recovered.delivery_id)
            .await
            .unwrap();
        adapter
            .ack_function_queue("turns", active_message.delivery_id)
            .await
            .unwrap();
        adapter
            .ack_function_queue("other", other_message.delivery_id)
            .await
            .unwrap();
        adapter.shutdown().await;
        assert_eq!(store.topic_stats("turns").await.depth, 0);
        assert_eq!(store.topic_stats("other").await.depth, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test(start_paused = true)]
    async fn failed_stop_cleanup_serializes_with_late_ack() {
        let dir =
            std::env::temp_dir().join(format!("queue-cleanup-ack-race-{}", uuid::Uuid::new_v4()));
        let (store, adapter) = file_backed_function_queue(&dir).await;
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        publish_turn(&adapter, "only").await;
        let original = receiver.recv().await.unwrap();
        let restore = break_journal(&dir);
        assert!(adapter.stop_function_queue_consumer("turns").await.is_err());
        restore();
        let delivery = adapter
            .function_deliveries
            .lock()
            .await
            .get(&original.delivery_id)
            .cloned()
            .unwrap();
        let operation = delivery.operation.lock().await;
        // Queue ACK first behind the operation lock, then let replacement
        // cleanup contend for that same lock. ACK must win without a duplicate.
        let ack = adapter.ack_function_queue("turns", original.delivery_id);
        tokio::pin!(ack);
        assert!(futures::poll!(&mut ack).is_pending());
        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        tokio::task::yield_now().await;
        drop(operation);
        tokio::time::timeout(Duration::from_secs(5), ack)
            .await
            .unwrap()
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_secs(3), replacement.recv())
                .await
                .is_err()
        );
        adapter.shutdown().await;
        assert_eq!(store.topic_stats("turns").await.depth, 0);
        assert_eq!(store.topic_stats("turns").await.delivered, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn function_queue_nack_retries_then_moves_to_dlq() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let config = FunctionQueueConfig {
            max_retries: 1,
            ..function_queue_config()
        };
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                Value::Null,
                "receipt-1",
                config.max_retries,
                config.backoff_ms,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();

        let first = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.attempt, 0);
        adapter
            .nack_function_queue("turns", first.delivery_id, first.attempt, 1)
            .await
            .unwrap();

        let retry = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retry.attempt, 1);
        adapter
            .nack_function_queue("turns", retry.delivery_id, retry.attempt, 1)
            .await
            .unwrap();
        assert_eq!(store.topic_stats("turns").await.dlq_depth, 1);
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn dropping_function_queue_receiver_requeues_unacked_delivery() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let config = function_queue_config();
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                Value::Null,
                "receipt-1",
                config.max_retries,
                config.backoff_ms,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let first = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        drop(receiver);

        wait_until(|| {
            let store = store.clone();
            async move { store.topic_stats("turns").await.depth == 1 }
        })
        .await;

        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        let redelivered = tokio::time::timeout(Duration::from_secs(1), replacement.recv())
            .await
            .unwrap()
            .unwrap();
        assert_ne!(redelivered.delivery_id, first.delivery_id);
        assert_eq!(redelivered.message_id, first.message_id);
        adapter
            .ack_function_queue("turns", redelivered.delivery_id)
            .await
            .unwrap();
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn stopping_function_queue_consumer_waits_and_requeues_delivery() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let config = function_queue_config();
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                Value::Null,
                "receipt-1",
                config.max_retries,
                config.backoff_ms,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let delivery = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
            .await
            .unwrap()
            .unwrap();

        adapter.stop_function_queue_consumer("turns").await.unwrap();
        assert_eq!(store.topic_stats("turns").await.depth, 1);

        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        let redelivered = tokio::time::timeout(Duration::from_secs(1), replacement.recv())
            .await
            .unwrap()
            .unwrap();
        assert_ne!(redelivered.delivery_id, delivery.delivery_id);
        adapter
            .ack_function_queue("turns", redelivered.delivery_id)
            .await
            .unwrap();
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn forgetting_function_queue_only_removes_definition() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store, Arc::new(FakeInvoker::default()));
        let config = function_queue_config();
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        adapter.forget_function_queue("turns").await.unwrap();
        let err = adapter
            .consume_function_queue("turns", 1)
            .await
            .expect_err("forgotten queue should no longer be consumable");
        assert!(err.to_string().contains("has not been set up"));
    }

    /// Cheap deterministic jitter so ordering tests exercise varied handler
    /// latency without adding a `rand` dependency.
    fn jitter_ms(seed: u64) -> u64 {
        let mut x = seed ^ 0x9E37_79B9_7F4A_7C15;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 15) + 1
    }

    /// Records `(subscriber, payload)` per delivery: the default
    /// [`Invoker::deliver`] calls [`Invoker::call`] with the subscriber id.
    #[derive(Default)]
    struct FakeInvoker {
        calls: Mutex<Vec<(String, Value)>>,
        fail_backend: AtomicBool,
    }

    impl FakeInvoker {
        async fn calls(&self) -> Vec<(String, Value)> {
            self.calls.lock().await.clone()
        }
    }

    #[async_trait]
    impl TestInvoker for FakeInvoker {
        async fn call(&self, function_id: &str, payload: Value) -> Result<Option<Value>, String> {
            self.calls
                .lock()
                .await
                .push((function_id.to_string(), payload));
            if self.fail_backend.load(Ordering::SeqCst) {
                Err("backend failed".to_string())
            } else {
                Ok(Some(json!({"ok": true})))
            }
        }
    }
    test_invoker!(FakeInvoker);

    /// Signals when an invocation starts, then parks it until `release` —
    /// for pinning what teardown does with an in-flight delivery.
    #[derive(Default)]
    struct GatedInvoker {
        started: Notify,
        release: Notify,
        completed: Mutex<Vec<Value>>,
    }

    #[async_trait]
    impl TestInvoker for GatedInvoker {
        async fn call(&self, _function_id: &str, payload: Value) -> Result<Option<Value>, String> {
            self.started.notify_one();
            self.release.notified().await;
            self.completed.lock().await.push(payload);
            Ok(None)
        }
    }
    test_invoker!(GatedInvoker);

    #[derive(Default)]
    struct FaultInjectingStore {
        inner: InMemoryStore,
        entered: Notify,
        release: Notify,
        requeue_calls: AtomicUsize,
        // One-based call to reject without mutating the inner store; zero
        // disables injection. All subsequent calls work normally.
        reject_requeue_call: usize,
    }

    #[async_trait]
    impl QueueStore for FaultInjectingStore {
        async fn enqueue(&self, topic: &str, payload: Value) -> anyhow::Result<String> {
            if payload == json!("racing") {
                self.entered.notify_one();
                self.release.notified().await;
            }
            self.inner.enqueue(topic, payload).await
        }

        async fn enqueue_call(&self, queue: &str, envelope: Value) -> anyhow::Result<String> {
            self.inner.enqueue_call(queue, envelope).await
        }

        async fn dequeue(&self, topic: &str) -> anyhow::Result<Option<Job>> {
            self.inner.dequeue(topic).await
        }

        async fn ack_job(&self, topic: &str, job_id: &str) -> anyhow::Result<()> {
            self.inner.ack_job(topic, job_id).await
        }

        async fn nack_job(
            &self,
            topic: &str,
            job: Job,
            max_retries: u32,
            backoff_ms: u64,
        ) -> anyhow::Result<()> {
            self.inner
                .nack_job(topic, job, max_retries, backoff_ms)
                .await
        }

        async fn requeue_job(&self, topic: &str, job: Job) -> anyhow::Result<()> {
            let call = self.requeue_calls.fetch_add(1, Ordering::Relaxed) + 1;
            if call == self.reject_requeue_call {
                anyhow::bail!("injected single requeue failure at call {call}");
            }
            self.inner.requeue_job(topic, job).await
        }

        fn ready_signal(&self, topic: &str) -> Arc<Notify> {
            self.inner.ready_signal(topic)
        }

        async fn next_ready_delay(&self, topic: &str) -> Option<Duration> {
            self.inner.next_ready_delay(topic).await
        }

        async fn topic_stats(&self, topic: &str) -> TopicStats {
            self.inner.topic_stats(topic).await
        }

        async fn holding(&self) -> Vec<String> {
            self.inner.holding().await
        }

        async fn dlq_messages(&self, topic: &str, limit: u64) -> Vec<Job> {
            self.inner.dlq_messages(topic, limit).await
        }

        async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
            self.inner.redrive_dlq(topic).await
        }

        async fn redrive_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
            self.inner.redrive_dlq_message(topic, job_id).await
        }

        async fn discard_dlq_message(&self, topic: &str, job_id: &str) -> anyhow::Result<bool> {
            self.inner.discard_dlq_message(topic, job_id).await
        }

        async fn redrive_dlq_messages(
            &self,
            topic: &str,
            job_ids: &[String],
        ) -> anyhow::Result<Vec<String>> {
            self.inner.redrive_dlq_messages(topic, job_ids).await
        }

        async fn discard_dlq_messages(
            &self,
            topic: &str,
            job_ids: &[String],
        ) -> anyhow::Result<Vec<String>> {
            self.inner.discard_dlq_messages(topic, job_ids).await
        }

        async fn find_dlq_messages(&self, topic: &str, job_ids: &[String]) -> Vec<Job> {
            self.inner.find_dlq_messages(topic, job_ids).await
        }

        async fn replace_dlq_message(
            &self,
            topic: &str,
            job_id: &str,
            fixed: &FixPayload<'_>,
        ) -> anyhow::Result<bool> {
            self.inner.replace_dlq_message(topic, job_id, fixed).await
        }

        async fn waiting(&self, topic: &str, look: Look<'_>) -> Waiting {
            self.inner.waiting(topic, look).await
        }

        fn runs(&self, topic: &str, job_id: &str, runs: bool) {
            self.inner.runs(topic, job_id, runs);
        }
    }

    // Shared scenario exercises the public stop/retry path with the same
    // three-delivery batch, varying only the single rejected requeue call.
    async fn assert_selective_requeue_failure_preserves_fifo(reject_requeue_call: usize) {
        let store = Arc::new(FaultInjectingStore {
            reject_requeue_call,
            ..FaultInjectingStore::default()
        });
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        adapter
            .setup_function_queue("turns", &function_queue_config())
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 3).await.unwrap();
        for receipt in ["first", "second", "third"] {
            adapter
                .publish_to_function_queue(
                    "turns",
                    "f",
                    json!({}),
                    receipt,
                    3,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .unwrap();
            assert_eq!(
                receiver.recv().await.unwrap().message_id.as_deref(),
                Some(receipt)
            );
        }
        adapter
            .publish_to_function_queue(
                "turns",
                "f",
                json!({}),
                "waiting",
                3,
                0,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();

        assert!(adapter.stop_function_queue_consumer("turns").await.is_err());
        assert_eq!(
            store.requeue_calls.load(Ordering::Relaxed),
            reject_requeue_call
        );
        assert_eq!(
            adapter.function_deliveries.lock().await.len(),
            4 - reject_requeue_call
        );
        adapter.stop_function_queue_consumer("turns").await.unwrap();
        let mut replacement = adapter.consume_function_queue("turns", 1).await.unwrap();
        let mut actual = Vec::new();
        for _ in 0..4 {
            let message = tokio::time::timeout(Duration::from_secs(5), replacement.recv())
                .await
                .unwrap()
                .unwrap();
            actual.push(message.message_id.unwrap());
            adapter
                .ack_function_queue("turns", message.delivery_id)
                .await
                .unwrap();
        }
        assert_eq!(actual, ["first", "second", "third", "waiting"]);
        assert_eq!(store.requeue_calls.load(Ordering::Relaxed), 4);
        adapter.shutdown().await;
        assert_eq!(store.topic_stats("turns").await.depth, 0);
    }

    #[tokio::test(start_paused = true)]
    async fn selective_requeue_failure_at_batch_start_preserves_fifo() {
        assert_selective_requeue_failure_preserves_fifo(1).await;
    }

    #[tokio::test(start_paused = true)]
    async fn selective_requeue_failure_in_batch_middle_preserves_fifo() {
        assert_selective_requeue_failure_preserves_fifo(2).await;
    }

    /// Tracks the maximum number of concurrent in-flight `call`s observed.
    #[derive(Default)]
    struct ConcurrencyGateInvoker {
        in_flight: AtomicUsize,
        max_seen: AtomicUsize,
        hold_ms: u64,
    }

    impl ConcurrencyGateInvoker {
        fn new(hold_ms: u64) -> Self {
            Self {
                in_flight: AtomicUsize::new(0),
                max_seen: AtomicUsize::new(0),
                hold_ms,
            }
        }

        fn max_seen(&self) -> usize {
            self.max_seen.load(Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl TestInvoker for ConcurrencyGateInvoker {
        async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            let now = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_seen.fetch_max(now, Ordering::SeqCst);
            sleep(Duration::from_millis(self.hold_ms)).await;
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            Ok(Some(json!({"ok": true})))
        }
    }
    test_invoker!(ConcurrencyGateInvoker);

    /// Records the order (and payload) of every `call`, sleeping a jittered
    /// delay first so a broken fifo poller (e.g. one that spawns handlers
    /// concurrently) would visibly scramble the order.
    #[derive(Default)]
    struct OrderRecordingInvoker {
        order: Mutex<Vec<i64>>,
    }

    impl OrderRecordingInvoker {
        async fn order(&self) -> Vec<i64> {
            self.order.lock().await.clone()
        }
    }

    #[async_trait]
    impl TestInvoker for OrderRecordingInvoker {
        async fn call(&self, _function_id: &str, payload: Value) -> Result<Option<Value>, String> {
            let n = payload.as_i64().unwrap_or_default();
            sleep(Duration::from_millis(jitter_ms(n as u64))).await;
            self.order.lock().await.push(n);
            Ok(Some(json!({"ok": true})))
        }
    }
    test_invoker!(OrderRecordingInvoker);

    fn config(overrides: SubscriberQueueConfig) -> Option<SubscriberQueueConfig> {
        Some(overrides)
    }

    /// Publishes a running call count (so tests wait on the event, not a
    /// timer) and records each call's time and payload. The first
    /// `fail_first` calls fail.
    struct SignalingInvoker {
        calls: tokio::sync::watch::Sender<usize>,
        call_times: Mutex<Vec<std::time::Instant>>,
        payloads: Mutex<Vec<Value>>,
        fail_first: usize,
    }

    impl SignalingInvoker {
        fn new(fail_first: usize) -> Self {
            Self {
                calls: tokio::sync::watch::Sender::new(0),
                call_times: Mutex::new(Vec::new()),
                payloads: Mutex::new(Vec::new()),
                fail_first,
            }
        }

        fn calls(&self) -> tokio::sync::watch::Receiver<usize> {
            self.calls.subscribe()
        }
    }

    #[async_trait]
    impl TestInvoker for SignalingInvoker {
        async fn call(&self, _function_id: &str, payload: Value) -> Result<Option<Value>, String> {
            self.call_times.lock().await.push(std::time::Instant::now());
            self.payloads.lock().await.push(payload);
            let mut call = 0;
            self.calls.send_modify(|count| {
                *count += 1;
                call = *count;
            });
            if call <= self.fail_first {
                Err("expected failure".to_string())
            } else {
                Ok(Some(json!({"ok": true})))
            }
        }
    }
    test_invoker!(SignalingInvoker);

    fn mode_config(fifo: bool) -> SubscriberQueueConfig {
        SubscriberQueueConfig {
            queue_mode: fifo.then(|| "fifo".to_string()),
            ..Default::default()
        }
    }

    // An idle subscriber wakes on the enqueue itself. Under a paused clock a
    // poll-driven consumer could only make progress by advancing virtual time
    // to its next tick (the old 100ms poll), which the 50ms timeout forbids;
    // the event-driven one delivers with zero virtual time elapsed.
    #[tokio::test(start_paused = true)]
    async fn idle_subscriber_wakes_on_enqueue_without_any_timer() {
        for fifo in [false, true] {
            let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
            let invoker = Arc::new(SignalingInvoker::new(0));
            let mut calls = invoker.calls();
            let adapter = BuiltinAdapter::new(store, invoker.clone());
            adapter
                .subscribe(
                    "demo",
                    "sub1",
                    Subscriber::new("backend"),
                    config(mode_config(fifo)),
                )
                .await;
            // With a paused clock this only returns once every task is idle:
            // the consumer has found the queue empty and parked.
            sleep(Duration::from_millis(10)).await;

            for round in 1..=3 {
                let enqueued_at = Instant::now();
                adapter
                    .enqueue("demo", json!(round), None, None)
                    .await
                    .unwrap();
                tokio::time::timeout(
                    Duration::from_millis(50),
                    calls.wait_for(|count| *count == round),
                )
                .await
                .expect("an idle consumer must wake on enqueue, not on a poll tick")
                .unwrap();
                assert_eq!(
                    enqueued_at.elapsed(),
                    Duration::ZERO,
                    "fifo={fifo}: delivery must not wait on any timer"
                );
            }
            adapter.shutdown().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn idle_function_queue_consumer_wakes_on_publish_without_any_timer() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store, Arc::new(FakeInvoker::default()));
        let config = function_queue_config();
        adapter
            .setup_function_queue("turns", &config)
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        sleep(Duration::from_millis(10)).await;

        for receipt in ["receipt-1", "receipt-2"] {
            let published_at = Instant::now();
            adapter
                .publish_to_function_queue(
                    "turns",
                    "harness::turn",
                    json!({"receipt": receipt}),
                    receipt,
                    config.max_retries,
                    config.backoff_ms,
                    None,
                    None,
                    None,
                    None,
                )
                .await
                .unwrap();
            let message = tokio::time::timeout(Duration::from_millis(50), receiver.recv())
                .await
                .expect("an idle function-queue consumer must wake on publish")
                .unwrap();
            assert_eq!(message.message_id.as_deref(), Some(receipt));
            assert_eq!(published_at.elapsed(), Duration::ZERO);
            // Acking frees the prefetch slot; the consumer then parks again
            // and must wake for the next publish just as fast.
            adapter
                .ack_function_queue("turns", message.delivery_id)
                .await
                .unwrap();
            sleep(Duration::from_millis(10)).await;
        }
        adapter.shutdown().await;
    }

    // A nacked job is retried at exactly its backoff due time: the consumer
    // arms a one-shot timer for the earliest delayed job instead of
    // re-checking on an interval (which would add up to a whole tick).
    #[tokio::test]
    async fn delayed_retry_is_delivered_at_its_due_time() {
        const BACKOFF_MS: u64 = 300;
        for fifo in [false, true] {
            let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
            let invoker = Arc::new(SignalingInvoker::new(1));
            let mut calls = invoker.calls();
            let adapter = BuiltinAdapter::new(store, invoker.clone());
            adapter
                .subscribe(
                    "demo",
                    "sub1",
                    Subscriber::new("backend"),
                    config(SubscriberQueueConfig {
                        max_retries: Some(3),
                        backoff_delay_ms: Some(BACKOFF_MS),
                        ..mode_config(fifo)
                    }),
                )
                .await;
            adapter
                .enqueue("demo", json!("job"), None, None)
                .await
                .unwrap();

            tokio::time::timeout(Duration::from_secs(2), calls.wait_for(|count| *count == 2))
                .await
                .expect("the retry should be delivered")
                .unwrap();
            let times = invoker.call_times.lock().await.clone();
            let gap = times[1] - times[0];
            assert!(
                gap >= Duration::from_millis(BACKOFF_MS - 2),
                "fifo={fifo}: retry delivered before its due time ({gap:?})"
            );
            assert!(
                gap < Duration::from_millis(BACKOFF_MS + 50),
                "fifo={fifo}: retry must fire at its due time, not a later tick ({gap:?})"
            );
            wait_until(|| async { adapter.topic_stats("demo").await.unwrap().delivered == 1 })
                .await;
            adapter.shutdown().await;
        }
    }

    // Lost wake-up guard: each enqueue lands while the consumer is finishing
    // the previous job and heading back to park, and no later enqueue exists
    // to rescue a missed signal — so a lost wake-up is a stuck round. Then
    // concurrent publishers race each other and the consumer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn no_lost_wakeup_when_enqueues_race_the_consumer_going_idle() {
        for fifo in [false, true] {
            let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
            let invoker = Arc::new(SignalingInvoker::new(0));
            let mut calls = invoker.calls();
            let adapter = Arc::new(BuiltinAdapter::new(store, invoker.clone()));
            adapter
                .subscribe(
                    "demo",
                    "sub1",
                    Subscriber::new("backend"),
                    config(mode_config(fifo)),
                )
                .await;

            for round in 1..=200usize {
                adapter
                    .enqueue("demo", json!(round), None, None)
                    .await
                    .unwrap();
                tokio::time::timeout(
                    Duration::from_secs(1),
                    calls.wait_for(|count| *count == round),
                )
                .await
                .unwrap_or_else(|_| panic!("fifo={fifo}: wake-up lost in round {round}"))
                .unwrap();
            }

            let mut publishers = JoinSet::new();
            for publisher in 0..4 {
                let adapter = Arc::clone(&adapter);
                publishers.spawn(async move {
                    for i in 0..50 {
                        adapter
                            .enqueue("demo", json!(1_000 + publisher * 100 + i), None, None)
                            .await
                            .unwrap();
                        tokio::task::yield_now().await;
                    }
                });
            }
            while publishers.join_next().await.is_some() {}
            tokio::time::timeout(
                Duration::from_secs(2),
                calls.wait_for(|count| *count == 400),
            )
            .await
            .unwrap_or_else(|_| panic!("fifo={fifo}: concurrent enqueues were not all woken"))
            .unwrap();
            adapter.shutdown().await;
        }
    }

    // Two consumers on one store queue (a same-id resubscribe racing the
    // detached drain of the previous one) are both woken by every enqueue,
    // yet each job is delivered exactly once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn two_consumers_on_one_store_queue_deliver_each_job_once() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(SignalingInvoker::new(0));
        let mut calls = invoker.calls();
        let consumer = |mode| {
            spawn_poller(
                Arc::clone(&store),
                invoker.clone(),
                PollerConfig {
                    queue_name: "shared".to_string(),
                    subscriber: Subscriber::new("backend"),
                    max_retries: 3,
                    backoff_ms: 1,
                },
                mode,
                4,
            )
        };
        let consumers = [consumer(Mode::Concurrent), consumer(Mode::Fifo)];

        for i in 0..200 {
            store.enqueue("shared", json!(i)).await.unwrap();
        }
        tokio::time::timeout(
            Duration::from_secs(2),
            calls.wait_for(|count| *count >= 200),
        )
        .await
        .expect("every job should be delivered")
        .unwrap();
        wait_until(|| {
            let store = store.clone();
            async move { store.topic_stats("shared").await.delivered == 200 }
        })
        .await;

        let mut delivered = invoker
            .payloads
            .lock()
            .await
            .iter()
            .map(|payload| payload.as_i64().unwrap())
            .collect::<Vec<_>>();
        delivered.sort_unstable();
        assert_eq!(delivered, (0..200).collect::<Vec<_>>());
        for consumer in consumers {
            let _ = consumer.cancel.send(());
            let _ = consumer.task.await;
        }
    }

    // (a) subscribe+enqueue delivers.
    #[tokio::test]
    async fn subscribe_then_enqueue_delivers() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter
            .enqueue("demo", json!({"hello": "world"}), None, None)
            .await
            .unwrap();

        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.calls().await.len() == 1 }
        })
        .await;
        assert_eq!(adapter.topic_stats("demo").await.unwrap().delivered, 1);
        adapter.shutdown().await;
    }

    // (g) enqueue fans out a separate copy to EVERY subscriber on the same
    // topic (broadcast) instead of the subscribers competing for one
    // shared queue — mirrors `adapter.rs:203-215`.
    #[tokio::test]
    async fn enqueue_fans_out_to_every_subscriber() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe("demo", "sub-a", Subscriber::new("fn-a"), None)
            .await;
        adapter
            .subscribe("demo", "sub-b", Subscriber::new("fn-b"), None)
            .await;

        for i in 0..3 {
            adapter.enqueue("demo", json!(i), None, None).await.unwrap();
        }

        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.calls().await.len() == 6 }
        })
        .await;

        let calls = invoker.calls().await;
        let fn_a_calls = calls.iter().filter(|(f, _)| f == "fn-a").count();
        let fn_b_calls = calls.iter().filter(|(f, _)| f == "fn-b").count();
        assert_eq!(fn_a_calls, 3, "fn-a should receive every enqueued message");
        assert_eq!(fn_b_calls, 3, "fn-b should receive every enqueued message");
        adapter.shutdown().await;
    }

    // enqueue onto a topic with no subscribers buffers directly on the
    // bare topic name (no internal-queue namespacing) — mirrors
    // `adapter.rs:216-218`.
    #[tokio::test]
    async fn enqueue_without_subscribers_buffers_on_bare_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker);

        adapter
            .enqueue("demo", json!("no subscribers yet"), None, None)
            .await
            .unwrap();

        assert_eq!(store.topic_stats("demo").await.depth, 1);
        let job = store
            .dequeue("demo")
            .await
            .unwrap()
            .expect("job should be on the bare topic");
        assert_eq!(job.payload, json!("no subscribers yet"));
    }

    // concurrency: 0 pauses consumption entirely — no clamp, matching the
    // engine (a semaphore with zero permits never yields one).
    #[tokio::test]
    async fn concurrency_zero_pauses_consumption() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe(
                "demo",
                "sub1",
                Subscriber::new("backend"),
                config(SubscriberQueueConfig {
                    concurrency: Some(0),
                    ..Default::default()
                }),
            )
            .await;
        adapter
            .enqueue("demo", json!({"hello": "world"}), None, None)
            .await
            .unwrap();

        sleep(Duration::from_millis(200)).await;
        assert!(
            invoker.calls().await.is_empty(),
            "concurrency: 0 must not deliver any message"
        );
        adapter.shutdown().await;
    }

    // (b) concurrency=3 -> 3 in-flight invocations observed, never more.
    #[tokio::test]
    async fn concurrency_limits_in_flight_invocations() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(ConcurrencyGateInvoker::new(60));
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe(
                "demo",
                "sub1",
                Subscriber::new("backend"),
                config(SubscriberQueueConfig {
                    concurrency: Some(3),
                    ..Default::default()
                }),
            )
            .await;
        for i in 0..12 {
            adapter.enqueue("demo", json!(i), None, None).await.unwrap();
        }

        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.max_seen() >= 3 }
        })
        .await;
        // Give any (incorrect) over-eager spawning a chance to show up.
        sleep(Duration::from_millis(100)).await;
        assert_eq!(invoker.max_seen(), 3);
        adapter.shutdown().await;
    }

    // (c) fifo -> strict ordering under 20 enqueues with random handler latency.
    #[tokio::test]
    async fn fifo_processes_strictly_in_order() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(OrderRecordingInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe(
                "demo",
                "sub1",
                Subscriber::new("backend"),
                config(SubscriberQueueConfig {
                    queue_mode: Some("fifo".to_string()),
                    // Deliberately set >1: fifo mode must ignore it (no
                    // grouped-fifo support) and still process one at a time.
                    concurrency: Some(5),
                    ..Default::default()
                }),
            )
            .await;
        for i in 0..20 {
            adapter.enqueue("demo", json!(i), None, None).await.unwrap();
        }

        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.order().await.len() == 20 }
        })
        .await;
        let order = invoker.order().await;
        let expected: Vec<i64> = (0..20).collect();
        assert_eq!(order, expected);
        adapter.shutdown().await;
    }

    // (d) failing handler -> DLQ after max_retries. Also exercises finding
    // 1's requirement that DLQ ops keep working against the bare topic
    // name a service function passes, even though the job actually lives
    // under the internal `demo::backend` queue.
    #[tokio::test]
    async fn failing_handler_moves_to_dlq_after_max_retries() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        invoker.fail_backend.store(true, Ordering::SeqCst);
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe(
                "demo",
                "sub1",
                Subscriber::new("backend"),
                config(SubscriberQueueConfig {
                    max_retries: Some(2),
                    backoff_delay_ms: Some(1),
                    ..Default::default()
                }),
            )
            .await;
        adapter
            .enqueue("demo", json!("job"), None, None)
            .await
            .unwrap();

        wait_until(|| async { adapter.dlq_count("demo").await.unwrap_or(0) > 0 }).await;

        assert_eq!(adapter.dlq_count("demo").await.unwrap(), 1);
        let peeked = adapter.dlq_peek("demo", 0, 10).await.unwrap();
        assert_eq!(peeked.len(), 1);
        assert_eq!(peeked[0]["attempts"], json!(2));
        let tries = peeked[0]["tries"].as_array().unwrap();
        assert_eq!(tries.len(), 2);
        assert!(tries.iter().all(|t| t["error"] == "backend failed"));

        // A topic's dead letter is the data itself: fixed, only the
        // subscriber that failed gets it again.
        invoker.fail_backend.store(false, Ordering::SeqCst);
        let id = peeked[0]["id"].as_str().unwrap();
        let fixed = json!({"function_id": "data that looks like an envelope"});
        assert!(
            adapter
                .replace_dlq_message("demo", id, &|_| Ok(fixed.clone()))
                .await
                .unwrap()
        );
        wait_until(|| async { invoker.calls().await.len() == 3 }).await;
        assert_eq!(
            invoker.calls().await[2],
            ("backend".to_string(), fixed.clone())
        );
        assert_eq!(adapter.dlq_count("demo").await.unwrap(), 0);
        assert!(
            !adapter
                .replace_dlq_message("demo", id, &|_| Ok(fixed.clone()))
                .await
                .unwrap()
        );
        adapter.shutdown().await;
    }

    /// A listener that is gone leaves its dead letters in the store: they are
    /// told of, by the topic, and taken by the store queue's own name.
    #[tokio::test]
    async fn what_a_gone_subscriber_left_is_still_told_of() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        invoker.fail_backend.store(true, Ordering::SeqCst);
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());
        let once = || {
            config(SubscriberQueueConfig {
                max_retries: Some(1),
                backoff_delay_ms: Some(1),
                ..Default::default()
            })
        };
        for (topic, id) in [("orders", "observer:a::b"), ("shop::paid", "@billing")] {
            adapter
                .subscribe(topic, id, Subscriber::new("backend"), once())
                .await;
            adapter
                .enqueue(topic, json!(topic), None, None)
                .await
                .unwrap();
            wait_until(|| async { adapter.dlq_count(topic).await.unwrap_or(0) == 1 }).await;
        }
        assert!(adapter.left_behind().await.is_empty());

        adapter
            .unsubscribe("orders", "observer:a::b", Duration::ZERO)
            .await;
        adapter
            .unsubscribe("shop::paid", "@billing", Duration::ZERO)
            .await;
        // As before for the older ids.
        assert!(adapter.list_topics().await.unwrap().is_empty());
        assert_eq!(adapter.dlq_count("orders").await.unwrap(), 0);
        let left = adapter.left_behind().await;
        let named: Vec<_> = left
            .iter()
            .map(|left| (left.topic.as_str(), left.queue.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                ("orders", "orders::observer:a::b"),
                ("shop::paid", "shop::paid::@billing"),
            ]
        );
        let there = adapter.dlq_peek(&left[0].queue, 0, 9).await.unwrap();
        assert_eq!(there[0]["payload"], "orders");

        // The same listener is back: it is its own again.
        adapter
            .subscribe(
                "orders",
                "observer:a::b",
                Subscriber::new("backend"),
                once(),
            )
            .await;
        assert_eq!(adapter.left_behind().await, left[1..]);
        assert_eq!(adapter.dlq_count("orders").await.unwrap(), 1);
        adapter.shutdown().await;
    }

    /// A named queue that is not set up now (its worker is still booting, or
    /// it is gone): its messages are in their envelope all the same.
    #[tokio::test]
    async fn a_fix_never_takes_an_envelope_for_the_data() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let envelope = json!({
            "function_id": "harness::turn", "data": {"to": "x"}, "message_id": "m1",
            "max_retries": 3, "backoff_ms": 10, "traceparent": null,
        });
        let mut own = envelope.clone();
        own["tenant"] = json!("acme");
        store.enqueue_call("turns", envelope.clone()).await.unwrap();
        store.enqueue("turns", own.clone()).await.unwrap();
        for _ in 0..2 {
            let job = store.dequeue("turns").await.unwrap().unwrap();
            store.nack_job("turns", job, 1, 1).await.unwrap();
        }
        let dead = store.dlq_messages("turns", 9).await;
        let to_y = |data: &Value| {
            let mut data = data.clone();
            data["to"] = json!("y");
            Ok(data)
        };
        let refused = adapter
            .replace_dlq_message("turns", &dead[0].id, &to_y)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("not set up"), "{refused}");
        assert_eq!(store.dlq_messages("turns", 9).await, dead);

        // Somebody's own message that only looks like one is the data itself.
        assert!(
            adapter
                .replace_dlq_message("turns", &dead[1].id, &to_y)
                .await
                .unwrap()
        );
        own["to"] = json!("y");
        assert_eq!(store.dequeue("turns").await.unwrap().unwrap().payload, own);

        adapter
            .setup_function_queue("turns", &FunctionQueueConfig::default())
            .await
            .unwrap();
        assert!(
            adapter
                .replace_dlq_message("turns", &dead[0].id, &to_y)
                .await
                .unwrap()
        );
        let mut fixed = envelope;
        fixed["data"] = json!({"to": "y"});
        assert_eq!(
            store.dequeue("turns").await.unwrap().unwrap().payload,
            fixed
        );
    }

    /// What this worker writes for a call, by somebody who publishes it.
    fn forged(function_id: &str) -> Value {
        json!({
            "function_id": function_id, "data": {"by": "a publisher"}, "message_id": "m1",
            "max_retries": 3, "backoff_ms": 1,
        })
    }

    /// Anybody may publish, and a call names any function. Published before
    /// the queue is defined, while it is, or once it is there: it never runs.
    #[tokio::test]
    async fn a_named_queue_runs_what_was_sent_to_it_and_nothing_that_was_published() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        assert!(!adapter.is_only_a_queue("turns").await);
        adapter
            .enqueue("turns", forged("a::1"), None, None)
            .await
            .unwrap();
        adapter
            .setup_function_queue("turns", &function_queue_config())
            .await
            .unwrap();
        assert!(adapter.is_only_a_queue("turns").await);
        adapter
            .enqueue("turns", forged("a::2"), None, None)
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("turns", 1).await.unwrap();
        adapter
            .enqueue("turns", forged("a::3"), None, None)
            .await
            .unwrap();
        wait_until(|| async { store.dlq_messages("turns", 9).await.len() == 3 }).await;

        // Nor when it is put back, one by one or all.
        let dead = store.dlq_messages("turns", 9).await;
        for one in &dead {
            assert!(one.tries[0].error.contains("published"), "{one:?}");
        }
        assert!(
            adapter
                .redrive_dlq_message("turns", &dead[0].id)
                .await
                .unwrap()
        );
        assert_eq!(adapter.redrive_dlq("turns").await.unwrap(), 2);

        // The first to come is the one that was sent.
        adapter
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                json!({}),
                "m2",
                3,
                1,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let message = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.function_id, "harness::turn");
        adapter
            .ack_function_queue("turns", message.delivery_id)
            .await
            .unwrap();
        wait_until(|| async { store.dlq_messages("turns", 9).await.len() == 3 }).await;
        assert!(receiver.try_recv().is_err());

        // With a listener the name is a topic too, and it gets its messages.
        adapter
            .subscribe("turns", "s1", Subscriber::new("backend"), None)
            .await;
        assert!(!adapter.is_only_a_queue("turns").await);
        adapter.shutdown().await;
    }

    /// `queue::replace` writes any data, all of it at once too: what it writes
    /// says no more than the message did.
    #[tokio::test]
    async fn a_fix_changes_no_function_and_makes_no_call_of_a_message() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let forge = |_: &Value| Ok(forged("a::1"));
        for name in ["later", "turns"] {
            store.enqueue(name, json!({})).await.unwrap();
        }
        // The queue of the subscriber `b` of `a`, and a named queue of that name.
        store
            .enqueue_call("a::b", forged("harness::turn"))
            .await
            .unwrap();
        for name in ["later", "turns", "a::b"] {
            let job = store.dequeue(name).await.unwrap().unwrap();
            store.nack_job(name, job, 1, 1).await.unwrap();
        }
        let id = |name: &'static str| {
            let store = store.clone();
            async move { store.dlq_messages(name, 1).await[0].id.clone() }
        };
        for name in ["turns", "a::b"] {
            adapter
                .setup_function_queue(name, &function_queue_config())
                .await
                .unwrap();
        }

        let refused = adapter
            .replace_dlq_message("turns", &id("turns").await, &forge)
            .await
            .unwrap_err();
        assert!(refused.to_string().contains("published"), "{refused}");

        // A topic's: its data is what was asked for, and stays data.
        assert!(
            adapter
                .replace_dlq_message("later", &id("later").await, &forge)
                .await
                .unwrap()
        );
        adapter
            .setup_function_queue("later", &function_queue_config())
            .await
            .unwrap();
        let mut receiver = adapter.consume_function_queue("later", 1).await.unwrap();
        wait_until(|| async { store.dlq_messages("later", 1).await.len() == 1 }).await;
        assert!(receiver.try_recv().is_err());

        // A call's: only its data, by whichever name it is asked for.
        adapter
            .subscribe("a", "b", Subscriber::new("backend"), Some(paused()))
            .await;
        assert!(
            adapter
                .replace_dlq_message("a", &id("a::b").await, &forge)
                .await
                .unwrap()
        );
        let fixed = store.dequeue("a::b").await.unwrap().unwrap().payload;
        assert_eq!(fixed["function_id"], "harness::turn");
        assert_eq!(fixed["data"], forged("a::1"));
        adapter.shutdown().await;
    }

    /// A subscription that takes nothing.
    fn paused() -> SubscriberQueueConfig {
        SubscriberQueueConfig {
            concurrency: Some(0),
            ..SubscriberQueueConfig::default()
        }
    }

    // DLQ ops (redrive_dlq, discard_dlq_message, dlq_count, dlq_peek)
    // resolve a bare topic across MULTIPLE subscribers by aggregating over
    // each one's internal queue — mirrors `adapter.rs:310-384`.
    #[tokio::test]
    async fn dlq_ops_resolve_bare_topic_across_multiple_subscribers() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        invoker.fail_backend.store(true, Ordering::SeqCst);
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        let retry_cfg = || {
            config(SubscriberQueueConfig {
                max_retries: Some(1),
                backoff_delay_ms: Some(1),
                ..Default::default()
            })
        };
        adapter
            .subscribe("demo", "sub-a", Subscriber::new("fn-a"), retry_cfg())
            .await;
        adapter
            .subscribe("demo", "sub-b", Subscriber::new("fn-b"), retry_cfg())
            .await;

        adapter
            .enqueue("demo", json!("job"), None, None)
            .await
            .unwrap();

        // Both subscribers get their own copy and both fail straight to
        // their own DLQ (max_retries: 1) -> dlq_count aggregates both.
        wait_until(|| async { adapter.dlq_count("demo").await.unwrap_or(0) >= 2 }).await;
        assert_eq!(adapter.dlq_count("demo").await.unwrap(), 2);

        let peeked = adapter.dlq_peek("demo", 0, 10).await.unwrap();
        assert_eq!(peeked.len(), 2);

        let job_id = peeked[0]["id"].as_str().unwrap().to_string();
        assert!(adapter.discard_dlq_message("demo", &job_id).await.unwrap());
        assert_eq!(adapter.dlq_count("demo").await.unwrap(), 1);

        let redriven = adapter.redrive_dlq("demo").await.unwrap();
        assert_eq!(redriven, 1);
        assert_eq!(adapter.dlq_count("demo").await.unwrap(), 0);

        adapter.shutdown().await;
    }

    /// Payloads delivered so far, sorted.
    async fn delivered(invoker: &SignalingInvoker) -> Vec<i64> {
        let mut delivered = invoker
            .payloads
            .lock()
            .await
            .iter()
            .filter_map(Value::as_i64)
            .collect::<Vec<_>>();
        delivered.sort_unstable();
        delivered
    }

    async fn depth(store: &Arc<dyn QueueStore>, queue_name: &str) -> u64 {
        store.topic_stats(queue_name).await.depth
    }

    /// Wait for the `count`th call, failing after 5 s (virtual time on a
    /// paused clock).
    async fn wait_for_calls(calls: &mut tokio::sync::watch::Receiver<usize>, count: usize) {
        let reached = tokio::time::timeout(Duration::from_secs(5), calls.wait_for(|n| *n >= count))
            .await
            .is_ok();
        assert!(reached, "expected {count} calls, got {}", *calls.borrow());
    }

    async fn routes_to(adapter: &BuiltinAdapter, topic: &str, id: &str) -> bool {
        adapter
            .topic_subscriptions
            .lock()
            .await
            .get(topic)
            .is_some_and(|ids| ids.contains(id))
    }

    /// A subscriber with one message delivered and acked, on a paused clock.
    async fn subscribed_with_one_delivery() -> (
        BuiltinAdapter,
        Arc<dyn QueueStore>,
        Arc<SignalingInvoker>,
        tokio::sync::watch::Receiver<usize>,
    ) {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(SignalingInvoker::new(0));
        let mut calls = invoker.calls();
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());
        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter.enqueue("demo", json!(1), None, None).await.unwrap();
        wait_for_calls(&mut calls, 1).await;
        wait_until(|| async { adapter.topic_stats("demo").await.unwrap().delivered == 1 }).await;
        (adapter, store, invoker, calls)
    }

    // An unsubscribed subscription's consumer stops at once, and its queue
    // keeps receiving the topic for the retention: nothing is delivered from
    // it, and nothing lands on the bare topic.
    #[tokio::test(start_paused = true)]
    async fn an_unsubscribed_queue_keeps_receiving_within_its_retention_and_nothing_is_consumed() {
        let (adapter, store, invoker, _calls) = subscribed_with_one_delivery().await;
        let queue_name = internal_queue_name("demo", "sub1");

        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(60))
            .await;
        for n in [2, 3] {
            adapter.enqueue("demo", json!(n), None, None).await.unwrap();
        }
        sleep(Duration::from_secs(59)).await;

        assert_eq!(delivered(&invoker).await, vec![1], "nothing is consumed");
        assert_eq!(depth(&store, &queue_name).await, 2);
        assert_eq!(depth(&store, "demo").await, 0, "nothing on the bare topic");
        assert!(routes_to(&adapter, "demo", "sub1").await);
        assert_eq!(adapter.topic_stats("demo").await.unwrap().depth, 2);
        adapter.shutdown().await;
    }

    // A subscribe of the same (topic, id) within the retention consumes the
    // queue: the backlog and what arrived meanwhile, each once. The pending
    // stop is cancelled, so the topic keeps routing past the old deadline.
    #[tokio::test(start_paused = true)]
    async fn resubscribing_within_the_retention_consumes_everything_once() {
        let (adapter, _store, invoker, mut calls) = subscribed_with_one_delivery().await;

        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(60))
            .await;
        for n in [2, 3] {
            adapter.enqueue("demo", json!(n), None, None).await.unwrap();
        }
        sleep(Duration::from_secs(30)).await;
        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend-again"), None)
            .await;
        wait_for_calls(&mut calls, 3).await;
        assert!(adapter.retained.lock().await.is_empty());

        // Past the deadline of the cancelled stop.
        sleep(Duration::from_secs(120)).await;
        assert!(routes_to(&adapter, "demo", "sub1").await);
        adapter.enqueue("demo", json!(4), None, None).await.unwrap();
        wait_for_calls(&mut calls, 4).await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(delivered(&invoker).await, vec![1, 2, 3, 4]);
        adapter.shutdown().await;
    }

    // When the retention ends with no subscribe, the topic stops routing to
    // the queue, which keeps what it holds for a later same-id subscribe.
    #[tokio::test(start_paused = true)]
    async fn after_the_retention_the_topic_stops_routing_and_the_backlog_stays() {
        let (adapter, store, invoker, mut calls) = subscribed_with_one_delivery().await;
        let queue_name = internal_queue_name("demo", "sub1");

        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(60))
            .await;
        adapter.enqueue("demo", json!(2), None, None).await.unwrap();
        sleep(Duration::from_secs(61)).await;
        assert!(!routes_to(&adapter, "demo", "sub1").await);
        assert!(adapter.retained.lock().await.is_empty());

        adapter.enqueue("demo", json!(3), None, None).await.unwrap();
        assert_eq!(depth(&store, &queue_name).await, 1, "only 2 is queued");
        assert_eq!(depth(&store, "demo").await, 1, "3 is on the bare topic");

        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        wait_for_calls(&mut calls, 2).await;
        sleep(Duration::from_secs(1)).await;
        assert_eq!(delivered(&invoker).await, vec![1, 2]);
        adapter.shutdown().await;
    }

    // A zero retention stops routing at once.
    #[tokio::test(start_paused = true)]
    async fn zero_retention_stops_routing_at_once() {
        let (adapter, store, invoker, _calls) = subscribed_with_one_delivery().await;
        let queue_name = internal_queue_name("demo", "sub1");

        adapter.unsubscribe("demo", "sub1", Duration::ZERO).await;
        assert!(!routes_to(&adapter, "demo", "sub1").await);
        assert!(adapter.retained.lock().await.is_empty());
        adapter.enqueue("demo", json!(2), None, None).await.unwrap();
        sleep(Duration::from_secs(1)).await;
        assert_eq!(depth(&store, &queue_name).await, 0);
        assert_eq!(depth(&store, "demo").await, 1);
        assert_eq!(delivered(&invoker).await, vec![1]);
        adapter.shutdown().await;
    }

    // A second unsubscribe of the same (topic, id) keeps the earlier stop:
    // a shorter retention moves it forward, a longer one leaves it, and zero
    // stops routing at once. One timer at a time; an unknown key is a no-op.
    #[tokio::test(start_paused = true)]
    async fn unsubscribing_twice_keeps_the_earlier_stop() {
        let (adapter, _store, _invoker, _calls) = subscribed_with_one_delivery().await;

        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(60))
            .await;
        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(10))
            .await;
        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(600))
            .await;
        assert_eq!(adapter.retained.lock().await.len(), 1);
        sleep(Duration::from_secs(9)).await;
        assert!(routes_to(&adapter, "demo", "sub1").await);
        sleep(Duration::from_secs(2)).await;
        assert!(
            !routes_to(&adapter, "demo", "sub1").await,
            "the 10 s stop stands"
        );

        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(60))
            .await;
        adapter.unsubscribe("demo", "sub1", Duration::ZERO).await;
        assert!(!routes_to(&adapter, "demo", "sub1").await);
        assert!(adapter.retained.lock().await.is_empty());

        adapter
            .unsubscribe("demo", "missing", Duration::from_secs(60))
            .await;
        assert!(adapter.retained.lock().await.is_empty());
        assert!(!routes_to(&adapter, "demo", "missing").await);
        adapter.shutdown().await;
    }

    // A group's subscription that moves to the member that stays (unsubscribe
    // with retention, then subscribe toward the other member) keeps routing
    // and delivering past the retention.
    #[tokio::test(start_paused = true)]
    async fn a_subscription_reopened_toward_another_subscriber_keeps_delivering() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store, invoker.clone());
        adapter
            .subscribe("demo", "@billing", Subscriber::new("member-a"), None)
            .await;
        adapter
            .unsubscribe("demo", "@billing", Duration::from_secs(60))
            .await;
        adapter
            .subscribe("demo", "@billing", Subscriber::new("member-b"), None)
            .await;
        adapter.enqueue("demo", json!(1), None, None).await.unwrap();
        sleep(Duration::from_secs(120)).await;
        adapter.enqueue("demo", json!(2), None, None).await.unwrap();
        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.calls().await.len() == 2 }
        })
        .await;
        assert_eq!(
            invoker.calls().await,
            vec![
                ("member-b".to_string(), json!(1)),
                ("member-b".to_string(), json!(2))
            ]
        );
        adapter.shutdown().await;
    }

    /// A file store of its own, gone with the test.
    struct Restarts {
        dir: std::path::PathBuf,
        invoker: Arc<FakeInvoker>,
    }

    impl Restarts {
        fn new() -> Self {
            Self {
                dir: std::env::temp_dir().join(format!("queue_routes_{}", uuid::Uuid::new_v4())),
                invoker: Arc::new(FakeInvoker::default()),
            }
        }

        /// The adapter of a queue worker that starts on what the last one left.
        async fn start(&self, retain: Duration) -> (BuiltinAdapter, Arc<dyn QueueStore>) {
            let store: Arc<dyn QueueStore> = Arc::new(
                crate::store::FileStore::open_dir(&self.dir, 60_000)
                    .await
                    .unwrap(),
            );
            let adapter = BuiltinAdapter::new(store.clone(), self.invoker.clone());
            adapter.restore_routes(retain).await.unwrap();
            (adapter, store)
        }
    }

    impl Drop for Restarts {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    // The queue worker restarts, and a message is published before its
    // subscribers are back: each of them still gets it, once. It went to the
    // bare topic before, where no subscriber ever looks.
    #[tokio::test(start_paused = true)]
    async fn a_message_published_right_after_a_restart_reaches_every_subscriber() {
        let restarts = Restarts::new();
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        for id in ["observer:a", "@billing"] {
            adapter
                .subscribe("orders", id, Subscriber::new(id), None)
                .await;
        }
        adapter.shutdown().await;
        drop(adapter);

        let (adapter, store) = restarts.start(Duration::from_secs(30)).await;
        adapter
            .enqueue("orders", json!("early"), None, None)
            .await
            .unwrap();
        assert_eq!(
            depth(&store, "orders").await,
            0,
            "nothing on the bare topic"
        );
        assert_eq!(adapter.topic_stats("orders").await.unwrap().depth, 2);

        for id in ["observer:a", "@billing"] {
            adapter
                .subscribe("orders", id, Subscriber::new(id), None)
                .await;
        }
        assert!(adapter.retained.lock().await.is_empty());
        sleep(Duration::from_secs(120)).await;
        let mut calls = restarts.invoker.calls().await;
        calls.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            calls,
            vec![
                ("@billing".to_string(), json!("early")),
                ("observer:a".to_string(), json!("early")),
            ]
        );
        assert!(routes_to(&adapter, "orders", "observer:a").await);
        adapter.shutdown().await;
    }

    // A subscriber that does not come back after the restart is treated as one
    // that left: the topic stops routing to it when the retention ends, also
    // in the worker after this one. One that left before the restart, and whose
    // retention ended, is not routed to at all.
    #[tokio::test(start_paused = true)]
    async fn a_subscriber_that_does_not_come_back_after_a_restart_is_forgotten() {
        let restarts = Restarts::new();
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        for id in ["stays", "gone", "left"] {
            adapter
                .subscribe("orders", id, Subscriber::new(id), None)
                .await;
        }
        adapter
            .unsubscribe("orders", "left", Duration::from_secs(5))
            .await;
        sleep(Duration::from_secs(6)).await;
        adapter.shutdown().await;
        drop(adapter);

        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        assert!(!routes_to(&adapter, "orders", "left").await);
        adapter
            .subscribe("orders", "stays", Subscriber::new("stays"), None)
            .await;
        sleep(Duration::from_secs(29)).await;
        assert!(routes_to(&adapter, "orders", "gone").await);
        sleep(Duration::from_secs(2)).await;
        assert!(!routes_to(&adapter, "orders", "gone").await);
        assert!(routes_to(&adapter, "orders", "stays").await);
        adapter.shutdown().await;
        drop(adapter);

        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        assert!(!routes_to(&adapter, "orders", "gone").await);
        assert!(routes_to(&adapter, "orders", "stays").await);
        adapter.shutdown().await;
    }

    // The publisher hears of a message that was not stored.
    #[tokio::test]
    async fn a_publish_that_is_not_stored_fails() {
        let restarts = Restarts::new();
        let (adapter, store) = restarts.start(Duration::from_secs(30)).await;
        for id in ["a", "b"] {
            let paused = SubscriberQueueConfig {
                concurrency: Some(0),
                ..Default::default()
            };
            adapter
                .subscribe("orders", id, Subscriber::new(id), Some(paused))
                .await;
        }
        // Every append fails while a directory stands where the journal goes.
        let journal = restarts.dir.join("queue_store.journal");
        std::fs::create_dir(&journal).unwrap();
        for topic in ["orders", "nobody-listens"] {
            let error = adapter
                .enqueue(topic, json!(1), None, None)
                .await
                .expect_err("the message was not stored");
            assert!(error.to_string().contains(topic), "{error:#}");
        }
        assert_eq!(adapter.topic_stats("orders").await.unwrap().depth, 0);
        assert_eq!(depth(&store, "nobody-listens").await, 0);

        std::fs::remove_dir(&journal).unwrap();
        adapter
            .enqueue("orders", json!(1), None, None)
            .await
            .unwrap();
        assert_eq!(adapter.topic_stats("orders").await.unwrap().depth, 2);
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn a_damaged_routes_file_is_kept_and_does_not_stop_the_start() {
        let restarts = Restarts::new();
        std::fs::create_dir_all(&restarts.dir).unwrap();
        // What a power loss can leave of a file that was renamed and not synced.
        std::fs::write(restarts.dir.join("queue_routes.json"), "").unwrap();
        let store: Arc<dyn QueueStore> = Arc::new(
            crate::store::FileStore::open_dir(&restarts.dir, 60_000)
                .await
                .unwrap(),
        );
        let adapter = BuiltinAdapter::new(store, restarts.invoker.clone());
        adapter
            .restore_routes(Duration::from_secs(30))
            .await
            .expect("the worker starts: its messages are intact");
        let kept: Vec<_> = std::fs::read_dir(&restarts.dir)
            .unwrap()
            .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
            .filter(|name| name.starts_with("queue_routes.damaged-"))
            .collect();
        assert_eq!(kept.len(), 1, "{kept:?}");
    }

    #[tokio::test]
    async fn routes_that_were_not_saved_are_saved_at_the_next_change() {
        let restarts = Restarts::new();
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        // The write fails while a directory stands where the new file goes.
        let tmp = restarts.dir.join("queue_routes.json.tmp");
        std::fs::create_dir_all(&tmp).unwrap();
        adapter
            .subscribe("orders", "a", Subscriber::new("a"), None)
            .await;
        std::fs::remove_dir(&tmp).unwrap();
        adapter
            .subscribe("orders", "b", Subscriber::new("b"), None)
            .await;
        adapter.unsubscribe("orders", "b", Duration::ZERO).await;
        adapter.shutdown().await;
        drop(adapter);
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        assert!(routes_to(&adapter, "orders", "a").await);
    }

    // An adapter that a failed change of the configuration drops without
    // `shutdown` (runtime.rs, `apply_config_locked`, the two first error ways).
    #[tokio::test(start_paused = true)]
    async fn a_dropped_adapter_writes_no_routes_later() {
        let restarts = Restarts::new();
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        adapter
            .subscribe("orders", "x", Subscriber::new("x"), None)
            .await;
        adapter.shutdown().await;
        drop(adapter);

        let (dropped, _) = restarts.start(Duration::from_secs(30)).await;
        drop(dropped);
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        for id in ["x", "y"] {
            adapter
                .subscribe("orders", id, Subscriber::new(id), None)
                .await;
        }
        sleep(Duration::from_secs(31)).await;
        adapter.shutdown().await;
        drop(adapter);
        let (adapter, _) = restarts.start(Duration::from_secs(30)).await;
        assert!(routes_to(&adapter, "orders", "y").await);
    }

    // Shutdown ends a pending retention's timer without waiting for it.
    #[tokio::test(start_paused = true)]
    async fn shutdown_cancels_a_pending_retention() {
        let (adapter, _store, _invoker, _calls) = subscribed_with_one_delivery().await;
        adapter
            .unsubscribe("demo", "sub1", Duration::from_secs(3_600))
            .await;
        // The timer's, which does not keep its adapter's map.
        assert_eq!(Arc::weak_count(&adapter.retained), 1);

        let started = Instant::now();
        adapter.shutdown().await;
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert!(adapter.retained.lock().await.is_empty());
        assert_eq!(
            Arc::weak_count(&adapter.retained),
            0,
            "the timer task is gone"
        );
    }

    // A retention too long to add to the clock never panics; it stops
    // routing only on a later zero-retention unsubscribe.
    #[tokio::test(start_paused = true)]
    async fn an_unbounded_retention_keeps_routing() {
        let (adapter, _store, _invoker, _calls) = subscribed_with_one_delivery().await;
        adapter.unsubscribe("demo", "sub1", Duration::MAX).await;
        sleep(Duration::from_secs(86_400 * 365)).await;
        assert!(routes_to(&adapter, "demo", "sub1").await);
        adapter.unsubscribe("demo", "sub1", Duration::ZERO).await;
        assert!(!routes_to(&adapter, "demo", "sub1").await);
        adapter.shutdown().await;
    }

    // (e) unsubscribe with no retention stops delivery but keeps the durable
    // backlog: the buffered messages survive for a later same-id resubscribe
    // to drain.
    #[tokio::test]
    async fn unsubscribe_stops_delivery_and_keeps_backlog_for_rearm() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe(
                "demo",
                "sub1",
                Subscriber::new("backend"),
                Some(SubscriberQueueConfig {
                    concurrency: Some(0),
                    ..Default::default()
                }),
            )
            .await;
        adapter
            .enqueue("demo", json!("queued"), None, None)
            .await
            .unwrap();
        let queue_name = internal_queue_name("demo", "sub1");
        assert_eq!(store.topic_stats(&queue_name).await.depth, 1);

        adapter.unsubscribe("demo", "sub1", Duration::ZERO).await;
        assert_eq!(
            store.topic_stats(&queue_name).await.depth,
            1,
            "the backlog is durable state and must survive unsubscribe"
        );

        store.enqueue("demo", json!("after")).await.unwrap();
        sleep(Duration::from_millis(120)).await;
        assert!(invoker.calls().await.is_empty());

        // Re-arming under the same id resumes exactly where it left off.
        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        wait_until(|| {
            let invoker = invoker.clone();
            async move { !invoker.calls().await.is_empty() }
        })
        .await;
        assert_eq!(
            invoker.calls().await,
            vec![("backend".to_string(), json!("queued"))],
            "the kept backlog drains; the bare-topic publish stays buffered"
        );
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn unsubscribe_detaches_while_the_inflight_delivery_completes() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(GatedInvoker::default());
        let adapter = Arc::new(BuiltinAdapter::new(store.clone(), invoker.clone()));

        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter
            .enqueue("demo", json!("inflight"), None, None)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), invoker.started.notified())
            .await
            .expect("delivery should start");

        // Returns promptly even though a delivery is parked mid-invocation:
        // unsubscribe must never stall the control plane (the subscribers
        // hold their registrations lock across this call) behind one slow
        // job.
        tokio::time::timeout(
            Duration::from_secs(1),
            adapter.unsubscribe("demo", "sub1", Duration::ZERO),
        )
        .await
        .expect("unsubscribe must not wait for the in-flight invocation");

        // The detached delivery still runs to completion and acks — it is
        // never aborted, so redelivery can't double-execute its side effects.
        invoker.release.notify_one();
        wait_until(|| {
            let invoker = invoker.clone();
            async move { invoker.completed.lock().await.as_slice() == [json!("inflight")] }
        })
        .await;
        let queue_name = internal_queue_name("demo", "sub1");
        wait_until(|| {
            let store = store.clone();
            let queue_name = queue_name.clone();
            async move { store.topic_stats(&queue_name).await.delivered == 1 }
        })
        .await;
        adapter.shutdown().await;
    }

    // The routing lock is released before store I/O: one parked write delays
    // its own topic only, never the whole worker.
    #[tokio::test]
    async fn publish_blocked_on_store_io_does_not_block_other_topics() {
        let store = Arc::new(FaultInjectingStore::default());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = Arc::new(BuiltinAdapter::new(store.clone(), invoker.clone()));

        let paused = Some(SubscriberQueueConfig {
            concurrency: Some(0),
            ..Default::default()
        });
        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), paused.clone())
            .await;
        adapter
            .subscribe("other", "sub2", Subscriber::new("backend"), paused)
            .await;

        let entered = store.entered.notified();
        let publishing = {
            let adapter = adapter.clone();
            tokio::spawn(async move {
                adapter
                    .enqueue("demo", json!("racing"), None, None)
                    .await
                    .unwrap();
            })
        };
        tokio::time::timeout(Duration::from_secs(1), entered)
            .await
            .expect("publish should reach the store");

        tokio::time::timeout(
            Duration::from_secs(1),
            adapter.enqueue("other", json!("free"), None, None),
        )
        .await
        .expect("an unrelated topic's publish must not wait on demo's store write")
        .unwrap();
        assert_eq!(
            store
                .inner
                .topic_stats(&internal_queue_name("other", "sub2"))
                .await
                .depth,
            1
        );

        store.release.notify_one();
        tokio::time::timeout(Duration::from_secs(1), publishing)
            .await
            .expect("the gated publish should finish once released")
            .unwrap();
        assert_eq!(
            store
                .inner
                .topic_stats(&internal_queue_name("demo", "sub1"))
                .await
                .depth,
            1
        );
        adapter.shutdown().await;
    }

    // Duplicate (topic, id) subscribe is a warn+no-op, not a silent replace.
    #[tokio::test]
    async fn duplicate_subscription_is_noop() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker.clone());

        adapter
            .subscribe("demo", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter
            .subscribe("demo", "sub1", Subscriber::new("other-backend"), None)
            .await;
        assert_eq!(adapter.subscriptions.lock().await.len(), 1);
        adapter.shutdown().await;
    }

    // dlq_peek returns store DLQ jobs as JSON.
    #[tokio::test]
    async fn dlq_peek_returns_store_jobs_as_json() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let invoker = Arc::new(FakeInvoker::default());
        let adapter = BuiltinAdapter::new(store.clone(), invoker);

        store.enqueue("demo", json!("job")).await.unwrap();
        let job = store.dequeue("demo").await.unwrap().unwrap();
        store.nack_job("demo", job, 1, 1).await.unwrap();

        let peeked = adapter.dlq_peek("demo", 0, 10).await.unwrap();
        assert_eq!(peeked.len(), 1);
        assert_eq!(peeked[0]["payload"], json!("job"));
        assert_eq!(peeked[0]["attempts"], json!(1));
    }

    /// A topic `q` with a subscription and a function queue also named `q`,
    /// holding one dead-lettered function-queue job. Returns that job's id.
    async fn subscribed_function_queue_with_one_dead_letter(
        store: &Arc<dyn QueueStore>,
        adapter: &BuiltinAdapter,
    ) -> String {
        adapter
            .subscribe("q", "sub1", Subscriber::new("backend"), None)
            .await;
        adapter
            .setup_function_queue("q", &function_queue_config())
            .await
            .unwrap();
        adapter
            .publish_to_function_queue(
                "q",
                "harness::turn",
                Value::Null,
                "receipt-1",
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        let job = store.dequeue("q").await.unwrap().unwrap();
        let job_id = job.id.clone();
        store.nack_job("q", job, 1, 1).await.unwrap();
        job_id
    }

    #[tokio::test]
    async fn topic_stats_counts_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        assert_eq!(adapter.topic_stats("q").await.unwrap().dlq_depth, 1);
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn dlq_count_counts_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        assert_eq!(adapter.dlq_count("q").await.unwrap(), 1);
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn dlq_peek_shows_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let job_id = subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        let peeked = adapter.dlq_peek("q", 0, 10).await.unwrap();
        assert_eq!(peeked.len(), 1);
        assert_eq!(peeked[0]["id"], json!(job_id));
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn redrive_dlq_reaches_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        assert_eq!(adapter.redrive_dlq("q").await.unwrap(), 1);
        let stats = store.topic_stats("q").await;
        assert_eq!((stats.depth, stats.dlq_depth), (1, 0));
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn redrive_dlq_message_reaches_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let job_id = subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        assert!(adapter.redrive_dlq_message("q", &job_id).await.unwrap());
        let stats = store.topic_stats("q").await;
        assert_eq!((stats.depth, stats.dlq_depth), (1, 0));
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn discard_dlq_message_reaches_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        let job_id = subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;

        assert!(adapter.discard_dlq_message("q", &job_id).await.unwrap());
        let stats = store.topic_stats("q").await;
        assert_eq!((stats.depth, stats.dlq_depth), (0, 0));
        adapter.shutdown().await;
    }

    #[tokio::test]
    async fn list_topics_counts_a_function_queue_sharing_a_subscribed_topic() {
        let store: Arc<dyn QueueStore> = Arc::new(InMemoryStore::new());
        let adapter = BuiltinAdapter::new(store.clone(), Arc::new(FakeInvoker::default()));
        subscribed_function_queue_with_one_dead_letter(&store, &adapter).await;
        adapter.redrive_dlq("q").await.unwrap();

        let topics = adapter.list_topics().await.unwrap();
        assert_eq!(topics.len(), 1);
        assert_eq!((topics[0].name.as_str(), topics[0].depth), ("q", 1));
        adapter.shutdown().await;
    }
}

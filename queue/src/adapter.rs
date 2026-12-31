//! `QueueAdapter` trait — the transport abstraction every queue backend
//! (builtin in-process store, RabbitMQ, SQS, ...) implements.
//!
//! Ported from the engine builtin `iii-queue` worker
//! (`engine/src/workers/queue/mod.rs:40-160`). Seams applied for the
//! standalone worker: the engine trait is invoked from `Arc<Engine>`
//! call sites; here adapters are driven by the worker's own subscribers
//! and invoke functions through `Arc<dyn crate::subscribers::Invoker>` instead.
//! Telemetry/tracing spans present on the engine's trait methods are
//! dropped — the worker emits its own `tracing` events at call sites.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{RwLock, mpsc};

use crate::stamp::Stamp;
use crate::store::{Look, TopicStats, Waiting};
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::Subscriber;
use crate::tries::Try;

/// Summary of a known queue topic, returned by [`QueueAdapter::list_topics`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TopicInfo {
    pub name: String,
    pub depth: u64,
}

/// A message handed from a function-queue adapter to the consumer loop.
///
/// Ported from the engine builtin's `QueueMessage`
/// (`engine/src/workers/queue/message.rs`). Only used by the
/// function-queue transport path (`consume_function_queue` and friends),
/// which is call-site-less until the engine `QueueEnqueuer` cut lands.
#[derive(Debug, Clone)]
pub struct QueueMessage {
    /// Adapter-specific tag for ack/nack (e.g. RabbitMQ delivery tag).
    pub delivery_id: u64,
    /// The function to invoke.
    pub function_id: String,
    /// The payload to pass to the function.
    pub data: Value,
    /// Current attempt number (derived from transport-native retry count).
    pub attempt: u32,
    /// Publisher-assigned message ID for tracking and cancellation.
    pub message_id: Option<String>,
    /// W3C traceparent header for distributed tracing.
    pub traceparent: Option<String>,
    /// W3C baggage header for context propagation.
    pub baggage: Option<String>,
    /// Target namespace captured at enqueue. `None` identifies a legacy
    /// namespace-less message, which the consumer resolves in `default`.
    pub namespace: Option<String>,
    /// The conversation that queued it. `None` when no conversation did, and
    /// on a message of a version that didn't keep it.
    pub stamp: Option<Stamp>,
}

/// Where a delivery is, from when [`QueueAdapter::consume_function_queue`]
/// hands it out until it is settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// It waits for the ones before it in its group.
    Behind,
    /// Nobody runs its function now: it waits until somebody does.
    Held,
    /// Its function is called. What a transport takes a delivery for that it
    /// was told nothing about.
    Runs,
}

pub const DEFAULT_FUNCTION_QUEUE_TIMEOUT_MS: u64 = 30 * 60 * 1_000;

/// Per-function-queue transport settings, passed to
/// [`QueueAdapter::setup_function_queue`].
///
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FunctionQueueConfig {
    /// Maximum retries after the initial delivery before a message is sent
    /// to the dead-letter queue.
    pub max_retries: u32,
    /// Number of messages processed concurrently.
    pub concurrency: u32,
    /// Maximum time in milliseconds allowed for one target-function
    /// invocation.
    pub timeout_ms: u64,
    /// Queue scheduling mode. Supported values are `standard` and `fifo`.
    #[serde(rename = "type")]
    pub r#type: String,
    /// Payload field used to partition FIFO messages into independently
    /// ordered groups.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_group_field: Option<String>,
    /// Base delay in milliseconds for the exponential retry backoff.
    pub backoff_ms: u64,
    /// Deprecated and ignored. Consumers are event-driven: an enqueue wakes
    /// an idle consumer immediately and a delayed retry fires at its due
    /// time, so there is no poll interval. Still accepted (any value) so
    /// existing definitions keep deserializing under `deny_unknown_fields`.
    pub poll_interval_ms: u64,
    /// Re-deliver an invocation inside the same queue attempt when the engine
    /// restarts while it is in flight. This is only safe for consumers whose
    /// own durable checkpoints make duplicate delivery idempotent.
    pub redeliver_on_engine_restart: bool,
    /// Declares the queue as a RabbitMQ priority queue with this many
    /// priority levels (`x-max-priority`). `None` means not a priority
    /// queue. RabbitMQ-only; other adapters ignore it. Added (rather than
    /// part of the original minimal port) so
    /// [`QueueAdapter::setup_function_queue`] can pass it through to the
    /// RabbitMQ adapter's topology setup.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_priority: Option<u8>,
    /// Payload field whose non-negative integer value supplies message
    /// priority when the adapter supports priority queues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority_field: Option<String>,
}

impl Default for FunctionQueueConfig {
    fn default() -> Self {
        Self {
            max_retries: 3,
            concurrency: 10,
            timeout_ms: DEFAULT_FUNCTION_QUEUE_TIMEOUT_MS,
            r#type: "standard".to_string(),
            message_group_field: None,
            backoff_ms: 1_000,
            poll_interval_ms: 100,
            redeliver_on_engine_restart: false,
            max_priority: None,
            priority_field: None,
        }
    }
}

impl FunctionQueueConfig {
    pub fn validate(&self, queue_name: &str) -> Result<(), String> {
        if queue_name.trim().is_empty() {
            return Err("queue name is required".to_string());
        }
        if queue_name.trim() != queue_name {
            return Err("queue name must not have leading or trailing whitespace".to_string());
        }
        if self.concurrency == 0 {
            return Err(format!(
                "queue '{queue_name}' concurrency must be greater than zero"
            ));
        }
        if self.timeout_ms == 0 {
            return Err(format!(
                "queue '{queue_name}' timeout_ms must be greater than zero"
            ));
        }
        if !matches!(self.r#type.as_str(), "standard" | "fifo") {
            return Err(format!(
                "queue '{queue_name}' type must be either 'standard' or 'fifo'"
            ));
        }
        if self.r#type == "fifo"
            && self
                .message_group_field
                .as_deref()
                .is_none_or(|field| field.trim().is_empty())
        {
            return Err(format!(
                "queue '{queue_name}' with type 'fifo' requires message_group_field"
            ));
        }
        if self
            .message_group_field
            .as_deref()
            .is_some_and(|field| field.trim().is_empty())
        {
            return Err(format!(
                "queue '{queue_name}' message_group_field must not be empty"
            ));
        }
        if self
            .priority_field
            .as_deref()
            .is_some_and(|field| field.trim().is_empty())
        {
            return Err(format!(
                "queue '{queue_name}' priority_field must not be empty"
            ));
        }
        if self.max_priority == Some(0) {
            return Err(format!(
                "queue '{queue_name}' max_priority must be greater than zero"
            ));
        }
        Ok(())
    }
}

/// What a transport can tell of its queues, and do to a dead letter. A screen
/// shows what this one can and says the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Abilities {
    /// It retries, and keeps the messages that gave up.
    pub dead: bool,
    /// `delivered` and `failed` count; otherwise both are always zero.
    pub totals: bool,
    /// It can say what waits without taking it (`queue::waiting`).
    pub waiting: bool,
    /// It can put a dead letter back with other data in one step
    /// (`queue::replace`).
    pub replace: bool,
}

/// A store queue that still holds messages of `topic` and that nothing takes
/// from: its subscriber is gone, or its named queue is not set up now. The
/// adapter's calls take `queue` in place of a topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftBehind {
    pub topic: String,
    pub queue: String,
}

/// How long a search by id looks when nobody says.
pub const LOOK: Duration = Duration::from_secs(10);

/// How far a search came that ended before the list did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookedAt {
    pub looked_at: u64,
    /// About how many there are.
    pub of: u64,
}

/// What a search by id found. A transport that gives its messages from their
/// head only can run out of time: then `short` says how far it came, and the
/// ones that are not in `found` may still be there.
#[derive(Debug, Clone, PartialEq)]
pub struct Found<T> {
    pub found: Vec<T>,
    pub short: Option<LookedAt>,
}

impl<T> From<Vec<T>> for Found<T> {
    fn from(found: Vec<T>) -> Self {
        Self { found, short: None }
    }
}

/// Makes a dead letter's new data of the one it has: what the function gets,
/// without the envelope of a named queue. An error refuses, and nothing
/// changes.
pub type FixData<'a> = dyn Fn(&Value) -> anyhow::Result<Value> + Send + Sync + 'a;

/// Transport abstraction implemented by every queue backend adapter
/// (builtin in-process store, RabbitMQ, SQS, ...).
///
/// Ported from the engine builtin's `QueueAdapter`
/// (`engine/src/workers/queue/mod.rs:52-159`).
#[allow(clippy::too_many_arguments)]
#[async_trait]
pub trait QueueAdapter: Send + Sync + 'static {
    /// Enqueue a message onto `topic`. `stamp` is kept beside `data`, and each
    /// delivery hands it to [`Subscriber::deliver`].
    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        traceparent: Option<String>,
        baggage: Option<String>,
        stamp: Option<Stamp>,
    );

    /// Register a subscription (`id`) on `topic` that hands each delivered
    /// message to `subscriber` ([`Subscriber::deliver`]), a
    /// `queue::on-message` observer. Its target's result drives ack, retry
    /// and DLQ.
    async fn subscribe(
        &self,
        topic: &str,
        id: &str,
        subscriber: Subscriber,
        queue_config: Option<SubscriberQueueConfig>,
    );

    /// Remove a previously registered subscriber. Its consumer stops at
    /// once: nothing more is delivered from its queue. The queue keeps
    /// receiving `topic`'s messages for `retain`, and a [`Self::subscribe`]
    /// of the same `(topic, id)` within it consumes everything the queue
    /// holds, including what arrived meanwhile. When `retain` ends with no
    /// such subscribe, `topic` stops routing to the queue, which keeps what
    /// it holds for a later subscribe of the same id. `Duration::ZERO` stops
    /// routing at once. An unsubscribe of a `(topic, id)` whose routing is
    /// already pending a stop keeps the earlier of the two stops. Adapters
    /// whose queues stay bound to the topic (RabbitMQ), or that hold no queue
    /// (Redis pub/sub), ignore `retain`.
    async fn unsubscribe(&self, topic: &str, id: &str, retain: Duration);

    /// Redrive every dead-lettered message on `topic` back onto the live
    /// queue. Returns the number of messages redriven.
    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64>;

    /// Redrive a single dead-lettered message by ID. Returns `true` if the
    /// message was found and redriven.
    async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool>;

    /// Discard a single dead-lettered message by ID. Returns `true` if the
    /// message was found and discarded.
    async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool>;

    /// Redrive the dead-lettered messages with these ids, in this order, once
    /// found: a search that takes time ends `within` this. Answers the ones
    /// that were there.
    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        let mut found = Vec::new();
        for message_id in message_ids {
            if self.redrive_dlq_message(topic, message_id).await? {
                found.push(message_id.clone());
            }
        }
        Ok(found.into())
    }

    /// As [`Self::redrive_dlq_messages`], discarding them.
    async fn discard_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        let mut found = Vec::new();
        for message_id in message_ids {
            if self.discard_dlq_message(topic, message_id).await? {
                found.push(message_id.clone());
            }
        }
        Ok(found.into())
    }

    /// The dead letters with these ids that are there, wherever they are in
    /// the list, as [`Self::dlq_peek`] shows them. `within` as in
    /// [`Self::redrive_dlq_messages`].
    async fn dlq_find(
        &self,
        topic: &str,
        message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<Value>> {
        let all = self.dlq_peek(topic, 0, u64::MAX).await?;
        let asked = |message: &Value| {
            let id = message.get("id").and_then(Value::as_str);
            id.is_some_and(|id| message_ids.iter().any(|asked| asked == id))
        };
        Ok(all.into_iter().filter(asked).collect::<Vec<_>>().into())
    }

    /// What the store still holds that [`Self::list_topics`] and the calls by
    /// topic leave out. Empty when the transport cannot tell.
    async fn left_behind(&self) -> anyhow::Result<Vec<LeftBehind>> {
        Ok(Vec::new())
    }

    /// What this transport can tell and do.
    async fn abilities(&self) -> Abilities {
        Abilities {
            dead: true,
            ..Abilities::default()
        }
    }

    /// Put a dead letter back on the live queue with the data `fixed` makes of
    /// its own, in one step: it never exists twice. `false` when it is gone.
    /// With a `stamp` it has that one from then on; without, the one it had.
    async fn replace_dlq_message(
        &self,
        _topic: &str,
        _message_id: &str,
        _fixed: &FixData<'_>,
        _stamp: Option<&Stamp>,
    ) -> anyhow::Result<bool> {
        anyhow::bail!("this queue adapter cannot replace a dead-lettered message in one step")
    }

    /// What waits on `topic`, with the messages `look` asks for. `None` when
    /// the transport cannot look without taking them.
    async fn waiting(&self, _topic: &str, _look: Look<'_>) -> anyhow::Result<Option<Waiting>> {
        Ok(None)
    }

    /// Whether what is published to `topic` could only end in the named queue
    /// of that name, where it runs nothing: nobody listens to the topic.
    async fn is_only_a_queue(&self, _topic: &str) -> bool {
        false
    }

    /// Why a delivery failed, told before the [`Self::nack_function_queue`]
    /// that settles it, for a transport that keeps it with the message.
    async fn note_failures(&self, _queue_name: &str, _delivery_id: u64, _failed: Vec<Try>) {}

    /// Where a delivery is now, for a transport that counts what waits: one
    /// that was handed out waits all the same until its function is called.
    async fn note_stage(&self, _queue_name: &str, _delivery_id: u64, _stage: Stage) {}

    /// Count of messages currently in `topic`'s dead-letter queue.
    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64>;

    /// Peek at up to `count` dead-lettered messages on `topic`,
    /// non-destructively. Default implementation delegates to
    /// [`Self::dlq_peek`] starting at offset 0.
    async fn dlq_messages(&self, topic: &str, count: usize) -> anyhow::Result<Vec<Value>> {
        self.dlq_peek(topic, 0, count as u64).await
    }

    /// List all known queue topics.
    async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
        Ok(vec![])
    }

    /// Get stats for a specific topic.
    async fn topic_stats(&self, _topic: &str) -> anyhow::Result<TopicStats> {
        Ok(TopicStats::default())
    }

    /// Peek at dead-lettered messages on `topic` non-destructively, paginated
    /// by `offset`/`limit`.
    async fn dlq_peek(
        &self,
        _topic: &str,
        _offset: u64,
        _limit: u64,
    ) -> anyhow::Result<Vec<Value>> {
        Ok(vec![])
    }

    /// Gracefully tear down this adapter (stop consumers, close
    /// connections). The worker calls this deterministically on shutdown;
    /// the engine builtin instead aborts consumer tasks in place.
    async fn shutdown(&self);

    /// Resolves once this adapter's broker connection is gone for good, so
    /// the worker must rebuild it (`boot::supervise_connection`). Adapters
    /// without a long-lived connection never resolve.
    async fn connection_lost(&self) {
        std::future::pending::<()>().await
    }

    // -- Function queue transport methods --
    //
    // The engine routes `CallAction::Enqueue` through the standalone
    // `engine::queue::enqueue` provider, which publishes through this surface.

    /// Publish a message directly onto a function's dedicated queue.
    #[allow(clippy::too_many_arguments)]
    async fn publish_to_function_queue(
        &self,
        _queue_name: &str,
        _function_id: &str,
        _data: Value,
        _message_id: &str,
        _max_retries: u32,
        _backoff_ms: u64,
        _traceparent: Option<String>,
        _baggage: Option<String>,
        // Target namespace captured at enqueue; adapters persist it in their
        // native message so consumers can resolve the queued function there.
        _namespace: Option<String>,
        // AMQP message priority (`None` = default). Honored by adapters whose
        // queues are declared as priority queues; others ignore it.
        _priority: Option<u8>,
        // Kept beside the data, for the call that the message becomes.
        _stamp: Option<Stamp>,
    ) -> anyhow::Result<()> {
        anyhow::bail!("function queue publishing is not supported by this adapter")
    }

    /// Set up transport topology for a function queue (exchanges, queues,
    /// bindings). Called once per queue during initialization.
    async fn setup_function_queue(
        &self,
        _queue_name: &str,
        _config: &FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        Ok(()) // no-op by default (schemaless stores like builtin)
    }

    /// Start consuming from a function queue. Returns a receiver that yields
    /// `QueueMessage`s.
    async fn consume_function_queue(
        &self,
        _queue_name: &str,
        _prefetch: u32,
    ) -> anyhow::Result<mpsc::Receiver<QueueMessage>> {
        anyhow::bail!("function queue consumption is not supported by this adapter")
    }

    /// Stop all active consumers for one named function queue and return any
    /// unacknowledged deliveries to the transport before returning.
    async fn stop_function_queue_consumer(&self, _queue_name: &str) -> anyhow::Result<()> {
        Ok(())
    }

    /// Forget an in-memory queue definition after a failed apply. Durable
    /// messages and transport topology are intentionally retained.
    async fn forget_function_queue(&self, _queue_name: &str) -> anyhow::Result<()> {
        Ok(())
    }

    /// Acknowledge successful processing of a message.
    async fn ack_function_queue(&self, _queue_name: &str, _delivery_id: u64) -> anyhow::Result<()> {
        Ok(()) // no-op by default
    }

    /// Give a delivery back to the broker unspent (no attempt counted), so another consumer can
    /// take it: a worker that runs jobs in its own namespace does so with a job whose function is
    /// not registered there.
    async fn release_function_queue(
        &self,
        _queue_name: &str,
        _delivery_id: u64,
    ) -> anyhow::Result<()> {
        anyhow::bail!("this queue adapter cannot give a delivery back")
    }

    /// Negative-acknowledge a message. When `attempt < max_retries`, the
    /// adapter should route to retry. When `attempt >= max_retries`, the
    /// adapter should route to the DLQ.
    async fn nack_function_queue(
        &self,
        _queue_name: &str,
        _delivery_id: u64,
        _attempt: u32,
        _max_retries: u32,
    ) -> anyhow::Result<()> {
        Ok(()) // no-op by default
    }
}

/// Hot-swappable [`QueueAdapter`]: holds the currently active adapter behind
/// an `RwLock` and forwards every trait method to it. A configuration change
/// replaces the inner adapter (e.g. builtin -> file-backed builtin) without
/// the subscribers or service functions needing to know a swap happened.
#[derive(Clone)]
pub struct SwappableAdapter {
    inner: Arc<RwLock<Arc<dyn QueueAdapter>>>,
    /// The active adapter's identity (e.g. `"builtin"`, `"redis"`,
    /// `"rabbitmq"`), set by the factory (`crate::boot::build_adapter`'s
    /// caller) at construction/replace time. Exposed via [`Self::current_name`]
    /// for service functions (`list_topics`) that report which transport
    /// backs a topic.
    name: Arc<RwLock<String>>,
}

impl SwappableAdapter {
    pub fn new(adapter: Arc<dyn QueueAdapter>, name: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(RwLock::new(adapter)),
            name: Arc::new(RwLock::new(name.into())),
        }
    }

    pub async fn current(&self) -> Arc<dyn QueueAdapter> {
        self.inner.read().await.clone()
    }

    pub async fn current_name(&self) -> String {
        self.name.read().await.clone()
    }

    pub async fn replace(&self, adapter: Arc<dyn QueueAdapter>, name: impl Into<String>) {
        *self.inner.write().await = adapter;
        *self.name.write().await = name.into();
    }
}

#[async_trait]
impl QueueAdapter for SwappableAdapter {
    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        traceparent: Option<String>,
        baggage: Option<String>,
        stamp: Option<Stamp>,
    ) {
        self.current()
            .await
            .enqueue(topic, data, traceparent, baggage, stamp)
            .await;
    }

    async fn subscribe(
        &self,
        topic: &str,
        id: &str,
        subscriber: Subscriber,
        queue_config: Option<SubscriberQueueConfig>,
    ) {
        self.current()
            .await
            .subscribe(topic, id, subscriber, queue_config)
            .await;
    }

    async fn unsubscribe(&self, topic: &str, id: &str, retain: Duration) {
        self.current().await.unsubscribe(topic, id, retain).await;
    }

    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
        self.current().await.redrive_dlq(topic).await
    }

    async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        self.current()
            .await
            .redrive_dlq_message(topic, message_id)
            .await
    }

    async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        self.current()
            .await
            .discard_dlq_message(topic, message_id)
            .await
    }

    async fn abilities(&self) -> Abilities {
        self.current().await.abilities().await
    }

    async fn replace_dlq_message(
        &self,
        topic: &str,
        message_id: &str,
        fixed: &FixData<'_>,
        stamp: Option<&Stamp>,
    ) -> anyhow::Result<bool> {
        self.current()
            .await
            .replace_dlq_message(topic, message_id, fixed, stamp)
            .await
    }

    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        within: Duration,
    ) -> anyhow::Result<Found<String>> {
        self.current()
            .await
            .redrive_dlq_messages(topic, message_ids, within)
            .await
    }

    async fn discard_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        within: Duration,
    ) -> anyhow::Result<Found<String>> {
        self.current()
            .await
            .discard_dlq_messages(topic, message_ids, within)
            .await
    }

    async fn dlq_find(
        &self,
        topic: &str,
        message_ids: &[String],
        within: Duration,
    ) -> anyhow::Result<Found<Value>> {
        self.current()
            .await
            .dlq_find(topic, message_ids, within)
            .await
    }

    async fn left_behind(&self) -> anyhow::Result<Vec<LeftBehind>> {
        self.current().await.left_behind().await
    }

    async fn waiting(&self, topic: &str, look: Look<'_>) -> anyhow::Result<Option<Waiting>> {
        self.current().await.waiting(topic, look).await
    }

    async fn is_only_a_queue(&self, topic: &str) -> bool {
        self.current().await.is_only_a_queue(topic).await
    }

    async fn note_failures(&self, queue_name: &str, delivery_id: u64, failed: Vec<Try>) {
        self.current()
            .await
            .note_failures(queue_name, delivery_id, failed)
            .await;
    }

    async fn note_stage(&self, queue_name: &str, delivery_id: u64, stage: Stage) {
        self.current()
            .await
            .note_stage(queue_name, delivery_id, stage)
            .await;
    }

    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
        self.current().await.dlq_count(topic).await
    }

    async fn dlq_messages(&self, topic: &str, count: usize) -> anyhow::Result<Vec<Value>> {
        self.current().await.dlq_messages(topic, count).await
    }

    async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
        self.current().await.list_topics().await
    }

    async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
        self.current().await.topic_stats(topic).await
    }

    async fn dlq_peek(&self, topic: &str, offset: u64, limit: u64) -> anyhow::Result<Vec<Value>> {
        self.current().await.dlq_peek(topic, offset, limit).await
    }

    async fn shutdown(&self) {
        self.current().await.shutdown().await;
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
        stamp: Option<Stamp>,
    ) -> anyhow::Result<()> {
        self.current()
            .await
            .publish_to_function_queue(
                queue_name,
                function_id,
                data,
                message_id,
                max_retries,
                backoff_ms,
                traceparent,
                baggage,
                namespace,
                priority,
                stamp,
            )
            .await
    }

    async fn setup_function_queue(
        &self,
        queue_name: &str,
        config: &FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        self.current()
            .await
            .setup_function_queue(queue_name, config)
            .await
    }

    async fn consume_function_queue(
        &self,
        queue_name: &str,
        prefetch: u32,
    ) -> anyhow::Result<mpsc::Receiver<QueueMessage>> {
        self.current()
            .await
            .consume_function_queue(queue_name, prefetch)
            .await
    }

    async fn stop_function_queue_consumer(&self, queue_name: &str) -> anyhow::Result<()> {
        self.current()
            .await
            .stop_function_queue_consumer(queue_name)
            .await
    }

    async fn forget_function_queue(&self, queue_name: &str) -> anyhow::Result<()> {
        self.current().await.forget_function_queue(queue_name).await
    }

    async fn ack_function_queue(&self, queue_name: &str, delivery_id: u64) -> anyhow::Result<()> {
        self.current()
            .await
            .ack_function_queue(queue_name, delivery_id)
            .await
    }

    async fn release_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
    ) -> anyhow::Result<()> {
        self.current()
            .await
            .release_function_queue(queue_name, delivery_id)
            .await
    }

    async fn nack_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
        attempt: u32,
        max_retries: u32,
    ) -> anyhow::Result<()> {
        self.current()
            .await
            .nack_function_queue(queue_name, delivery_id, attempt, max_retries)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Default)]
    struct CountingAdapter {
        enqueue_calls: AtomicU64,
        function_publish_calls: AtomicU64,
    }

    #[async_trait]
    impl QueueAdapter for CountingAdapter {
        async fn enqueue(
            &self,
            _topic: &str,
            _data: Value,
            _traceparent: Option<String>,
            _baggage: Option<String>,
            _stamp: Option<Stamp>,
        ) {
            self.enqueue_calls.fetch_add(1, Ordering::SeqCst);
        }

        async fn subscribe(
            &self,
            _topic: &str,
            _id: &str,
            _subscriber: Subscriber,
            _queue_config: Option<SubscriberQueueConfig>,
        ) {
        }

        async fn unsubscribe(&self, _topic: &str, _id: &str, _retain: Duration) {}

        async fn redrive_dlq(&self, _topic: &str) -> anyhow::Result<u64> {
            Ok(0)
        }

        async fn redrive_dlq_message(
            &self,
            _topic: &str,
            _message_id: &str,
        ) -> anyhow::Result<bool> {
            Ok(false)
        }

        async fn discard_dlq_message(
            &self,
            _topic: &str,
            _message_id: &str,
        ) -> anyhow::Result<bool> {
            Ok(false)
        }

        async fn dlq_count(&self, _topic: &str) -> anyhow::Result<u64> {
            Ok(0)
        }

        async fn shutdown(&self) {}

        async fn publish_to_function_queue(
            &self,
            _queue_name: &str,
            _function_id: &str,
            _data: Value,
            _message_id: &str,
            _max_retries: u32,
            _backoff_ms: u64,
            _traceparent: Option<String>,
            _baggage: Option<String>,
            _namespace: Option<String>,
            _priority: Option<u8>,
            _stamp: Option<Stamp>,
        ) -> anyhow::Result<()> {
            self.function_publish_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[tokio::test]
    async fn current_reflects_replace() {
        let first = Arc::new(CountingAdapter::default());
        let swappable = SwappableAdapter::new(first.clone(), "first");
        swappable
            .enqueue("demo", Value::Null, None, None, None)
            .await;
        assert_eq!(first.enqueue_calls.load(Ordering::SeqCst), 1);

        let second = Arc::new(CountingAdapter::default());
        swappable.replace(second.clone(), "second").await;
        swappable
            .enqueue("demo", Value::Null, None, None, None)
            .await;

        assert_eq!(first.enqueue_calls.load(Ordering::SeqCst), 1);
        assert_eq!(second.enqueue_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn current_name_reflects_replace() {
        let first = Arc::new(CountingAdapter::default());
        let swappable = SwappableAdapter::new(first, "builtin");
        assert_eq!(swappable.current_name().await, "builtin");

        let second = Arc::new(CountingAdapter::default());
        swappable.replace(second, "redis").await;
        assert_eq!(swappable.current_name().await, "redis");
    }

    #[test]
    fn function_queue_config_defaults_and_validates_fifo() {
        let defaults: FunctionQueueConfig = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(defaults, FunctionQueueConfig::default());
        assert_eq!(defaults.timeout_ms, 1_800_000);
        assert!(!defaults.redeliver_on_engine_restart);
        assert!(defaults.validate("turns").is_ok());

        let fifo: FunctionQueueConfig = serde_json::from_value(serde_json::json!({
            "type": "fifo",
            "message_group_field": "session_id",
            "redeliver_on_engine_restart": true
        }))
        .unwrap();
        assert!(fifo.validate("harness-turn").is_ok());
        assert!(fifo.redeliver_on_engine_restart);

        let invalid = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            ..FunctionQueueConfig::default()
        };
        assert!(invalid.validate("harness-turn").is_err());
    }

    #[tokio::test]
    async fn swappable_forwards_function_queue_publish_result() {
        let adapter = Arc::new(CountingAdapter::default());
        let swappable = SwappableAdapter::new(adapter.clone(), "counting");
        swappable
            .publish_to_function_queue(
                "turns",
                "harness::turn",
                Value::Null,
                "receipt-1",
                3,
                1_000,
                None,
                None,
                None,
                None,
                None,
            )
            .await
            .unwrap();
        assert_eq!(adapter.function_publish_calls.load(Ordering::SeqCst), 1);
    }
}

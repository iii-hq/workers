//! RabbitMQ transport adapter: implements
//! [`crate::adapter::QueueAdapter`] on top of the fanout-exchange +
//! per-subscription queue topology (`topology.rs`), the job envelope
//! (`types.rs`), and the retry/DLQ decision table (`retry.rs`).
//!
//! Port of `engine/src/workers/queue/adapters/rabbitmq/adapter.rs`. Seams
//! applied for the standalone worker (mirrors every other adapter in this
//! crate, e.g. `adapters/redis.rs`):
//! - `Arc<Engine>` -> `Arc<dyn crate::subscribers::Invoker>`.
//! - The engine's `make_adapter`/`register_adapter!` factory-registration
//!   macro (which plugs into the engine's own adapter registry) has no
//!   equivalent here; instead this module exposes
//!   [`RabbitMQAdapter::from_config`], matching the
//!   `RedisAdapter::from_config(config, invoker)` convention already
//!   established by `adapters/redis.rs`.
//! - No `Clone` impl on the adapter itself (the engine's exists so the
//!   factory can hand owned clones around before wrapping in `Arc`); this
//!   worker always shares the adapter via `Arc<dyn QueueAdapter>` /
//!   `SwappableAdapter`, so it isn't needed.
//! - Telemetry (OTel spans) dropped, same as every other adapter port in
//!   this crate.
//! - Return-type shape deviations, forced by this worker's simpler
//!   `crate::adapter::TopicInfo` (`{name, depth}` vs the engine's `{name,
//!   broker_type, subscriber_count}`) and `crate::store::TopicStats`
//!   (`{depth, dlq_depth, delivered, failed}` vs the engine's `{depth,
//!   consumer_count, dlq_depth, config}`) and the trait's `dlq_peek`
//!   returning `Vec<Value>` instead of the engine's richer `Vec<DlqMessage>`:
//!   - `list_topics`: `depth` carries the per-topic subscriber count (same
//!     repurposing `adapters/redis.rs::list_topics` already documents for
//!     its own `TopicInfo`, since this worker's struct has no
//!     `subscriber_count` field).
//!   - `topic_stats`: `consumer_count` is dropped (no field to put it in);
//!     `delivered`/`failed` are not tracked by this adapter (RabbitMQ is the
//!     source of truth for queue depth, not per-message delivery counters)
//!     and are always `0`, same as the engine's rabbitmq `topic_stats` never
//!     populating equivalent fields either.
//!   - `dlq_peek`: builds the same fields the engine's `DlqMessage` carries
//!     (`id`, `payload`, `error`, `failed_at`, `retries`, `size_bytes`) as a
//!     JSON object per message, merging the engine's separate
//!     `dlq_messages`/`dlq_peek` methods into this trait's single paginated
//!     `dlq_peek(topic, offset, limit)` (the engine's `dlq_messages` is
//!     effectively `dlq_peek(topic, 0, count)` with a lighter-weight
//!     rawvalue-only return; this worker's trait only exposes the
//!     paginated shape and defaults `dlq_messages` to calling it).

#![cfg(feature = "rabbitmq")]

use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use lapin::{Channel, Connection, ConnectionProperties, message::Delivery, options::*};
use serde_json::Value;
use tokio::{
    sync::{Mutex, RwLock, oneshot, watch},
    task::JoinHandle,
};
use uuid::Uuid;

use crate::adapter::{FunctionQueueConfig, QueueAdapter, QueueMessage, TopicInfo};
use crate::store::TopicStats;
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber};

use super::naming::{FnQueueNames, RabbitNames};
use super::publisher::Publisher;
use super::retry::RetryHandler;
use super::topology::TopologyManager;
use super::types::{Job, QueueMode, RabbitMQConfig, priority_from_data};
use super::worker::Worker;
use crate::runtime::RECONNECT_CONNECT_TIMEOUT;

/// How often [`RabbitMQAdapter::connection_lost`] re-checks the connection
/// status, in case the error hook never fires.
const CONNECTION_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a stopping worker lets in-flight topic jobs finish. An iii cloud
/// group pod has 30 s in all (`terminationGracePeriodSeconds`), and the code
/// containers stop first (10 s `preStop`), so the queue gets well under 20 s.
const SHUTDOWN_DRAIN: std::time::Duration = std::time::Duration::from_secs(8);

/// Base retry delay of a subscription that sets none (the README's default).
const DEFAULT_BACKOFF_MS: u64 = 1_000;

pub struct RabbitMQAdapter {
    connection: Arc<Connection>,
    /// Flips to `true` from the connection's error hook. The connection never
    /// recovers on its own: the worker rebuilds the adapter (see
    /// `boot::supervise_connection`).
    lost: watch::Receiver<bool>,
    /// Carries every channel but the shared `channel`, see [`OpsConnection`].
    /// Opened on first use, so boot and reconnect need one connection only.
    ops: Mutex<Option<OpsConnection>>,
    publisher: Arc<Publisher>,
    retry_handler: Arc<RetryHandler>,
    topology: Arc<TopologyManager>,
    channel: Arc<Channel>,
    subscriptions: Arc<RwLock<HashMap<(String, String), SubscriptionInfo>>>,
    invoker: Arc<dyn Invoker>,
    config: RabbitMQConfig,
    delivery_map: Arc<RwLock<HashMap<u64, Arc<FunctionQueueDelivery>>>>,
    delivery_counter: Arc<AtomicU64>,
    function_consumer_counter: AtomicU64,
    function_consumer_tasks: RwLock<Vec<FunctionConsumerHandle>>,
    function_queue_configs: RwLock<HashMap<String, FunctionQueueConfig>>,
    /// How long `shutdown` lets in-flight topic jobs finish.
    shutdown_drain: std::time::Duration,
}

/// A second connection for the per-call channels: inspection, DLQ browsing
/// and function-queue topology. Those calls can make RabbitMQ close their
/// channel (NOT_FOUND on a passive declare of a queue that was never made, a
/// conflicting declare), and lapin reports that as an error of the whole
/// connection. On the consumer connection it would rebuild the adapter, and a
/// rebuild requeues every unacked delivery, so jobs still running would run
/// again (#1919). lapin also keeps a closed channel's id unusable for the
/// connection's life, so after such an error the connection is replaced (see
/// [`OpsConnection::usable`]); the old one closes when its last channel is
/// dropped.
struct OpsConnection {
    connection: Connection,
    errored: Arc<AtomicBool>,
    /// Channels opened on `connection`.
    opened: u32,
}

impl OpsConnection {
    async fn connect(amqp_url: &str) -> anyhow::Result<Self> {
        let connection = Connection::connect(amqp_url, ConnectionProperties::default())
            .await
            // Never the URL: it carries the password.
            .map_err(|e| anyhow::anyhow!("Failed to connect to RabbitMQ: {}", e))?;
        let errored = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&errored);
        let mut events = Box::pin(connection.events_listener());
        tokio::spawn(async move {
            use futures::StreamExt;
            while let Some(event) = events.next().await {
                if let lapin::Event::Error(_) = event {
                    flag.store(true, Ordering::Release);
                    return;
                }
            }
        });
        Ok(Self {
            connection,
            errored,
            opened: 0,
        })
    }

    fn usable(&self) -> bool {
        self.connection.status().connected()
            && !replace_due(
                self.errored.load(Ordering::Acquire),
                self.opened,
                self.connection.configuration().channel_max(),
            )
    }
}

/// lapin hands channel ids out in a cycle of `channel_max`, and a poisoned id
/// fails, then stays taken, when the cycle comes back to it. After an error
/// the connection is replaced before that: half a cycle leaves room for ids
/// skipped while still in use. Without an error, ids recycle fine.
fn replace_due(errored: bool, opened: u32, channel_max: u16) -> bool {
    errored && opened >= u32::from(channel_max).max(2) / 2
}

struct FunctionQueueDelivery {
    delivery_id: u64,
    consumer_id: u64,
    queue_name: String,
    delivery: Delivery,
    operation: Mutex<()>,
    settled: AtomicBool,
}

struct FunctionConsumerHandle {
    queue_name: String,
    consumer_id: u64,
    consumer_tag: String,
    cancelled: Arc<AtomicBool>,
    task: JoinHandle<()>,
}

struct SubscriptionInfo {
    consumer_tag: String,
    cancel: oneshot::Sender<()>,
    task_handle: JoinHandle<()>,
}

impl RabbitMQAdapter {
    /// Resolve the DLQ queue name for a given topic. Handles both function
    /// queues (`__fn_queue::` prefix) and topic-based queues.
    fn resolve_dlq_name(topic: &str, is_function_queue: bool) -> (String, bool) {
        if let Some(queue_name) = topic.strip_prefix("__fn_queue::") {
            (FnQueueNames::new(queue_name).dlq(), true)
        } else if is_function_queue {
            (FnQueueNames::new(topic).dlq(), true)
        } else {
            (RabbitNames::new(topic).dlq(), false)
        }
    }

    async fn resolve_dlq_name_for_topic(&self, topic: &str) -> (String, bool) {
        let is_function_queue = self.function_queue_configs.read().await.contains_key(topic);
        Self::resolve_dlq_name(topic, is_function_queue)
    }

    /// Every DLQ a name covers, as `(dlq, is_function_queue)`. A topic's
    /// failed jobs are dead-lettered per subscription (`RetryHandler`), so a
    /// topic with subscribers covers each subscription's DLQ; the bare
    /// `iii.<topic>.dlq` is only the answer for a topic with none here.
    async fn dlq_targets(&self, topic: &str) -> Vec<(String, bool, Option<String>)> {
        let (bare, is_fn_queue) = self.resolve_dlq_name_for_topic(topic).await;
        if is_fn_queue {
            return vec![(bare, true, None)];
        }
        let names = RabbitNames::new(topic);
        let mut ids: Vec<String> = self
            .subscriptions
            .read()
            .await
            .keys()
            .filter(|(t, _)| t == topic)
            .map(|(_, id)| id.clone())
            .collect();
        ids.sort();
        if ids.is_empty() {
            return vec![(bare, false, None)];
        }
        ids.iter()
            .map(|id| (names.subscriber_dlq(id), false, Some(id.clone())))
            .collect()
    }

    fn is_connected(&self) -> bool {
        self.connection.status().connected()
            && self.channel.status().connected()
            && !*self.lost.borrow()
    }

    /// Fails fast and says why while the connection is down, instead of a
    /// channel error per call.
    fn ensure_connected(&self) -> anyhow::Result<()> {
        if self.is_connected() {
            Ok(())
        } else {
            anyhow::bail!("RabbitMQ connection is down; the queue worker is reconnecting")
        }
    }

    async fn operation_channel(&self, operation: &str) -> anyhow::Result<Channel> {
        self.ensure_connected()?;
        // One deadline for the wait on the lock, the connect and the channel
        // open, so a call queued behind a stalled connect fails in time too:
        // the broker client has no deadline of its own, and `queue::define`
        // waits on this under the runtime's apply lock.
        tokio::time::timeout(RECONNECT_CONNECT_TIMEOUT, async {
            let mut guard = self.ops.lock().await;
            let ops = match &mut *guard {
                Some(ops) if ops.usable() => ops,
                slot => slot.insert(OpsConnection::connect(&self.config.amqp_url).await?),
            };
            ops.opened = ops.opened.saturating_add(1);
            ops.connection
                .create_channel()
                .await
                .map_err(|e| anyhow::anyhow!("Failed to create channel for {}: {}", operation, e))
        })
        .await
        .map_err(|_| anyhow::anyhow!("opening a RabbitMQ channel for {} timed out", operation))?
    }

    /// The first `upto` messages of one DLQ, left in place.
    async fn peek_dlq(
        &self,
        dlq_name: &str,
        is_fn_queue: bool,
        upto: u64,
    ) -> anyhow::Result<Vec<Value>> {
        let channel = self.operation_channel("DLQ browse").await?;
        let queue_depth = match channel
            .queue_declare(
                dlq_name,
                lapin::options::QueueDeclareOptions {
                    passive: true,
                    ..Default::default()
                },
                lapin::types::FieldTable::default(),
            )
            .await
        {
            Ok(info) => info.message_count() as u64,
            Err(_) => return Ok(vec![]),
        };

        let fetch_count = upto.min(queue_depth) as usize;
        let mut results = Vec::new();
        let mut deliveries_to_nack = Vec::new();

        for _ in 0..fetch_count {
            let get_result = channel
                .basic_get(dlq_name, BasicGetOptions { no_ack: false })
                .await
                .map_err(|e| anyhow::anyhow!("Failed to get message from DLQ: {}", e))?;

            let Some(delivery) = get_result else { break };

            {
                let raw_data = &delivery.delivery.data;
                let payload: Value = serde_json::from_slice(raw_data).unwrap_or(Value::Null);

                let dlq_value = if is_fn_queue {
                    // Function queue DLQ: stable ID from AMQP properties or body hash
                    let id = delivery_stable_id(&delivery.delivery);

                    let function_id = delivery
                        .delivery
                        .properties
                        .headers()
                        .as_ref()
                        .and_then(|h| h.inner().get("function_id"))
                        .and_then(|v| match v {
                            lapin::types::AMQPValue::LongString(s) => Some(s.to_string()),
                            _ => None,
                        })
                        .unwrap_or_default();

                    let retries = delivery
                        .delivery
                        .properties
                        .headers()
                        .as_ref()
                        .and_then(|h| h.inner().get("x-attempt"))
                        .and_then(|v| match v {
                            lapin::types::AMQPValue::LongUInt(n) => Some(*n),
                            _ => None,
                        })
                        .unwrap_or(0);

                    serde_json::json!({
                        "id": id,
                        "payload": payload,
                        "error": format!("Function {} exhausted retries", function_id),
                        "failed_at": 0,
                        "retries": retries,
                        "size_bytes": raw_data.len() as u64,
                    })
                } else {
                    // Topic-based DLQ: wrapped payload with job/error/exhausted_at
                    let id = payload
                        .get("job")
                        .and_then(|j| j.get("id"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("unknown")
                        .to_string();

                    let job_payload = payload
                        .get("job")
                        .and_then(|j| j.get("data"))
                        .cloned()
                        .unwrap_or(Value::Null);

                    let error = payload
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();

                    let failed_at = payload
                        .get("exhausted_at")
                        .and_then(|v| v.as_u64())
                        .map(|ms| ms / 1000)
                        .unwrap_or(0);

                    let retries = payload
                        .get("job")
                        .and_then(|j| j.get("attempts_made"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);

                    serde_json::json!({
                        "id": id,
                        "payload": job_payload,
                        "error": error,
                        "failed_at": failed_at,
                        "retries": retries,
                        "size_bytes": raw_data.len() as u64,
                    })
                };

                results.push(dlq_value);
            }

            deliveries_to_nack.push(delivery);
        }

        // Nack all back to DLQ (peek, not consume)
        for delivery in deliveries_to_nack {
            let _ = delivery
                .delivery
                .nack(BasicNackOptions {
                    requeue: true,
                    multiple: false,
                })
                .await;
        }

        Ok(results)
    }

    async fn passive_queue_count(&self, queue_name: &str) -> u64 {
        let Ok(channel) = self.operation_channel("queue inspection").await else {
            return 0;
        };
        match channel
            .queue_declare(
                queue_name,
                lapin::options::QueueDeclareOptions {
                    passive: true,
                    ..Default::default()
                },
                lapin::types::FieldTable::default(),
            )
            .await
        {
            Ok(info) => info.message_count() as u64,
            Err(_) => 0,
        }
    }

    /// Scan a DLQ for a specific message by ID, applying `on_found` when the
    /// target is located. Non-target messages are nacked back to the queue.
    ///
    /// CONCURRENCY NOTE: this uses `basic_get` + `nack(requeue)`, which is
    /// not atomic. Under concurrent DLQ operations, messages may be
    /// reordered. The iteration is bounded by the queue depth snapshot to
    /// prevent infinite loops from requeued messages, but concurrent
    /// producers may cause messages to be missed.
    async fn find_dlq_message<F, Fut>(
        &self,
        topic: &str,
        message_id: &str,
        on_found: F,
    ) -> anyhow::Result<bool>
    where
        F: FnOnce(&Delivery, bool, &str, Option<&str>) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<()>>,
    {
        let channel = self.operation_channel("DLQ message lookup").await?;
        for (dlq_name, is_fn_queue, sub_id) in self.dlq_targets(topic).await {
            let queue_info = channel
                .queue_declare(
                    &dlq_name,
                    lapin::options::QueueDeclareOptions {
                        passive: true,
                        ..Default::default()
                    },
                    lapin::types::FieldTable::default(),
                )
                .await
                .map_err(|e| anyhow::anyhow!("Failed to get DLQ info: {}", e))?;

            let count = queue_info.message_count();

            for _ in 0..count {
                let get_result = channel
                    .basic_get(&dlq_name, BasicGetOptions { no_ack: false })
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to get message from DLQ: {}", e))?;

                let Some(delivery) = get_result else { break };

                // Determine if this is the target message.
                // Function queue DLQ: stable ID from AMQP message_id or body hash
                // Topic DLQ: ID is in the JSON payload at job.id
                let is_target = if is_fn_queue {
                    delivery_stable_id(&delivery.delivery) == message_id
                } else {
                    let dlq_payload: Value =
                        serde_json::from_slice(&delivery.delivery.data).unwrap_or(Value::Null);
                    dlq_payload
                        .get("job")
                        .and_then(|j| j.get("id"))
                        .and_then(|id| id.as_str())
                        == Some(message_id)
                };

                if is_target {
                    let queue_name = topic.strip_prefix("__fn_queue::").unwrap_or(topic);
                    on_found(
                        &delivery.delivery,
                        is_fn_queue,
                        queue_name,
                        sub_id.as_deref(),
                    )
                    .await?;

                    delivery
                        .delivery
                        .ack(BasicAckOptions { multiple: false })
                        .await
                        .map_err(|e| anyhow::anyhow!("Failed to ack target message: {}", e))?;

                    return Ok(true);
                }

                // Not the target -- put it back
                delivery
                    .delivery
                    .nack(BasicNackOptions {
                        requeue: true,
                        multiple: false,
                    })
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to nack non-target message: {}", e))?;
            }
        }

        Ok(false)
    }

    pub async fn new(config: RabbitMQConfig, invoker: Arc<dyn Invoker>) -> anyhow::Result<Self> {
        // Both `ring` and `aws-lc-rs` are compiled in, so rustls panics on the
        // first amqps:// connect unless a default is installed. Err means one
        // is already installed, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let connection = Arc::new(
            Connection::connect(&config.amqp_url, ConnectionProperties::default())
                .await
                // Never the URL: it carries the password.
                .map_err(|e| anyhow::anyhow!("Failed to connect to RabbitMQ: {}", e))?,
        );
        let (lost_tx, lost) = watch::channel(false);
        let mut events = Box::pin(connection.events_listener());
        tokio::spawn(async move {
            use futures::StreamExt;
            while let Some(event) = events.next().await {
                if let lapin::Event::Error(err) = event {
                    tracing::error!(error = %err, "RabbitMQ connection lost; the queue worker will reconnect");
                    let _ = lost_tx.send(true);
                    return;
                }
            }
        });

        let channel = connection
            .create_channel()
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create RabbitMQ channel: {}", e))?;

        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await
            .map_err(|e| anyhow::anyhow!("Failed to enable RabbitMQ publisher confirms: {}", e))?;

        let effective_prefetch = match config.queue_mode {
            QueueMode::Fifo => 1,
            QueueMode::Standard => config.prefetch_count,
        };

        channel
            .basic_qos(effective_prefetch, BasicQosOptions::default())
            .await
            .map_err(|e| anyhow::anyhow!("Failed to set QoS: {}", e))?;

        let channel = Arc::new(channel);
        let publisher = Arc::new(Publisher::new(Arc::clone(&channel)));
        let topology = Arc::new(TopologyManager::new(Arc::clone(&channel)));
        let retry_handler = Arc::new(RetryHandler::new(Arc::clone(&publisher)));

        Ok(Self {
            connection,
            lost,
            ops: Mutex::new(None),
            publisher,
            retry_handler,
            topology,
            channel,
            subscriptions: Arc::new(RwLock::new(HashMap::new())),
            invoker,
            config,
            delivery_map: Arc::new(RwLock::new(HashMap::new())),
            delivery_counter: Arc::new(AtomicU64::new(0)),
            function_consumer_counter: AtomicU64::new(1),
            function_consumer_tasks: RwLock::new(Vec::new()),
            function_queue_configs: RwLock::new(HashMap::new()),
            shutdown_drain: SHUTDOWN_DRAIN,
        })
    }

    /// Overrides how long `shutdown` waits for in-flight topic jobs.
    pub fn with_shutdown_drain(mut self, drain: std::time::Duration) -> Self {
        self.shutdown_drain = drain;
        self
    }

    /// Factory entry point: parses `config` (`{amqp_url, max_attempts,
    /// prefetch_count, queue_mode, priority_field}`, see
    /// [`RabbitMQConfig::from_value`]) and connects. Mirrors
    /// `RedisAdapter::from_config`'s convention for this crate's other
    /// adapters.
    pub async fn from_config(
        config: Option<&Value>,
        invoker: Arc<dyn Invoker>,
    ) -> anyhow::Result<Self> {
        let config = RabbitMQConfig::from_value(config);
        Self::new(config, invoker).await
    }
}

/// Extracts a stable message ID from a DLQ delivery. Tries the AMQP
/// `message_id` property first, then falls back to a hash of the raw body
/// so that `dlq_peek` and `redrive_dlq_message` always agree on the ID.
fn delivery_stable_id(delivery: &Delivery) -> String {
    if let Some(mid) = delivery.properties.message_id() {
        let s = mid.as_str();
        if !s.is_empty() {
            return s.to_string();
        }
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    delivery.data.hash(&mut hasher);
    format!("dlq-{:016x}", hasher.finish())
}

#[async_trait]
impl QueueAdapter for RabbitMQAdapter {
    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        traceparent: Option<String>,
        baggage: Option<String>,
    ) {
        // Topic fanout publishes one message to every bound subscriber queue, so
        // the priority is resolved once here from the adapter-level
        // `priority_field`. Each subscriber queue honors it only if declared with
        // `max_priority`, and clamps it to its own `x-max-priority`.
        if let Err(e) = self.ensure_connected() {
            tracing::error!(error = %e, topic = %topic, "Message not published to RabbitMQ");
            return;
        }
        let priority = priority_from_data(&data, self.config.priority_field.as_deref());
        let job = Job::new(topic, data, self.config.max_attempts, traceparent, baggage)
            .with_priority(priority);

        if let Err(e) = self.topology.setup_topic(topic).await {
            tracing::error!(
                error = ?e,
                topic = %topic,
                "Failed to setup RabbitMQ topology"
            );
            return;
        }

        if let Err(e) = self.publisher.publish(topic, &job).await {
            tracing::error!(
                error = ?e,
                topic = %topic,
                "Failed to publish to RabbitMQ"
            );
        } else {
            tracing::debug!(
                topic = %topic,
                job_id = %job.id,
                "Published to RabbitMQ queue"
            );
        }
    }

    async fn subscribe(
        &self,
        topic: &str,
        id: &str,
        subscriber: Subscriber,
        queue_config: Option<SubscriberQueueConfig>,
    ) {
        let topic = topic.to_string();
        let id = id.to_string();
        let subscriber_id = subscriber.id().to_string();
        let subscriptions = Arc::clone(&self.subscriptions);

        // Hold the write lock from the duplicate check through the insert:
        // two racing same-key subscribes would otherwise both pass the check
        // and the loser's consumer task would be silently overwritten and
        // leak (delivering every message a second time, unstoppable by
        // unsubscribe). Subscribes are rare control-plane work, so lock
        // duration is not a concern.
        let mut subs = subscriptions.write().await;
        if subs.contains_key(&(topic.clone(), id.clone())) {
            tracing::warn!(topic = %topic, id = %id, "Already subscribed to topic");
            return;
        }

        // Declared on an operation channel: a queue made earlier with other
        // arguments (another max_priority) fails this subscribe only, instead
        // of closing the shared channel and rebuilding the adapter, which
        // would run every running job again and repeat on resubscribe. With
        // no operations connection (refused, timed out) the shared channel
        // declares as before, so the subscription is not dropped for good:
        // nothing would retry it while the consumer connection is healthy.
        let topology = match self.operation_channel("subscriber topology").await {
            Ok(channel) => Arc::new(TopologyManager::new(Arc::new(channel))),
            Err(e) => {
                tracing::warn!(error = %e, topic = %topic, "Declaring the subscription on the shared RabbitMQ channel");
                Arc::clone(&self.topology)
            }
        };
        if let Err(e) = topology.setup_topic(&topic).await {
            tracing::error!(
                error = ?e,
                topic = %topic,
                "Failed to setup RabbitMQ fanout exchange"
            );
            return;
        }

        let subscriber_max_priority = queue_config.as_ref().and_then(|c| c.max_priority);
        if let Err(e) = topology
            .setup_subscriber_queue(&topic, &id, subscriber_max_priority)
            .await
        {
            tracing::error!(
                error = ?e,
                topic = %topic,
                subscription_id = %id,
                "Failed to setup RabbitMQ per-subscription queue"
            );
            return;
        }

        let names = RabbitNames::new(&topic);
        let subscriber_queue = names.subscriber_queue(&id);
        let consumer_tag = format!("consumer-{}", Uuid::new_v4());

        let effective_queue_mode = queue_config
            .as_ref()
            .and_then(|c| c.queue_mode.as_ref())
            .map(|mode| QueueMode::from_str(mode).unwrap_or_default())
            .unwrap_or_else(|| self.config.queue_mode.clone());

        let effective_prefetch_count = queue_config
            .as_ref()
            .and_then(|c| c.concurrency)
            .map(|c| c as u16)
            .unwrap_or(self.config.prefetch_count);

        let worker = Arc::new(Worker::new(
            Arc::clone(&self.channel),
            Arc::clone(&self.retry_handler),
            Arc::clone(&self.invoker),
            effective_queue_mode,
            effective_prefetch_count,
            queue_config
                .as_ref()
                .and_then(|c| c.backoff_delay_ms)
                .unwrap_or(DEFAULT_BACKOFF_MS),
        ));

        let topic_clone = topic.clone();
        let id_clone = id.clone();
        let consumer_tag_clone = consumer_tag.clone();
        let queue_name_clone = subscriber_queue.clone();
        let (cancel, cancelled) = oneshot::channel();

        let task_handle = tokio::spawn(async move {
            worker
                .run(
                    topic_clone,
                    id_clone,
                    subscriber,
                    consumer_tag_clone,
                    queue_name_clone,
                    cancelled,
                )
                .await;
        });

        subs.insert(
            (topic.clone(), id),
            SubscriptionInfo {
                consumer_tag,
                cancel,
                task_handle,
            },
        );

        tracing::debug!(
            topic = %topic,
            subscriber = %subscriber_id,
            queue = %subscriber_queue,
            "Subscribed to RabbitMQ per-subscription queue"
        );
    }

    /// `_retain` does not apply: the subscriber's queue stays bound to the
    /// topic's exchange, so it keeps receiving the topic whatever `_retain`.
    async fn unsubscribe(&self, topic: &str, id: &str, _retain: std::time::Duration) {
        let subscriptions = Arc::clone(&self.subscriptions);
        let key = (topic.to_string(), id.to_string());

        let sub_info = subscriptions.write().await.remove(&key);
        if let Some(sub_info) = sub_info {
            tracing::debug!(
                topic = %topic,
                id = %id,
                "Unsubscribing from RabbitMQ queue"
            );

            let _ = sub_info.cancel.send(());
            if let Err(e) = self
                .channel
                .basic_cancel(&sub_info.consumer_tag, BasicCancelOptions::default())
                .await
            {
                tracing::error!(
                    error = ?e,
                    topic = %topic,
                    consumer_tag = %sub_info.consumer_tag,
                    "Failed to cancel consumer"
                );
            }

            // Leave the queue and DLQ declared and bound: they hold the
            // subscription's durable backlog and dead letters, and
            // unsubscribe fires on every routine subscriber disconnect —
            // deleting them here would destroy exactly the data a later
            // same-id resubscribe exists to drain. The worker task is
            // DETACHED, not awaited: it finishes its in-flight deliveries
            // (acking or republishing) and exits on its own, while the
            // caller — which may hold the subscribers' registrations
            // lock — returns after the broker-side consumer cancel instead
            // of blocking for up to one whole invocation.
            drop(sub_info.task_handle);
        } else {
            tracing::warn!(
                topic = %topic,
                id = %id,
                "No active subscription found for topic"
            );
        }
    }

    async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
        let channel = self.operation_channel("DLQ redrive").await?;
        let mut count: u64 = 0;

        for (dlq_name, is_fn_queue, sub_id) in self.dlq_targets(topic).await {
            // Bounded by the depth now: a job that fails again lands back in
            // this DLQ and must not keep the redrive running.
            let mut remaining = channel
                .queue_declare(
                    &dlq_name,
                    lapin::options::QueueDeclareOptions {
                        passive: true,
                        ..Default::default()
                    },
                    lapin::types::FieldTable::default(),
                )
                .await
                .map_err(|e| anyhow::anyhow!("Failed to get DLQ info: {}", e))?
                .message_count();
            while remaining > 0 {
                remaining -= 1;
                let get_result = channel
                    .basic_get(&dlq_name, BasicGetOptions { no_ack: false })
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to get message from DLQ: {}", e))?;

                match get_result {
                    Some(delivery) => {
                        let republish_result: anyhow::Result<()> = if is_fn_queue {
                            // Function queue DLQ: raw data payload, republish directly
                            let queue_name = topic.strip_prefix("__fn_queue::").unwrap_or(topic);
                            let names = FnQueueNames::new(queue_name);

                            let mut headers = delivery
                                .delivery
                                .properties
                                .headers()
                                .clone()
                                .unwrap_or_default();
                            headers
                                .insert("x-attempt".into(), lapin::types::AMQPValue::LongUInt(0));

                            let properties = lapin::BasicProperties::default()
                                .with_content_type("application/json".into())
                                .with_delivery_mode(2)
                                .with_headers(headers);

                            let properties =
                                if let Some(mid) = delivery.delivery.properties.message_id() {
                                    properties.with_message_id(mid.clone())
                                } else {
                                    properties
                                };

                            channel
                                .basic_publish(
                                    &names.exchange(),
                                    queue_name,
                                    BasicPublishOptions::default(),
                                    &delivery.delivery.data,
                                    properties,
                                )
                                .await
                                .map_err(|e| anyhow::anyhow!("Failed to republish: {}", e))?
                                .await
                                .map_err(|e| anyhow::anyhow!("Failed to confirm: {}", e))?;
                            Ok(())
                        } else {
                            // Topic DLQ: wrapped payload with job/error/exhausted_at
                            let dlq_payload: Value =
                                serde_json::from_slice(&delivery.delivery.data).map_err(|e| {
                                    anyhow::anyhow!("Failed to parse DLQ message: {}", e)
                                })?;

                            let job: Job = serde_json::from_value(
                                dlq_payload
                                    .get("job")
                                    .ok_or_else(|| {
                                        anyhow::anyhow!("DLQ message missing 'job' field")
                                    })?
                                    .clone(),
                            )
                            .map_err(|e| anyhow::anyhow!("Failed to parse job: {}", e))?;

                            let mut redriven = job;
                            redriven.attempts_made = 0;

                            self.publisher
                                .redrive(topic, &redriven, sub_id.as_deref())
                                .await
                                .map_err(|e| anyhow::anyhow!("Failed to republish: {}", e))?;
                            Ok(())
                        };

                        if let Err(e) = republish_result {
                            tracing::error!(error = ?e, "Failed to republish DLQ message");
                            delivery
                                .delivery
                                .nack(BasicNackOptions {
                                    requeue: true,
                                    multiple: false,
                                })
                                .await
                                .map_err(|e| anyhow::anyhow!("Failed to nack message: {}", e))?;
                            break;
                        }

                        delivery
                            .delivery
                            .ack(BasicAckOptions { multiple: false })
                            .await
                            .map_err(|e| anyhow::anyhow!("Failed to ack message: {}", e))?;

                        count += 1;
                    }
                    None => break,
                }
            }
        }

        Ok(count)
    }

    async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        let publisher = self.publisher.clone();
        let channel = Arc::clone(&self.channel);
        let topic_owned = topic.to_string();

        self.find_dlq_message(
            topic,
            message_id,
            |delivery, is_fn_queue, queue_name, sub_id| {
                let sub_id = sub_id.map(str::to_string);
                let delivery_data = delivery.data.clone();
                let delivery_props = delivery.properties.clone();
                let queue_name = queue_name.to_string();

                async move {
                    if is_fn_queue {
                        // Function queue: republish raw data to the function queue exchange
                        let names = FnQueueNames::new(&queue_name);

                        // Preserve original headers, reset attempt counter
                        let mut headers = delivery_props.headers().clone().unwrap_or_default();
                        headers.insert("x-attempt".into(), lapin::types::AMQPValue::LongUInt(0));

                        let properties = lapin::BasicProperties::default()
                            .with_content_type("application/json".into())
                            .with_delivery_mode(2)
                            .with_headers(headers);

                        // Copy message_id if present
                        let properties = if let Some(mid) = delivery_props.message_id() {
                            properties.with_message_id(mid.clone())
                        } else {
                            properties
                        };

                        channel
                            .basic_publish(
                                &names.exchange(),
                                &queue_name,
                                BasicPublishOptions::default(),
                                &delivery_data,
                                properties,
                            )
                            .await
                            .map_err(|e| {
                                anyhow::anyhow!("Failed to republish to function queue: {}", e)
                            })?
                            .await
                            .map_err(|e| anyhow::anyhow!("Failed to confirm republish: {}", e))?;
                    } else {
                        // Topic queue: parse job, reset attempts, republish via Publisher
                        let dlq_payload: Value = serde_json::from_slice(&delivery_data)
                            .map_err(|e| anyhow::anyhow!("Failed to parse DLQ message: {}", e))?;

                        let job_value = dlq_payload
                            .get("job")
                            .ok_or_else(|| anyhow::anyhow!("DLQ message missing 'job' field"))?;

                        let mut job: Job = serde_json::from_value(job_value.clone())
                            .map_err(|e| anyhow::anyhow!("Failed to parse job: {}", e))?;

                        job.attempts_made = 0;

                        publisher
                            .redrive(&topic_owned, &job, sub_id.as_deref())
                            .await
                            .map_err(|e| anyhow::anyhow!("Failed to republish message: {}", e))?;
                    }

                    Ok(())
                }
            },
        )
        .await
    }

    async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        // Discard = just ack (handled by find_dlq_message after on_found returns)
        self.find_dlq_message(
            topic,
            message_id,
            |_delivery, _is_fn_queue, _queue_name, _sub_id| async { Ok(()) },
        )
        .await
    }

    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
        // Function queues use FnQueueNames (e.g., __fn_queue::orders -> ::dlq.queue),
        // while topic-based queues use RabbitNames (e.g., user.created -> .dlq).
        let mut total = 0;
        for (dlq_name, _is_fn_queue, _) in self.dlq_targets(topic).await {
            let channel = self.operation_channel("DLQ count").await?;
            let queue = channel
                .queue_declare(
                    &dlq_name,
                    lapin::options::QueueDeclareOptions {
                        passive: true,
                        ..Default::default()
                    },
                    lapin::types::FieldTable::default(),
                )
                .await
                .map_err(|e| anyhow::anyhow!("Failed to get DLQ info: {}", e))?;
            total += queue.message_count() as u64;
        }
        Ok(total)
    }

    /// Merges the engine's separate `dlq_messages`/`dlq_peek` methods (see
    /// the module doc) into this trait's single paginated shape, building
    /// the same fields the engine's `DlqMessage` struct carries as a JSON
    /// object per entry instead of a dedicated type.
    async fn dlq_peek(&self, topic: &str, offset: u64, limit: u64) -> anyhow::Result<Vec<Value>> {
        let mut all = Vec::new();
        for (dlq_name, is_fn_queue, _) in self.dlq_targets(topic).await {
            all.extend(
                self.peek_dlq(&dlq_name, is_fn_queue, offset.saturating_add(limit))
                    .await?,
            );
        }
        Ok(all
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    async fn publish_to_function_queue(
        &self,
        queue_name: &str,
        function_id: &str,
        data: Value,
        message_id: &str,
        _max_retries: u32,
        _backoff_ms: u64,
        traceparent: Option<String>,
        baggage: Option<String>,
        namespace: Option<String>,
        priority: Option<u8>,
    ) -> anyhow::Result<()> {
        self.ensure_connected()?;
        let names = FnQueueNames::new(queue_name);

        let payload = serde_json::to_vec(&data).map_err(|err| {
            anyhow::anyhow!("failed to serialize function queue message for '{queue_name}': {err}")
        })?;

        let mut headers = lapin::types::FieldTable::default();
        headers.insert(
            "function_id".into(),
            lapin::types::AMQPValue::LongString(function_id.into()),
        );
        if let Some(tp) = &traceparent {
            headers.insert(
                "traceparent".into(),
                lapin::types::AMQPValue::LongString(tp.as_str().into()),
            );
        }
        if let Some(bg) = &baggage {
            headers.insert(
                "baggage".into(),
                lapin::types::AMQPValue::LongString(bg.as_str().into()),
            );
        }
        if let Some(namespace) = &namespace {
            headers.insert(
                "namespace".into(),
                lapin::types::AMQPValue::LongString(namespace.as_str().into()),
            );
        }

        let mut properties = lapin::BasicProperties::default()
            .with_content_type("application/json".into())
            .with_delivery_mode(2)
            .with_message_id(message_id.into())
            .with_headers(headers);
        if let Some(p) = priority {
            properties = properties.with_priority(p);
        }

        let confirmation = self
            .channel
            .basic_publish(
                &names.exchange(),
                queue_name,
                BasicPublishOptions::default(),
                &payload,
                properties,
            )
            .await
            .map_err(|err| {
                anyhow::anyhow!("failed to publish to function queue '{queue_name}': {err}")
            })?
            .await
            .map_err(|err| {
                anyhow::anyhow!("failed to confirm publish to function queue '{queue_name}': {err}")
            })?;

        if !confirmation.is_ack() {
            anyhow::bail!("RabbitMQ did not acknowledge publish to function queue '{queue_name}'");
        }

        Ok(())
    }

    async fn setup_function_queue(
        &self,
        queue_name: &str,
        config: &FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        // Queue arguments such as x-max-priority are immutable in RabbitMQ.
        // Provision named queues on a disposable channel so a conflicting
        // declaration closes only that channel, not the shared channel used
        // by every live publisher and consumer in this adapter.
        let channel = self.operation_channel("function queue topology").await?;
        TopologyManager::new(Arc::new(channel))
            .setup_function_queue(queue_name, config.backoff_ms, config.max_priority)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to setup function queue topology: {}", e))?;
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
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<QueueMessage>> {
        use futures::StreamExt;

        let names = FnQueueNames::new(queue_name);

        self.channel
            .basic_qos(prefetch as u16, BasicQosOptions::default())
            .await
            .map_err(|e| anyhow::anyhow!("Failed to set QoS: {}", e))?;

        let consumer_tag = format!("fn-queue-{}-{}", queue_name, Uuid::new_v4());
        let mut consumer = self
            .channel
            .basic_consume(
                &names.queue(),
                &consumer_tag,
                BasicConsumeOptions::default(),
                lapin::types::FieldTable::default(),
            )
            .await
            .map_err(|e| anyhow::anyhow!("Failed to create consumer: {}", e))?;

        let (tx, rx) = tokio::sync::mpsc::channel(prefetch.max(1) as usize);
        let delivery_map = Arc::clone(&self.delivery_map);
        let delivery_counter = Arc::clone(&self.delivery_counter);
        let consumer_id = self
            .function_consumer_counter
            .fetch_add(1, Ordering::Relaxed);
        let queue_name = queue_name.to_string();
        let task_queue_name = queue_name.clone();
        let task_consumer_tag = consumer_tag.clone();
        let channel = Arc::clone(&self.channel);
        let cancelled = Arc::new(AtomicBool::new(false));
        let task_cancelled = cancelled.clone();

        let task = tokio::spawn(async move {
            loop {
                let delivery_result = tokio::select! {
                    _ = tx.closed() => break,
                    delivery = consumer.next() => delivery,
                };
                let Some(delivery_result) = delivery_result else {
                    break;
                };
                match delivery_result {
                    Ok(delivery) => {
                        let delivery_id = delivery_counter.fetch_add(1, Ordering::SeqCst);

                        let data: Value = match serde_json::from_slice(&delivery.data) {
                            Ok(v) => v,
                            Err(e) => {
                                tracing::error!(error = %e, "Failed to parse function queue message");
                                let _ = delivery
                                    .nack(BasicNackOptions {
                                        requeue: false,
                                        ..Default::default()
                                    })
                                    .await;
                                continue;
                            }
                        };

                        let headers = delivery.properties.headers().as_ref();

                        let function_id = headers
                            .and_then(|h| h.inner().get("function_id"))
                            .and_then(|v| match v {
                                lapin::types::AMQPValue::LongString(s) => Some(s.to_string()),
                                _ => None,
                            })
                            .unwrap_or_default();

                        let traceparent = headers
                            .and_then(|h| h.inner().get("traceparent"))
                            .and_then(|v| match v {
                                lapin::types::AMQPValue::LongString(s) => Some(s.to_string()),
                                _ => None,
                            });

                        let baggage =
                            headers
                                .and_then(|h| h.inner().get("baggage"))
                                .and_then(|v| match v {
                                    lapin::types::AMQPValue::LongString(s) => Some(s.to_string()),
                                    _ => None,
                                });

                        let namespace = headers.and_then(|h| h.inner().get("namespace")).and_then(
                            |v| match v {
                                lapin::types::AMQPValue::LongString(s) => Some(s.to_string()),
                                _ => None,
                            },
                        );

                        let attempt = headers
                            .and_then(|h| h.inner().get("x-attempt"))
                            .and_then(|v| match v {
                                lapin::types::AMQPValue::LongUInt(n) => Some(*n),
                                _ => None,
                            })
                            .unwrap_or(0);

                        let message_id = delivery
                            .properties
                            .message_id()
                            .as_ref()
                            .map(|s| s.to_string());

                        delivery_map.write().await.insert(
                            delivery_id,
                            Arc::new(FunctionQueueDelivery {
                                delivery_id,
                                consumer_id,
                                queue_name: task_queue_name.clone(),
                                delivery,
                                operation: Mutex::new(()),
                                settled: AtomicBool::new(false),
                            }),
                        );

                        let msg = QueueMessage {
                            delivery_id,
                            function_id,
                            data,
                            attempt,
                            message_id,
                            traceparent,
                            baggage,
                            namespace,
                        };

                        if tx.send(msg).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "Error receiving delivery from function queue");
                    }
                }
            }
            if task_cancelled
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
                && let Err(err) = channel
                    .basic_cancel(&task_consumer_tag, BasicCancelOptions::default())
                    .await
            {
                task_cancelled.store(false, Ordering::Release);
                tracing::warn!(queue = %task_queue_name, error = %err, "failed to cancel RabbitMQ function queue consumer");
            }
            if let Err(err) = requeue_rabbitmq_deliveries(&delivery_map, Some(consumer_id)).await {
                tracing::error!(queue = %task_queue_name, error = %err, "failed to requeue RabbitMQ function queue deliveries after consumer stopped");
            }
        });
        self.function_consumer_tasks
            .write()
            .await
            .push(FunctionConsumerHandle {
                queue_name,
                consumer_id,
                consumer_tag,
                cancelled,
                task,
            });

        Ok(rx)
    }

    async fn stop_function_queue_consumer(&self, queue_name: &str) -> anyhow::Result<()> {
        let matching = {
            let mut active = self.function_consumer_tasks.write().await;
            let mut matching = Vec::new();
            let mut retained = Vec::with_capacity(active.len());
            for handle in active.drain(..) {
                if handle.queue_name == queue_name {
                    matching.push(handle);
                } else {
                    retained.push(handle);
                }
            }
            *active = retained;
            matching
        };

        // Once the connection is gone the broker has already dropped these
        // consumers and requeued their unacked deliveries, so cancel and
        // requeue failures are expected and must not block the rebuild.
        let connected = self.is_connected();
        let mut errors = Vec::new();
        for handle in &matching {
            if handle
                .cancelled
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
                && let Err(err) = self
                    .channel
                    .basic_cancel(&handle.consumer_tag, BasicCancelOptions::default())
                    .await
                    .map_err(|err| err.to_string())
                    .or_else(|err| if connected { Err(err) } else { Ok(()) })
            {
                handle.cancelled.store(false, Ordering::Release);
                errors.push(format!(
                    "failed to cancel RabbitMQ function queue consumer '{}': {err}",
                    handle.consumer_tag
                ));
            }
            handle.task.abort();
        }

        for handle in matching {
            let _ = handle.task.await;
            if connected
                && let Err(err) =
                    requeue_rabbitmq_deliveries(&self.delivery_map, Some(handle.consumer_id)).await
            {
                errors.push(err.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            anyhow::bail!(errors.join("; "))
        }
    }

    async fn forget_function_queue(&self, queue_name: &str) -> anyhow::Result<()> {
        self.function_queue_configs.write().await.remove(queue_name);
        Ok(())
    }

    async fn ack_function_queue(&self, queue_name: &str, delivery_id: u64) -> anyhow::Result<()> {
        let delivery = self.delivery_map.read().await.get(&delivery_id).cloned();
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
        delivery
            .delivery
            .ack(BasicAckOptions::default())
            .await
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("Failed to ack: {}", e))?;
        delivery.settled.store(true, Ordering::Release);
        self.delivery_map.write().await.remove(&delivery_id);
        Ok(())
    }

    async fn release_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
    ) -> anyhow::Result<()> {
        let delivery = self.delivery_map.read().await.get(&delivery_id).cloned();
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
        delivery
            .delivery
            .nack(BasicNackOptions {
                requeue: true,
                ..BasicNackOptions::default()
            })
            .await
            .map_err(|e| anyhow::anyhow!("Failed to requeue: {}", e))?;
        delivery.settled.store(true, Ordering::Release);
        self.delivery_map.write().await.remove(&delivery_id);
        Ok(())
    }

    async fn nack_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
        attempt: u32,
        max_retries: u32,
    ) -> anyhow::Result<()> {
        let delivery = self.delivery_map.read().await.get(&delivery_id).cloned();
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
        let broker_delivery = &delivery.delivery;

        if attempt < max_retries {
            let names = FnQueueNames::new(queue_name);

            let mut headers = broker_delivery
                .properties
                .headers()
                .clone()
                .unwrap_or_default();

            // Increment our own attempt counter so classic queues (which do not
            // populate x-delivery-count) can still track retry depth.
            let current_attempt = headers
                .inner()
                .get("x-attempt")
                .and_then(|v| match v {
                    lapin::types::AMQPValue::LongUInt(n) => Some(*n),
                    _ => None,
                })
                .unwrap_or(0);
            headers.insert(
                "x-attempt".into(),
                lapin::types::AMQPValue::LongUInt(current_attempt + 1),
            );

            let mut properties = lapin::BasicProperties::default()
                .with_content_type("application/json".into())
                .with_delivery_mode(2)
                .with_headers(headers);

            // Preserve message_id through retries so DLQ messages remain identifiable
            if let Some(mid) = broker_delivery.properties.message_id() {
                properties = properties.with_message_id(mid.clone());
            }
            if let Some(priority) = broker_delivery.properties.priority() {
                properties = properties.with_priority(*priority);
            }

            let base_backoff_ms = self
                .function_queue_configs
                .read()
                .await
                .get(queue_name)
                .map_or(1_000, |config| config.backoff_ms);
            let delay_ms = base_backoff_ms.saturating_mul(2_u64.saturating_pow(attempt));
            properties = properties.with_expiration(delay_ms.to_string().into());

            let publish_result: anyhow::Result<_> = async {
                let confirmation = self
                    .channel
                    .basic_publish(
                        &names.retry_exchange(),
                        queue_name,
                        BasicPublishOptions::default(),
                        &broker_delivery.data,
                        properties,
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to publish to retry exchange: {}", e))?
                    .await
                    .map_err(|e| anyhow::anyhow!("Failed to confirm retry publish: {}", e))?;
                if !confirmation.is_ack() {
                    anyhow::bail!("RabbitMQ did not acknowledge retry publish");
                }
                Ok(confirmation)
            }
            .await;

            if let Err(publish_err) = publish_result {
                let requeue_result = broker_delivery
                    .nack(BasicNackOptions {
                        requeue: true,
                        ..Default::default()
                    })
                    .await;
                return match requeue_result {
                    Ok(_) => {
                        delivery.settled.store(true, Ordering::Release);
                        self.delivery_map.write().await.remove(&delivery_id);
                        Err(publish_err)
                    }
                    Err(requeue_err) => Err(anyhow::anyhow!(
                        "{publish_err}; also failed to requeue original delivery: {requeue_err}"
                    )),
                };
            }

            // Publish and confirm the retry copy before acknowledging the
            // original. This chooses a possible duplicate over message loss
            // when the broker fails between the two operations.
            broker_delivery
                .ack(BasicAckOptions::default())
                .await
                .map_err(|e| anyhow::anyhow!("Failed to ack for retry: {}", e))?;

            tracing::debug!(
                queue = %queue_name,
                attempt = attempt,
                max_retries = max_retries,
                "Message sent to retry queue"
            );
        } else {
            // Exhausted: nack without requeue. The main queue's DLX points to the
            // DLQ exchange, so RabbitMQ routes the message there automatically.
            broker_delivery
                .nack(BasicNackOptions {
                    requeue: false,
                    ..Default::default()
                })
                .await
                .map_err(|e| anyhow::anyhow!("Failed to nack to DLQ: {}", e))?;

            tracing::warn!(
                queue = %queue_name,
                attempt = attempt,
                max_retries = max_retries,
                "Message exhausted retries, routed to DLQ"
            );
        }

        delivery.settled.store(true, Ordering::Release);
        self.delivery_map.write().await.remove(&delivery_id);
        Ok(())
    }

    /// Deviation from the engine (see module doc): `consumer_count` is
    /// dropped (no field for it in this worker's `TopicStats`);
    /// `delivered`/`failed` are always `0` (not tracked by this adapter).
    ///
    /// A topic with subscriptions on this worker sums their queues, retry
    /// queues and DLQs (the engine's lookup of the bare `iii.{topic}.queue`,
    /// which topic-fanout never declares, always read `0`).
    async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
        let is_configured_function_queue =
            self.function_queue_configs.read().await.contains_key(topic);
        if !is_configured_function_queue && !topic.starts_with("__fn_queue::") {
            // A topic's jobs sit in its subscriptions' queues (waiting, or in
            // the retry queue for a backoff) and dead-letter into their DLQs.
            let ids: Vec<String> = self
                .subscriptions
                .read()
                .await
                .keys()
                .filter(|(t, _)| t == topic)
                .map(|(_, id)| id.clone())
                .collect();
            if !ids.is_empty() {
                let names = RabbitNames::new(topic);
                let (mut depth, mut dlq_depth) = (0, 0);
                for id in &ids {
                    depth += self.passive_queue_count(&names.subscriber_queue(id)).await
                        + self.passive_queue_count(&names.subscriber_retry(id)).await;
                    dlq_depth += self.passive_queue_count(&names.subscriber_dlq(id)).await;
                }
                return Ok(TopicStats {
                    depth,
                    dlq_depth,
                    delivered: 0,
                    failed: 0,
                });
            }
        }
        let (queue_name, dlq_name) = if let Some(name) = topic.strip_prefix("__fn_queue::") {
            let names = FnQueueNames::new(name);
            (names.queue(), names.dlq())
        } else if is_configured_function_queue {
            let names = FnQueueNames::new(topic);
            (names.queue(), names.dlq())
        } else {
            let names = RabbitNames::new(topic);
            (names.queue(), names.dlq())
        };

        let depth = self.passive_queue_count(&queue_name).await;
        let dlq_depth = self.passive_queue_count(&dlq_name).await;

        Ok(TopicStats {
            depth,
            dlq_depth,
            delivered: 0,
            failed: 0,
        })
    }

    /// Deviation from the engine (see module doc): `depth` carries the
    /// per-topic subscriber count (this worker's `TopicInfo` has no
    /// `subscriber_count` field), same repurposing `adapters/redis.rs`
    /// already documents for its own `list_topics`.
    async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
        let subs = self.subscriptions.read().await;
        let mut topics: HashMap<String, u64> = HashMap::new();
        for (topic, _) in subs.keys() {
            *topics.entry(topic.clone()).or_insert(0u64) += 1;
        }
        drop(subs);
        let function_queues = self
            .function_queue_configs
            .read()
            .await
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        for queue_name in function_queues {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                topics.entry(queue_name.clone())
            {
                let depth = self
                    .topic_stats(&format!("__fn_queue::{queue_name}"))
                    .await?
                    .depth;
                entry.insert(depth);
            }
        }
        Ok(topics
            .into_iter()
            .map(|(name, count)| TopicInfo { name, depth: count })
            .collect())
    }

    async fn connection_lost(&self) {
        let mut lost = self.lost.clone();
        loop {
            if !self.is_connected() {
                return;
            }
            tokio::select! {
                changed = lost.changed() => {
                    if changed.is_err() {
                        tokio::time::sleep(CONNECTION_CHECK_INTERVAL).await;
                    }
                }
                _ = tokio::time::sleep(CONNECTION_CHECK_INTERVAL) => {}
            }
        }
    }

    async fn shutdown(&self) {
        // A dead connection has nothing to wait for: its acks are no-ops.
        let drain = if self.is_connected() {
            self.shutdown_drain
        } else {
            std::time::Duration::ZERO
        };
        let deadline = tokio::time::Instant::now() + drain;
        let subs = self
            .subscriptions
            .write()
            .await
            .drain()
            .map(|(_, sub)| {
                let _ = sub.cancel.send(());
                (sub.consumer_tag, sub.task_handle)
            })
            .collect::<Vec<_>>();
        for (consumer_tag, _) in &subs {
            let _ = self
                .channel
                .basic_cancel(consumer_tag, BasicCancelOptions::default())
                .await;
        }
        // Graceful stop: the consumers are cancelled above, so nothing new
        // arrives; in-flight jobs get `shutdown_drain` to finish and ack (or
        // publish their retry). Whatever is still running after that is
        // abandoned ON PURPOSE: it is unacked, and closing the connection
        // below hands it back to the queue with its body, and so its attempt
        // count, untouched (at-least-once). A job is never acked before its
        // retry or DLQ copy is published, so no stop point loses one.
        for (_, mut task) in subs {
            if tokio::time::timeout_at(deadline, &mut task).await.is_err() {
                tracing::warn!(
                    "in-flight jobs outlived the shutdown drain; they go back to the queue"
                );
                task.abort();
                let _ = task.await;
            }
        }

        let tasks = self
            .function_consumer_tasks
            .write()
            .await
            .drain(..)
            .collect::<Vec<_>>();
        for handle in &tasks {
            if handle
                .cancelled
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let _ = self
                    .channel
                    .basic_cancel(&handle.consumer_tag, BasicCancelOptions::default())
                    .await;
            }
            handle.task.abort();
        }
        for handle in tasks {
            let _ = handle.task.await;
        }
        if let Err(err) = requeue_rabbitmq_deliveries(&self.delivery_map, None).await {
            tracing::error!(error = %err, "failed to requeue RabbitMQ function queue deliveries during shutdown");
        }
        // Unacked deliveries return to their queues with the connection.
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            self.connection.close(200, "queue worker stopping"),
        )
        .await;
    }
}

async fn requeue_rabbitmq_deliveries(
    delivery_map: &Arc<RwLock<HashMap<u64, Arc<FunctionQueueDelivery>>>>,
    consumer_id: Option<u64>,
) -> anyhow::Result<()> {
    let deliveries = {
        let active = delivery_map.read().await;
        active
            .values()
            .filter(|delivery| {
                consumer_id.is_none_or(|consumer_id| delivery.consumer_id == consumer_id)
            })
            .cloned()
            .collect::<Vec<_>>()
    };

    let mut errors = Vec::new();
    for delivery in deliveries {
        let _operation = delivery.operation.lock().await;
        if delivery.settled.load(Ordering::Acquire) {
            delivery_map.write().await.remove(&delivery.delivery_id);
            continue;
        }
        if let Err(err) = delivery
            .delivery
            .nack(BasicNackOptions {
                requeue: true,
                ..Default::default()
            })
            .await
        {
            tracing::error!(queue = %delivery.queue_name, error = %err, "failed to requeue unacknowledged RabbitMQ function queue delivery");
            errors.push(err.to_string());
            continue;
        }
        delivery.settled.store(true, Ordering::Release);
        delivery_map.write().await.remove(&delivery.delivery_id);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        anyhow::bail!(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_connection_is_replaced_after_an_error_before_channel_ids_wrap() {
        assert!(
            !replace_due(false, 100_000, 2047),
            "without an error ids recycle"
        );
        assert!(!replace_due(true, 1022, 2047));
        assert!(replace_due(true, 1023, 2047));
        assert!(replace_due(true, 4, 8));
    }

    #[test]
    fn bare_function_queue_name_resolves_to_function_dlq() {
        assert_eq!(
            RabbitMQAdapter::resolve_dlq_name("tax-returns", true),
            ("iii.__fn_queue::tax-returns::dlq.queue".to_string(), true,)
        );
    }
}

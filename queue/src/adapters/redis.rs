//! Redis pub/sub transport adapter.
//!
//! 1:1 port of the engine builtin's `RedisAdapter`
//! (`engine/src/workers/queue/adapters/redis_adapter.rs`, whole file),
//! including its limitations: this transport is pub/sub only — it has no
//! DLQ, retries, or message durability. Each `(topic, id)` subscription uses
//! its own subscriber connection so Redis fans a copy out to every
//! subscriber.
//! Seams applied for the standalone worker:
//! - `Arc<Engine>` + `engine.call(...)` inside the pubsub task ->
//!   `Arc<dyn crate::subscribers::Invoker>` + [`Subscriber::deliver`].
//! - Telemetry spans (the engine's `tracing::info_span!` + OTel
//!   `with_parent_headers`) are dropped; the `__trace` envelope
//!   (`traceparent`/`baggage`) is still built on `enqueue` and unwrapped on
//!   `subscribe` exactly like the engine, so a future consumer could still
//!   read it, it just isn't used to parent a span here.
//! - `QueueAdapter::shutdown` (required by this worker's trait, absent from
//!   the engine's) aborts every subscription task, mirroring the engine's
//!   "abort consumer tasks in place" behavior at process teardown.
//!
//! Testability note: [`RedisAdapter::new`]/[`RedisAdapter::from_config`]
//! connect to Redis eagerly (engine parity), so unit tests can't construct
//! a live instance without a running Redis. The one piece of pure logic is
//! extracted so it's covered without a connection:
//! [`RedisAdapter::resolve_redis_url`] — config parsing.
//!
//! The DLQ methods need no such extraction: they return a constant error
//! ([`DLQ_NOT_SUPPORTED`]) without touching `self` at all, so the constant
//! itself is the unit under test.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use redis::{AsyncCommands, Client, aio::ConnectionManager};
use serde_json::Value;
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::adapter::{QueueAdapter, QueueMessage, TopicInfo};
use crate::config::broker_address;
use crate::stamp::Stamp;
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber};

/// `engine/src/workers/redis.rs:9`.
const DEFAULT_REDIS_CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
/// `engine/src/workers/queue/adapters/redis_adapter.rs:84` (`make_adapter`).
const DEFAULT_REDIS_URL: &str = "redis://localhost:6379";
/// Verbatim engine error string
/// (`engine/src/workers/queue/adapters/redis_adapter.rs:338` etc.).
const DLQ_NOT_SUPPORTED: &str = "RedisAdapter does not support DLQ operations (pub/sub only)";

/// Where a message's stamp is, beside its trace and its data.
const STAMP_KEY: &str = "stamp";

pub struct RedisAdapter {
    publisher: Arc<Mutex<ConnectionManager>>,
    subscriber: Arc<Client>,
    subscriptions: Arc<RwLock<HashMap<(String, String), SubscriptionInfo>>>,
    invoker: Arc<dyn Invoker>,
}

struct SubscriptionInfo {
    task_handle: JoinHandle<()>,
}

impl RedisAdapter {
    /// Connects to Redis eagerly, exact engine parity: same timeout
    /// constant and same error messages
    /// (`engine/src/workers/queue/adapters/redis_adapter.rs:48-63`).
    pub async fn new(redis_url: String, invoker: Arc<dyn Invoker>) -> anyhow::Result<Self> {
        let client = Client::open(redis_url.as_str())?;

        let manager = timeout(
            DEFAULT_REDIS_CONNECTION_TIMEOUT,
            client.get_connection_manager(),
        )
        .await
        .map_err(|_| {
            anyhow::anyhow!(
                "Redis connection timed out after {:?}. Please ensure Redis is running at: {}",
                DEFAULT_REDIS_CONNECTION_TIMEOUT,
                broker_address(&redis_url)
            )
        })?
        .map_err(|e| {
            let address = broker_address(&redis_url);
            anyhow::anyhow!("Failed to connect to Redis at {address}: {e}")
        })?;

        Ok(Self {
            publisher: Arc::new(Mutex::new(manager)),
            subscriber: Arc::new(client),
            subscriptions: Arc::new(RwLock::new(HashMap::new())),
            invoker,
        })
    }

    /// Pure config-parsing logic split out of [`Self::from_config`] so it's
    /// unit-testable without connecting to Redis. Engine parity: config key
    /// `redis_url`, default `redis://localhost:6379`
    /// (`engine/src/workers/queue/adapters/redis_adapter.rs:77-88`).
    fn resolve_redis_url(config: Option<&Value>) -> String {
        config
            .and_then(|v| v.get("redis_url"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| DEFAULT_REDIS_URL.to_string())
    }

    /// Factory entry point: parses `config` (`{redis_url}`) and connects.
    /// Called by the adapter factory that wires `config.adapter.name ==
    /// "redis"` into a live `RedisAdapter`.
    pub async fn from_config(
        config: Option<&Value>,
        invoker: Arc<dyn Invoker>,
    ) -> anyhow::Result<Self> {
        let redis_url = Self::resolve_redis_url(config);
        Self::new(redis_url, invoker).await
    }
}

#[async_trait]
impl QueueAdapter for RedisAdapter {
    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        traceparent: Option<String>,
        baggage: Option<String>,
        stamp: Option<Stamp>,
    ) {
        let topic = topic.to_string();
        let publisher = Arc::clone(&self.publisher);

        tracing::debug!(topic = %topic, data = %data, "Publishing to Redis queue");

        // Wrap data in an envelope that includes trace context — kept
        // exactly like the engine even though nothing here parents a span
        // off of it (see module doc). The stamp is beside the two, and a
        // version that doesn't know it still finds the data.
        let mut envelope = serde_json::json!({
            "__trace": {
                "traceparent": traceparent,
                "baggage": baggage,
            },
            "data": data,
        });
        if let Some(stamp) = &stamp {
            envelope[STAMP_KEY] = stamp.metadata();
        }

        let json = match serde_json::to_string(&envelope) {
            Ok(json) => json,
            Err(e) => {
                tracing::error!(error = %e, topic = %topic, "Failed to serialize queue data");
                return;
            }
        };

        let mut conn = publisher.lock().await;

        if let Err(e) = conn.publish::<_, _, ()>(&topic, &json).await {
            tracing::error!(error = %e, topic = %topic, "Failed to publish to Redis queue");
        } else {
            tracing::debug!(topic = %topic, "Published to Redis queue");
        }
    }

    async fn subscribe(
        &self,
        topic: &str,
        id: &str,
        subscriber: Subscriber,
        _queue_config: Option<SubscriberQueueConfig>,
    ) {
        let topic = topic.to_string();
        let id = id.to_string();
        let subscriber_id = subscriber.id().to_string();
        let connection = Arc::clone(&self.subscriber);
        let invoker = Arc::clone(&self.invoker);
        let subscriptions = Arc::clone(&self.subscriptions);
        let key = (topic.clone(), id.clone());

        // Ignore duplicate ids on one topic. Distinct ids each get their own
        // pub/sub connection and therefore their own message copy. The write
        // lock is held from this check through the insert below: two racing
        // same-key subscribes would otherwise both spawn a pubsub task, and
        // the overwritten one would keep delivering forever (dropping a
        // JoinHandle detaches the task, it does not abort it).
        let mut subs = subscriptions.write().await;
        if subs.contains_key(&key) {
            tracing::warn!(topic = %topic, id = %id, "Already subscribed to topic");
            return;
        }

        let topic_for_task = topic.clone();
        let id_for_task = id.clone();
        let subscriber_id_for_task = subscriber_id.clone();

        tracing::debug!(topic = %topic_for_task, id = %id_for_task, subscriber = %subscriber_id_for_task, "Subscribing to Redis channel");

        let task_handle = tokio::spawn(async move {
            let mut pubsub = match connection.get_async_pubsub().await {
                Ok(pubsub) => pubsub,
                Err(e) => {
                    tracing::error!(error = %e, topic = %topic_for_task, "Failed to get async pubsub connection");
                    return;
                }
            };

            if let Err(e) = pubsub.subscribe(&topic_for_task).await {
                tracing::error!(error = %e, topic = %topic_for_task, "Failed to subscribe to Redis channel");
                return;
            }

            tracing::debug!(
                topic = %topic_for_task,
                id = %id_for_task,
                subscriber = %subscriber_id_for_task,
                "Subscribed to Redis channel"
            );

            let mut msg = pubsub.into_on_message();

            while let Some(msg) = msg.next().await {
                let payload: String = match msg.get_payload() {
                    Ok(payload) => payload,
                    Err(e) => {
                        tracing::error!(error = %e, topic = %topic_for_task, "Failed to get message payload");
                        continue;
                    }
                };

                tracing::debug!(payload = %payload, "Received message from Redis");

                let parsed: Value = match serde_json::from_str(&payload) {
                    Ok(data) => data,
                    Err(e) => {
                        tracing::error!(error = %e, topic = %topic_for_task, "Failed to parse message as JSON");
                        continue;
                    }
                };

                // Extract trace context from envelope, with backward
                // compatibility. Only treat as envelope when "__trace" is an
                // object AND "data" is present, so payloads that merely
                // contain a "__trace" key are not silently clobbered — same
                // guard as the engine.
                let (data, traceparent, baggage, stamp) =
                    if parsed.get("__trace").and_then(|v| v.as_object()).is_some()
                        && parsed.get("data").is_some()
                    {
                        let trace = parsed.get("__trace").unwrap();
                        let data = parsed.get("data").cloned().unwrap();
                        let traceparent = trace
                            .get("traceparent")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let baggage = trace
                            .get("baggage")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        (data, traceparent, baggage, parsed.get(STAMP_KEY).cloned())
                    } else {
                        // Legacy format or non-envelope payload: use entire
                        // payload as data.
                        (parsed, None, None, None)
                    };
                let stamp: Option<Stamp> = match stamp.map(serde_json::from_value).transpose() {
                    Ok(stamp) => stamp,
                    Err(e) => {
                        tracing::error!(error = %e, topic = %topic_for_task, "Failed to parse the stamp of a message");
                        continue;
                    }
                };

                tracing::debug!(topic = %topic_for_task, subscriber = %subscriber_id_for_task, traceparent = ?traceparent, baggage = ?baggage, "Received message from Redis queue, delivering it");

                let invoker = Arc::clone(&invoker);
                let subscriber = subscriber.clone();
                let topic_for_call = topic_for_task.clone();

                tokio::spawn(async move {
                    let delivered = subscriber.deliver(invoker.as_ref(), data, stamp.as_ref());
                    if let Err(e) = delivered.await {
                        tracing::error!(
                            error = %e,
                            subscriber = %subscriber.id(),
                            topic = %topic_for_call,
                            "Failed to deliver queue message"
                        );
                    }
                });
            }

            tracing::debug!(topic = %topic_for_task, id = %id_for_task, "Subscription task ended");
        });

        tracing::debug!("Subscription task spawned");

        subs.insert(key, SubscriptionInfo { task_handle });
    }

    /// `_retain` does not apply: a pub/sub subscription holds no queue, so a
    /// message published while no subscription is connected is lost.
    async fn unsubscribe(&self, topic: &str, id: &str, _retain: Duration) {
        let mut subs = self.subscriptions.write().await;
        if let Some(sub_info) = subs.remove(&(topic.to_string(), id.to_string())) {
            tracing::debug!(topic = %topic, id = %id, "Unsubscribing from Redis channel");
            // Abort is safe here: per-message invocations run in their own
            // detached tasks, and a pub/sub loop holds no durable state.
            sub_info.task_handle.abort();
        } else {
            tracing::warn!(topic = %topic, id = %id, "No active subscription found");
        }
    }

    async fn redrive_dlq(&self, _topic: &str) -> anyhow::Result<u64> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    async fn redrive_dlq_message(&self, _topic: &str, _message_id: &str) -> anyhow::Result<bool> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    async fn discard_dlq_message(&self, _topic: &str, _message_id: &str) -> anyhow::Result<bool> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    async fn abilities(&self) -> crate::adapter::Abilities {
        crate::adapter::Abilities::default()
    }

    async fn dlq_count(&self, _topic: &str) -> anyhow::Result<u64> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    // `topic_stats` and `dlq_peek` are intentionally NOT overridden: the
    // engine's redis adapter doesn't override them either, so both fall
    // back to the trait's default bodies (`TopicStats::default()` /
    // `Ok(vec![])`) — same as the engine falling back to its own trait
    // defaults for this adapter.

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
        // RabbitMQ-only feature; the redis pub/sub adapter ignores it, same
        // as the engine.
        _priority: Option<u8>,
        stamp: Option<Stamp>,
    ) -> anyhow::Result<()> {
        let channel = format!("__queue::{}", queue_name);
        let publisher = Arc::clone(&self.publisher);

        let mut envelope = serde_json::json!({
            "__trace": {
                "traceparent": traceparent,
                "baggage": baggage,
            },
            "function_id": function_id,
            "message_id": message_id,
            "data": data,
            "namespace": namespace,
        });
        if let Some(stamp) = &stamp {
            envelope[STAMP_KEY] = stamp.metadata();
        }

        let json = serde_json::to_string(&envelope).map_err(|err| {
            anyhow::anyhow!("failed to serialize function queue message for '{queue_name}': {err}")
        })?;

        tracing::debug!(queue = %queue_name, function_id = %function_id, "Publishing to Redis function queue channel");

        let mut conn = publisher.lock().await;

        conn.publish::<_, _, ()>(&channel, &json)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "failed to publish to Redis function queue channel '{channel}': {err}"
                )
            })
    }

    async fn setup_function_queue(
        &self,
        _queue_name: &str,
        _config: &crate::adapter::FunctionQueueConfig,
    ) -> anyhow::Result<()> {
        anyhow::bail!("Redis does not support durable function queues")
    }

    async fn consume_function_queue(
        &self,
        _queue_name: &str,
        _prefetch: u32,
    ) -> anyhow::Result<mpsc::Receiver<QueueMessage>> {
        anyhow::bail!("Redis does not support durable function queues")
    }

    async fn list_topics(&self) -> anyhow::Result<Vec<TopicInfo>> {
        // This worker's `TopicInfo` has no
        // `broker_type`/`subscriber_count` fields (unlike the engine's), so
        // the subscriber count is carried in `depth` — the closest
        // available field — for lack of a better one.
        let subs = self.subscriptions.read().await;
        let mut topics = HashMap::<String, u64>::new();
        for (topic, _) in subs.keys() {
            *topics.entry(topic.clone()).or_default() += 1;
        }
        Ok(topics
            .into_iter()
            .map(|(name, depth)| TopicInfo { name, depth })
            .collect())
    }

    async fn shutdown(&self) {
        let mut subs = self.subscriptions.write().await;
        for (_, sub) in subs.drain() {
            sub.task_handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_failed_connect_has_no_user_and_no_password_in_its_error() {
        struct Nobody;
        #[async_trait]
        impl Invoker for Nobody {
            async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
                Ok(None)
            }
        }
        // Port 1: nothing listens.
        let url = "redis://user:made-up@127.0.0.1:1".to_string();
        let connect = RedisAdapter::new(url, Arc::new(Nobody)).await;
        let error = connect.err().unwrap().to_string();
        assert!(error.contains("Redis"), "{error}");
        assert!(error.contains("127.0.0.1:1"), "{error}");
        assert!(
            !error.contains("made-up") && !error.contains("user"),
            "{error}"
        );
    }

    #[test]
    fn resolve_redis_url_defaults_when_absent() {
        assert_eq!(RedisAdapter::resolve_redis_url(None), DEFAULT_REDIS_URL);
    }

    #[test]
    fn resolve_redis_url_defaults_when_config_has_no_redis_url_key() {
        let config = json!({"other": "value"});
        assert_eq!(
            RedisAdapter::resolve_redis_url(Some(&config)),
            DEFAULT_REDIS_URL
        );
    }

    #[test]
    fn resolve_redis_url_uses_explicit_url() {
        let config = json!({"redis_url": "redis://example.com:1234"});
        assert_eq!(
            RedisAdapter::resolve_redis_url(Some(&config)),
            "redis://example.com:1234"
        );
    }

    #[test]
    fn dlq_not_supported_message_is_exact_engine_string() {
        // Single source of truth for all four DLQ-family trait methods —
        // see the module doc's testability note.
        assert_eq!(
            DLQ_NOT_SUPPORTED,
            "RedisAdapter does not support DLQ operations (pub/sub only)"
        );
    }
}

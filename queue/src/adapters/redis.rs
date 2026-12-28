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

use anyhow::Context;
use async_trait::async_trait;
use futures::StreamExt;
use iii_sdk::fx::{Call, Connect, Fx};
use redis::{AsyncCommands, Client, aio::ConnectionManager};
use serde_json::Value;
use tokio::sync::{Mutex, RwLock};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::adapter::{Found, QueueAdapter, TopicInfo};
use crate::config::broker_address;
use crate::fx::{OnMessage, Redis};
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber};

/// `engine/src/workers/redis.rs:9`.
const DEFAULT_REDIS_CONNECTION_TIMEOUT: Duration = Duration::from_secs(5);
/// `engine/src/workers/queue/adapters/redis_adapter.rs:84` (`make_adapter`).
const DEFAULT_REDIS_URL: &str = "redis://localhost:6379";
/// Verbatim engine error string
/// (`engine/src/workers/queue/adapters/redis_adapter.rs:338` etc.).
const DLQ_NOT_SUPPORTED: &str = "RedisAdapter does not support DLQ operations (pub/sub only)";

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
    /// Connects to Redis eagerly, with the timeout of the engine's adapter
    /// (`engine/src/workers/queue/adapters/redis_adapter.rs:48-63`). The errors
    /// differ: they name the broker by host and port only.
    pub async fn new(redis_url: String, invoker: Arc<dyn Invoker>) -> anyhow::Result<Self> {
        let client = Client::open(redis_url.as_str())?;

        // The manager waits more than 6 s between its tries before it gives an
        // error of its own, so this limit always comes first.
        let connect = client.get_connection_manager().fx::<Connect<Redis>>();
        let connected = timeout(DEFAULT_REDIS_CONNECTION_TIMEOUT, connect).await;
        let Ok(Ok(manager)) = connected else {
            anyhow::bail!(
                "Redis connection timed out after {:?}. Please ensure Redis is running at: {}",
                DEFAULT_REDIS_CONNECTION_TIMEOUT,
                broker_address(&redis_url)
            );
        };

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
    ) -> anyhow::Result<()> {
        let publisher = Arc::clone(&self.publisher);

        tracing::debug!(topic = %topic, data = %data, "Publishing to Redis queue");

        // Wrap data in an envelope that includes trace context — kept
        // exactly like the engine even though nothing here parents a span
        // off of it (see module doc).
        let envelope = serde_json::json!({
            "__trace": {
                "traceparent": traceparent,
                "baggage": baggage,
            },
            "data": data,
        });

        let json = serde_json::to_string(&envelope)?;
        let mut conn = publisher.lock().await;
        conn.publish::<_, _, ()>(topic, &json)
            .await
            .fx::<Connect<Redis>>()
            .with_context(|| format!("the message was not published to Redis topic '{topic}'"))?;
        tracing::debug!(topic = %topic, "Published to Redis queue");
        Ok(())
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
            let mut pubsub = match connection.get_async_pubsub().await.fx::<Connect<Redis>>() {
                Ok(pubsub) => pubsub,
                Err(e) => {
                    tracing::error!(error = %e, topic = %topic_for_task, "Failed to get async pubsub connection");
                    return;
                }
            };

            if let Err(e) = pubsub
                .subscribe(&topic_for_task)
                .await
                .fx::<Connect<Redis>>()
            {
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
                let (data, traceparent, baggage) =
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
                        (data, traceparent, baggage)
                    } else {
                        // Legacy format or non-envelope payload: use entire
                        // payload as data.
                        (parsed, None, None)
                    };

                tracing::debug!(topic = %topic_for_task, subscriber = %subscriber_id_for_task, traceparent = ?traceparent, baggage = ?baggage, "Received message from Redis queue, delivering it");

                let invoker = Arc::clone(&invoker);
                let subscriber = subscriber.clone();
                let topic_for_call = topic_for_task.clone();

                tokio::spawn(async move {
                    if let Err(e) = subscriber
                        .deliver(invoker.as_ref(), data)
                        .await
                        .fx::<Call<OnMessage>>()
                    {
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

    async fn redrive_dlq_messages(
        &self,
        _topic: &str,
        _message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    async fn discard_dlq_messages(
        &self,
        _topic: &str,
        _message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<String>> {
        Err(anyhow::anyhow!(DLQ_NOT_SUPPORTED))
    }

    async fn dlq_find(
        &self,
        _topic: &str,
        _message_ids: &[String],
        _within: Duration,
    ) -> anyhow::Result<Found<Value>> {
        Ok(Vec::new().into()) // as `dlq_peek`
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
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct Nobody;
    #[async_trait]
    impl TestInvoker for Nobody {
        async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(Nobody);

    /// The server says no at once, each time. When a new version of the client
    /// gives up before the limit, this fails: then its error has to be told.
    #[tokio::test]
    async fn the_limit_ends_a_connect_before_the_client_gives_up() {
        let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        let refused = tokio::spawn(async move {
            for refused in 1.. {
                let (mut client, _) = server.accept().await.unwrap();
                let _ = client.read(&mut [0; 1024]).await;
                let _ = client.write_all(b"-WRONGPASS no such user\r\n").await;
                if refused == 3 {
                    return;
                }
            }
        });
        let start = tokio::time::Instant::now();
        let connect = RedisAdapter::new(format!("redis://:no@{address}"), Arc::new(Nobody)).await;
        assert!(start.elapsed() >= DEFAULT_REDIS_CONNECTION_TIMEOUT);
        assert!(refused.is_finished(), "it tried again");
        assert_eq!(
            connect.err().unwrap().to_string(),
            format!(
                "Redis connection timed out after 5s. Please ensure Redis is running at: {address}"
            )
        );
    }

    #[tokio::test]
    async fn a_failed_connect_has_no_user_and_no_password_in_its_error() {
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
        // Single source of truth for all six DLQ methods that refuse —
        // see the module doc's testability note.
        assert_eq!(
            DLQ_NOT_SUPPORTED,
            "RedisAdapter does not support DLQ operations (pub/sub only)"
        );
    }
}

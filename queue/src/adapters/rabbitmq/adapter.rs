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
    collections::{HashMap, HashSet},
    str::FromStr,
    sync::{
        Arc, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use lapin::{Channel, Connection, ConnectionProperties, message::Delivery, options::*};
use serde_json::Value;
use tokio::{
    sync::{Mutex, OwnedRwLockWriteGuard, RwLock, oneshot, watch},
    task::JoinHandle,
    time::Instant,
};
use uuid::Uuid;

use crate::adapter::{
    Found, FunctionQueueConfig, LOOK, LookedAt, QueueAdapter, QueueMessage, TopicInfo,
};
use crate::store::{Counted, TopicStats};
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber};
use crate::tries::now_ms;

use super::naming::{FnQueueNames, RabbitNames};
use super::publisher::Publisher;
use super::retry::RetryHandler;
use super::taker::{Taker, messages_in};
use super::topology::TopologyManager;
use super::types::{Job, QueueMode, RabbitMQConfig, priority_from_data};
use super::worker::Worker;
use crate::runtime::RECONNECT_CONNECT_TIMEOUT;

/// How often [`RabbitMQAdapter::connection_lost`] re-checks the connection
/// status, in case the error hook never fires.
const CONNECTION_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);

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
    /// By the name of a DLQ. Whoever takes messages out of it to look at them
    /// writes, and whoever counts them reads: until they are handed back
    /// nobody else sees or counts them.
    dlq_turns: std::sync::Mutex<HashMap<String, Arc<RwLock<()>>>>,
    /// The last count of each DLQ, and when it was (epoch ms).
    dlq_counts: std::sync::Mutex<HashMap<String, (u64, u64)>>,
}

/// How long a dead letter that was sent back in line waits for the broker to
/// confirm that it has it. It does so in milliseconds, or, while it is low on
/// memory or disk, not at all.
const CONFIRM_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the answer of a pass waits until the broker counts what it handed
/// back. The next pass waits longer: see [`Held::release`].
const HAND_BACK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// How long the broker may take to count one more of what a pass handed back.
/// After that somebody else has the ones that are missing.
const HAND_BACK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long after its own time is over a search waits for the broker's answer.
const BROKER_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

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

    /// How many messages a queue holds; `None` when the broker has no such
    /// queue. A broker that doesn't answer is an error, never zero.
    async fn passive_queue_count(&self, queue_name: &str) -> anyhow::Result<Option<u64>> {
        let channel = self.operation_channel("queue inspection").await?;
        match messages_in(&channel, queue_name).await {
            Ok(count) => Ok(Some(count)),
            Err(e) if is_not_found(&e) => Ok(None),
            Err(e) => Err(anyhow::anyhow!("Failed to count a queue: {}", e)),
        }
    }

    fn dlq_turn(&self, dlq_name: &str) -> Arc<RwLock<()>> {
        let mut turns = self
            .dlq_turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::clone(turns.entry(dlq_name.to_string()).or_default())
    }

    /// Keeps the count of a DLQ for whoever asks during a pass.
    fn dlq_counted(&self, dlq_name: &str, count: u64) {
        let mut counts = self
            .dlq_counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        counts.insert(dlq_name.to_string(), (count, now_ms()));
    }

    /// How many messages a DLQ holds, and when they were counted; `None` when
    /// the broker has no such queue. During a pass the broker counts only what
    /// the pass has not taken, so this answers the count from before it: a
    /// pass can take seconds, and nobody who only looks waits for it.
    async fn dlq_depth(&self, dlq_name: &str) -> anyhow::Result<Option<(u64, Counted)>> {
        let turn = self.dlq_turn(dlq_name);
        let Ok(_counting) = turn.try_read() else {
            let counts = self
                .dlq_counts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            return Ok(Some(match counts.get(dlq_name) {
                Some((count, at)) => (*count, Counted::At(*at)),
                None => (0, Counted::Never),
            }));
        };
        let count = self.passive_queue_count(dlq_name).await?;
        if let Some(count) = count {
            self.dlq_counted(dlq_name, count);
        }
        Ok(count.map(|count| (count, Counted::Now)))
    }

    /// Waits for the turn at a topic's DLQ, and begins a pass over it. `None`
    /// when the turn didn't come in time.
    async fn begin_pass(
        &self,
        topic: &str,
        operation: &str,
        until: Option<Instant>,
    ) -> anyhow::Result<Option<Pass>> {
        let (dlq_name, is_fn_queue) = self.resolve_dlq_name_for_topic(topic).await;
        let turn = self.dlq_turn(&dlq_name).write_owned();
        let turn = match until {
            None => turn.await,
            Some(until) => match tokio::time::timeout_at(until, turn).await {
                Ok(turn) => turn,
                Err(_) => return Ok(None),
            },
        };
        let channel = self.operation_channel(operation).await?;
        let here = messages_in(&channel, &dlq_name).await.map_err(|e| {
            let no_queue = is_not_found(&e).then_some(NoSuchQueue);
            let said = format!("Failed to get DLQ info: {e}");
            match no_queue {
                Some(no_queue) => anyhow::Error::new(no_queue).context(said),
                None => anyhow::anyhow!(said),
            }
        })?;
        self.dlq_counted(&dlq_name, here);
        Ok(Some(Pass {
            dlq_name,
            is_fn_queue,
            channel,
            here,
            turn,
        }))
    }

    /// A search whose turn at the DLQ didn't come: it looked at none.
    async fn not_begun<T>(&self, topic: &str) -> Found<T> {
        let (dlq_name, _) = self.resolve_dlq_name_for_topic(topic).await;
        let counts = self
            .dlq_counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let of = counts.get(&dlq_name).map_or(0, |(count, _)| *count);
        Found {
            found: Vec::new(),
            short: Some(LookedAt { looked_at: 0, of }),
        }
    }

    /// Take the dead letters with these ids out of a topic's DLQ in one pass,
    /// and put them back in line or discard them, in the order of `asked`.
    /// Answers the ones that were there.
    async fn settle_dlq_messages(
        &self,
        topic: &str,
        asked: &[String],
        settle: Settle,
        within: std::time::Duration,
    ) -> anyhow::Result<Found<String>> {
        let until = Instant::now() + within;
        let pass = self.begin_pass(topic, "DLQ message lookup", Some(until));
        let Some(pass) = pass.await? else {
            return Ok(self.not_begun(topic).await);
        };
        let Searched {
            mut found,
            mut held,
            all,
            short,
        } = pass.search(asked, until).await?;

        let mut settled = Vec::new();
        let mut failure = None;
        for id in asked {
            if failure.is_some() {
                break;
            }
            let Some(delivery) = found.remove(id) else {
                continue;
            };
            let done = match settle {
                Settle::Redrive => {
                    self.put_back(&pass.channel, topic, delivery, pass.is_fn_queue, &mut held)
                        .await
                }
                Settle::Discard => take_out(&delivery).await,
            };
            match done {
                Ok(()) => settled.push(id.clone()),
                Err(e) => failure = Some(e),
            }
        }

        for delivery in found.values() {
            held.back(delivery);
        }
        let left = all.saturating_sub(settled.len() as u64 + held.unconfirmed.len() as u64);
        self.dlq_counted(&pass.dlq_name, left);
        held.release(pass, left).await;
        match failure {
            None => Ok(Found {
                found: settled,
                short,
            }),
            Some(e) if settled.is_empty() => Err(e),
            Some(e) => Err(e.context(format!(
                "{} of {} were settled before this",
                settled.len(),
                asked.len()
            ))),
        }
    }

    /// The same for one, where there is room for a yes or a no only: that it
    /// was not found in time is an error.
    async fn settle_dlq_message(
        &self,
        topic: &str,
        message_id: &str,
        settle: Settle,
    ) -> anyhow::Result<bool> {
        let asked = [message_id.to_string()];
        let settled = self.settle_dlq_messages(topic, &asked, settle, LOOK);
        let Found { found, short } = settled.await?;
        if let (true, Some(LookedAt { looked_at, of })) = (found.is_empty(), short) {
            anyhow::bail!(
                "looked at {looked_at} of about {of} dead letters and didn't find it yet: \
                 it may still be there"
            );
        }
        Ok(!found.is_empty())
    }

    /// Send a dead letter back in line and, once the broker has it there, take
    /// it out of its DLQ. An error says which of the two is true: it stays
    /// where it was, or nobody knows yet. Then it waits outside the DLQ for
    /// the broker's word, which settles it: neither lost nor there twice.
    async fn put_back(
        &self,
        channel: &Channel,
        topic: &str,
        delivery: Delivery,
        is_fn_queue: bool,
        held: &mut Held,
    ) -> anyhow::Result<()> {
        // It says so to whoever published once. What is sent now would only
        // wait with the rest, and go when nobody expects it any more.
        if self.connection.status().blocked() {
            held.back(&delivery);
            anyhow::bail!("RabbitMQ takes no messages now: it is low on memory or disk");
        }
        let tag = delivery.delivery_tag;
        let (answer, mut answered) = oneshot::channel();
        let publisher = Arc::clone(&self.publisher);
        let line = Arc::clone(&self.channel);
        let topic = topic.to_string();
        // Its channel stays open for as long as the dead letter is not settled.
        let dlq = channel.clone();
        tokio::spawn(async move {
            let done =
                republish_dead_letter(&line, &publisher, &topic, &delivery, is_fn_queue).await;
            if let Err((delivery, done)) = answer.send((delivery, done)) {
                settle_late(&topic, &delivery, done).await;
            }
            drop(dlq);
        });
        let answer = match tokio::time::timeout(CONFIRM_DEADLINE, &mut answered).await {
            Ok(answer) => answer.ok(),
            Err(_) => {
                answered.close();
                // It may have come in the last moment.
                answered.try_recv().ok()
            }
        };
        match answer {
            Some((delivery, Ok(()))) => take_out(&delivery).await,
            Some((delivery, Err(e))) => {
                held.back(&delivery);
                Err(e)
            }
            None => {
                held.unconfirmed.push(tag);
                anyhow::bail!("the broker didn't confirm; it may still go back")
            }
        }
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
            dlq_turns: std::sync::Mutex::default(),
            dlq_counts: std::sync::Mutex::default(),
        })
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

/// The broker has no queue with the name of the DLQ.
#[derive(Debug)]
struct NoSuchQueue;

impl std::fmt::Display for NoSuchQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("there is no such queue")
    }
}

impl std::error::Error for NoSuchQueue {}

/// A turn at a DLQ. What it takes out nobody else sees or counts until it is
/// handed back, so passes over one DLQ take turns
/// ([`RabbitMQAdapter::dlq_turns`]).
struct Pass {
    dlq_name: String,
    is_fn_queue: bool,
    channel: Channel,
    /// How many there were when it began.
    here: u64,
    turn: OwnedRwLockWriteGuard<()>,
}

/// What a pass found, holds, and knows of its DLQ.
struct Searched {
    /// The ones asked for, by their ids.
    found: HashMap<String, Delivery>,
    held: Held,
    /// How many there are: held, found and not looked at.
    all: u64,
    /// How far it came, when the time was over before it had them all.
    short: Option<LookedAt>,
}

impl Pass {
    /// Gives at most `most`, and none after `until`.
    fn taker(&self, most: u64, until: Option<Instant>) -> Taker {
        let (channel, dlq_name) = (self.channel.clone(), self.dlq_name.clone());
        Taker::new(channel, dlq_name, self.here, most, until)
    }

    /// Looks for the ones with these ids, until it has them all, there is no
    /// more, or the time is over.
    ///
    /// The broker gives a queue's messages from its head, and a message handed
    /// back goes to its old place there. So the ones that are not asked for
    /// are held until the pass is over: handed back one by one, the same one
    /// would come again and again. Of those only the tags stay in memory.
    async fn search(&self, asked: &[String], until: Instant) -> anyhow::Result<Searched> {
        let search = async {
            let mut wanted: HashSet<&str> = asked.iter().map(String::as_str).collect();
            let mut found = HashMap::new();
            let mut held = Held::default();
            let mut taker = self.taker(u64::MAX, Some(until));
            while !wanted.is_empty() {
                let Some(delivery) = taker.next().await? else {
                    break;
                };
                match dead_letter_id(&delivery, self.is_fn_queue) {
                    Some(id) if wanted.remove(id.as_str()) => {
                        found.insert(id, delivery);
                    }
                    _ => held.back(&delivery),
                }
            }
            let rest = taker.stop().await?;
            rest.taken.iter().for_each(|delivery| held.back(delivery));
            let all = rest.given + rest.beyond.unwrap_or(0);
            let short = rest.beyond.filter(|_| !wanted.is_empty());
            lapin::Result::Ok(Searched {
                found,
                held,
                all,
                short: short.map(|_| LookedAt {
                    looked_at: rest.given,
                    of: all,
                }),
            })
        };
        // The broker client has no deadline of its own.
        tokio::time::timeout_at(until + BROKER_DEADLINE, search)
            .await
            .map_err(|_| anyhow::anyhow!("RabbitMQ didn't answer in time"))?
            .map_err(|e| anyhow::anyhow!("Failed to get message from DLQ: {}", e))
    }
}

/// What a pass does to the dead letters it was asked for.
#[derive(Debug, Clone, Copy)]
enum Settle {
    Redrive,
    Discard,
}

/// The id `dlq_peek` shows a dead letter by: a function queue's is in its AMQP
/// properties (or the body's hash), a topic's in the job its body wraps.
fn dead_letter_id(delivery: &Delivery, is_fn_queue: bool) -> Option<String> {
    if is_fn_queue {
        return Some(delivery_stable_id(delivery));
    }
    let payload: Value = serde_json::from_slice(&delivery.data).ok()?;
    Some(payload.get("job")?.get("id")?.as_str()?.to_string())
}

async fn take_out(delivery: &Delivery) -> anyhow::Result<()> {
    delivery
        .ack(BasicAckOptions { multiple: false })
        .await
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("Failed to ack target message: {}", e))
}

/// The broker's word on a dead letter came after its pass was over.
async fn settle_late(topic: &str, delivery: &Delivery, done: anyhow::Result<()>) {
    let settled = match &done {
        Ok(()) => take_out(delivery).await,
        Err(_) => delivery
            .nack(BasicNackOptions {
                requeue: true,
                multiple: false,
            })
            .await
            .map(|_| ())
            .map_err(anyhow::Error::from),
    };
    match (done, settled) {
        (Ok(()), Ok(())) => {
            tracing::info!(topic = %topic, "A dead letter went back in line after its deadline")
        }
        (Err(e), Ok(())) => {
            tracing::warn!(topic = %topic, error = ?e, "A dead letter did not go back in line")
        }
        // Its channel is gone, and the broker has it in the DLQ again.
        (_, Err(e)) => {
            tracing::warn!(topic = %topic, error = ?e, "A dead letter was not settled")
        }
    }
}

/// A dead letter as this adapter answers it: the fields the engine's
/// `DlqMessage` struct carries, as a JSON object.
fn dead_letter(delivery: &Delivery, is_fn_queue: bool) -> Value {
    let raw_data = &delivery.data;
    let payload: Value = serde_json::from_slice(raw_data).unwrap_or(Value::Null);

    if is_fn_queue {
        // Function queue DLQ: stable ID from AMQP properties or body hash
        let id = delivery_stable_id(delivery);

        let function_id = delivery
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
            "failed_at": gave_up_at(delivery),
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

        let sent_at = payload
            .get("job")
            .and_then(|j| j.get("created_at"))
            .and_then(|v| v.as_u64());

        serde_json::json!({
            "id": id,
            "payload": job_payload,
            "error": error,
            "failed_at": failed_at,
            "retries": retries,
            "size_bytes": raw_data.len() as u64,
            "sent_at": sent_at,
        })
    }
}

/// The oldest first: a quorum queue doesn't take back what was looked at in
/// the order it had.
fn in_order_of_giving_up(dead: &mut [Value]) {
    dead.sort_by_key(|dead| dead["failed_at"].as_u64());
}

/// The headers the broker writes on a message each time it dead-letters it.
const BROKER_DEATHS: [&str; 3] = ["x-death", "x-first-death-", "x-last-death-"];

/// Publish a dead letter to its queue again, its attempts counted anew, and
/// wait until the broker has it.
async fn republish_dead_letter(
    channel: &Channel,
    publisher: &Publisher,
    topic: &str,
    delivery: &Delivery,
    is_fn_queue: bool,
) -> anyhow::Result<()> {
    if !is_fn_queue {
        // Topic queue: parse job, reset attempts, republish via Publisher
        let dlq_payload: Value = serde_json::from_slice(&delivery.data)
            .map_err(|e| anyhow::anyhow!("Failed to parse DLQ message: {}", e))?;
        let job = dlq_payload
            .get("job")
            .ok_or_else(|| anyhow::anyhow!("DLQ message missing 'job' field"))?;
        let mut job: Job = serde_json::from_value(job.clone())
            .map_err(|e| anyhow::anyhow!("Failed to parse job: {}", e))?;
        job.attempts_made = 0;
        return publisher
            .publish(topic, &job)
            .await
            .map_err(|e| anyhow::anyhow!("Failed to republish message: {}", e));
    }

    // Function queue: republish raw data to the function queue exchange,
    // with its headers, its id and a fresh attempt counter.
    let queue_name = topic.strip_prefix("__fn_queue::").unwrap_or(topic);
    let mut headers = lapin::types::FieldTable::default();
    if let Some(had) = delivery.properties.headers() {
        // Not the broker's own on how it gave up: it would keep the first time.
        for (name, value) in had.inner() {
            if !BROKER_DEATHS.iter().any(|of| name.as_str().starts_with(of)) {
                headers.insert(name.clone(), value.clone());
            }
        }
    }
    headers.insert("x-attempt".into(), lapin::types::AMQPValue::LongUInt(0));
    let mut properties = lapin::BasicProperties::default()
        .with_content_type("application/json".into())
        .with_delivery_mode(2)
        .with_headers(headers);
    if let Some(message_id) = delivery.properties.message_id() {
        properties = properties.with_message_id(message_id.clone());
    }
    let confirmation = channel
        .basic_publish(
            &FnQueueNames::new(queue_name).exchange(),
            queue_name,
            BasicPublishOptions::default(),
            &delivery.data,
            properties,
        )
        .await
        .map_err(|e| anyhow::anyhow!("Failed to republish to function queue: {}", e))?
        .await
        .map_err(|e| anyhow::anyhow!("Failed to confirm republish: {}", e))?;
    // The dead letter goes only when the broker has the other one.
    if !confirmation.is_ack() {
        anyhow::bail!("RabbitMQ did not take the message back in line");
    }
    Ok(())
}

/// The messages a pass took out of a DLQ and has not settled, by their tags.
#[derive(Default)]
struct Held {
    /// They go back to the DLQ when the pass is over.
    back: Vec<u64>,
    /// They stay out until the broker says whether they are back in line.
    unconfirmed: Vec<u64>,
}

impl Held {
    fn back(&mut self, delivery: &Delivery) {
        self.back.push(delivery.delivery_tag);
    }

    /// The tags to hand back, each with whether all before it go with it: all
    /// in one, but for the ones after an unconfirmed one, which would go too.
    fn hand_backs(mut self) -> Vec<(u64, bool)> {
        self.back.sort_unstable();
        let first_out = self.unconfirmed.iter().min().copied().unwrap_or(u64::MAX);
        let together = self.back.partition_point(|tag| *tag < first_out);
        let one = self.back[..together].last().map(|tag| (*tag, true));
        let others = self.back[together..].iter().map(|tag| (*tag, false));
        one.into_iter().chain(others).collect()
    }

    /// Hand them back, and end the pass when the broker counts `left` in the
    /// DLQ: until it does it neither counts nor gives what is missing, so the
    /// next pass would say of a message that it is not there. That can take a
    /// busy broker seconds, which the answer of this pass does not wait for.
    /// If handing back fails the channel is gone, and the broker takes them
    /// back by itself.
    async fn release(self, pass: Pass, left: u64) {
        let hand_backs = self.hand_backs();
        if hand_backs.is_empty() {
            return;
        }
        for (tag, multiple) in hand_backs {
            let options = BasicNackOptions {
                requeue: true,
                multiple,
            };
            if pass.channel.basic_nack(tag, options).await.is_err() {
                return;
            }
        }
        let back = tokio::spawn(async move {
            let mut most = 0;
            let mut since = Instant::now();
            let mut pause = std::time::Duration::from_millis(10);
            while since.elapsed() < HAND_BACK_DEADLINE {
                let count = messages_in(&pass.channel, &pass.dlq_name);
                match tokio::time::timeout(HAND_BACK_DEADLINE, count).await {
                    Ok(Ok(count)) if count < left => {
                        if count > most {
                            most = count;
                            since = Instant::now();
                        }
                    }
                    _ => break,
                }
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(std::time::Duration::from_millis(100));
            }
            drop(pass.turn);
        });
        let _ = tokio::time::timeout(HAND_BACK_WAIT, back).await;
    }
}

/// When a function queue's message gave up, epoch seconds: the broker writes
/// the time of each dead-lettering in its headers. 0 when it doesn't say.
fn gave_up_at(delivery: &Delivery) -> u64 {
    use lapin::types::AMQPValue;
    let headers = delivery.properties.headers().as_ref();
    let Some(AMQPValue::FieldArray(deaths)) = headers.and_then(|h| h.inner().get("x-death")) else {
        return 0;
    };
    deaths
        .as_slice()
        .iter()
        .filter_map(|death| match death {
            AMQPValue::FieldTable(death) => match death.inner().get("time") {
                Some(AMQPValue::Timestamp(at)) => Some(*at),
                _ => None,
            },
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// The broker answered that there is no such queue.
fn is_not_found(error: &lapin::Error) -> bool {
    matches!(error.kind(), lapin::ErrorKind::ProtocolError(e) if e.get_id() == 404)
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
        let pass = self.begin_pass(topic, "DLQ redrive", None).await?;
        let pass = pass.ok_or_else(|| anyhow::anyhow!("no turn at the DLQ"))?;
        let mut went: HashSet<String> = HashSet::new();
        let mut count: u64 = 0;
        let mut held = Held::default();
        let mut failure = None;
        let failed_to_get = |e| anyhow::anyhow!("Failed to get message from DLQ: {}", e);

        let mut taker = pass.taker(u64::MAX, None);
        loop {
            let message = match taker.next().await {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(e) => {
                    failure = Some(failed_to_get(e));
                    break;
                }
            };
            let id = dead_letter_id(&message, pass.is_fn_queue);
            // It went back and gave up again while the others went: it had its
            // turn, or this would never end. Two may have one id where
            // it is made of what they hold, so not before all had theirs.
            if count >= pass.here && id.as_ref().is_some_and(|id| went.contains(id)) {
                held.back(&message);
                break;
            }
            match self
                .put_back(&pass.channel, topic, message, pass.is_fn_queue, &mut held)
                .await
            {
                Ok(()) => {
                    count += 1;
                    went.extend(id);
                }
                Err(e) => {
                    tracing::error!(error = ?e, "Failed to republish DLQ message");
                    failure = Some(e);
                    break;
                }
            }
        }

        let left = match taker.stop().await {
            Ok(rest) => {
                rest.taken.iter().for_each(|delivery| held.back(delivery));
                let all = rest.given + rest.beyond.unwrap_or(0);
                all.saturating_sub(count + held.unconfirmed.len() as u64)
            }
            Err(e) => {
                failure.get_or_insert_with(|| failed_to_get(e));
                pass.here.saturating_sub(count)
            }
        };
        self.dlq_counted(&pass.dlq_name, left);
        held.release(pass, left).await;
        match failure {
            None => Ok(count),
            Some(e) if count == 0 => Err(e),
            Some(e) => Err(e.context(format!("{count} went back before this"))),
        }
    }

    async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        self.settle_dlq_message(topic, message_id, Settle::Redrive)
            .await
    }

    async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
        self.settle_dlq_message(topic, message_id, Settle::Discard)
            .await
    }

    async fn redrive_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        within: std::time::Duration,
    ) -> anyhow::Result<Found<String>> {
        self.settle_dlq_messages(topic, message_ids, Settle::Redrive, within)
            .await
    }

    async fn discard_dlq_messages(
        &self,
        topic: &str,
        message_ids: &[String],
        within: std::time::Duration,
    ) -> anyhow::Result<Found<String>> {
        self.settle_dlq_messages(topic, message_ids, Settle::Discard, within)
            .await
    }

    async fn dlq_find(
        &self,
        topic: &str,
        message_ids: &[String],
        within: std::time::Duration,
    ) -> anyhow::Result<Found<Value>> {
        let until = Instant::now() + within;
        let pass = self.begin_pass(topic, "DLQ message lookup", Some(until));
        let pass = match pass.await {
            Ok(Some(pass)) => pass,
            Ok(None) => return Ok(self.not_begun(topic).await),
            Err(e) if e.downcast_ref::<NoSuchQueue>().is_some() => return Ok(Vec::new().into()),
            Err(e) => return Err(e),
        };
        let mut searched = pass.search(message_ids, until).await?;
        let mut found: Vec<Delivery> = searched.found.into_values().collect();
        found.sort_by_key(|delivery| delivery.delivery_tag);
        let mut messages = Vec::new();
        for delivery in &found {
            messages.push(dead_letter(delivery, pass.is_fn_queue));
            searched.held.back(delivery);
        }
        self.dlq_counted(&pass.dlq_name, searched.all);
        searched.held.release(pass, searched.all).await;
        in_order_of_giving_up(&mut messages);
        Ok(Found {
            found: messages,
            short: searched.short,
        })
    }

    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
        // Function queues use FnQueueNames (e.g., __fn_queue::orders -> ::dlq.queue),
        // while topic-based queues use RabbitNames (e.g., user.created -> .dlq).
        let (dlq_name, _is_fn_queue) = self.resolve_dlq_name_for_topic(topic).await;
        match self.dlq_depth(&dlq_name).await? {
            Some((_, Counted::Never)) => {
                anyhow::bail!("the dead letters are being gone through and can't be counted now")
            }
            Some((count, _)) => Ok(count),
            None => anyhow::bail!("Failed to get DLQ info: RabbitMQ has no queue '{dlq_name}'"),
        }
    }

    /// Merges the engine's separate `dlq_messages`/`dlq_peek` methods (see
    /// the module doc) into this trait's single paginated shape.
    async fn dlq_peek(&self, topic: &str, offset: u64, limit: u64) -> anyhow::Result<Vec<Value>> {
        let pass = match self.begin_pass(topic, "DLQ browse", None).await {
            Ok(Some(pass)) => pass,
            Ok(None) => anyhow::bail!("no turn at the DLQ"),
            Err(e) if e.downcast_ref::<NoSuchQueue>().is_some() => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let mut results = Vec::new();
        let mut held = Held::default();
        let mut looked_at = 0;
        let failed_to_get = |e| anyhow::anyhow!("Failed to get message from DLQ: {}", e);

        let mut taker = pass.taker(offset.saturating_add(limit), None);
        while let Some(delivery) = taker.next().await.map_err(failed_to_get)? {
            if looked_at >= offset {
                results.push(dead_letter(&delivery, pass.is_fn_queue));
            }
            looked_at += 1;
            held.back(&delivery);
        }
        let rest = taker.stop().await.map_err(failed_to_get)?;
        rest.taken.iter().for_each(|delivery| held.back(delivery));

        // All back to the DLQ (peek, not consume)
        let all = rest.given + rest.beyond.unwrap_or(0);
        self.dlq_counted(&pass.dlq_name, all);
        held.release(pass, all).await;
        in_order_of_giving_up(&mut results);
        Ok(results)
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
    /// Inherits one engine quirk verbatim: the "main queue depth" is looked
    /// up via `RabbitNames::new(topic).queue()` (`iii.{topic}.queue`), a
    /// queue name that topic-fanout subscriptions never actually declare
    /// (`subscribe` declares per-subscription queues via
    /// `RabbitNames::subscriber_queue`, never the bare `.queue()` name) -- so
    /// for topic-based (non-`__fn_queue::`) topics this always resolves to
    /// depth `0` in both the engine and this port.
    async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
        let is_configured_function_queue =
            self.function_queue_configs.read().await.contains_key(topic);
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

        let depth = self.passive_queue_count(&queue_name).await?.unwrap_or(0);
        let (dlq_depth, dlq_counted) = self
            .dlq_depth(&dlq_name)
            .await?
            .unwrap_or((0, Counted::Now));

        Ok(TopicStats {
            depth,
            dlq_depth,
            delivered: 0,
            failed: 0,
            dlq_counted,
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
                let queue = FnQueueNames::new(&queue_name).queue();
                let depth = self.passive_queue_count(&queue).await?;
                entry.insert(depth.unwrap_or(0));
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
        // Shutdown is process exit: abandon in-flight deliveries mid-
        // invocation ON PURPOSE — they are unacked, so the broker redelivers
        // them (at-least-once). Draining here could hang exit behind one
        // blocked invocation. Contrast `unsubscribe`, where the process
        // keeps running and the drain preserves acks.
        for (_, task) in subs {
            task.abort();
            let _ = task.await;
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
    fn what_a_pass_held_goes_back_in_one_but_for_the_unconfirmed() {
        let hand_backs = |back: &[u64], unconfirmed: &[u64]| {
            Held {
                back: back.to_vec(),
                unconfirmed: unconfirmed.to_vec(),
            }
            .hand_backs()
        };
        assert_eq!(hand_backs(&[], &[]), []);
        assert_eq!(hand_backs(&[], &[1]), []);
        assert_eq!(hand_backs(&[3, 1, 2], &[]), [(3, true)]);
        assert_eq!(
            hand_backs(&[5, 1, 2, 4], &[3]),
            [(2, true), (4, false), (5, false)]
        );
        assert_eq!(hand_backs(&[2, 3], &[1]), [(2, false), (3, false)]);
    }

    #[test]
    fn bare_function_queue_name_resolves_to_function_dlq() {
        assert_eq!(
            RabbitMQAdapter::resolve_dlq_name("tax-returns", true),
            ("iii.__fn_queue::tax-returns::dlq.queue".to_string(), true,)
        );
    }
}

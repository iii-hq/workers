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
    cmp::Reverse,
    collections::{HashMap, HashSet},
    pin::pin,
    str::FromStr,
    sync::{
        Arc, Mutex as StdMutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use anyhow::Context;
use async_trait::async_trait;
use futures::future::select;
use iii_sdk::fx::{Connect, Delete, Fx};
use lapin::{Channel, Connection, ConnectionProperties, message::Delivery, options::*};
use serde_json::Value;
use tokio::{
    sync::{Mutex, OnceCell, OwnedMutexGuard, OwnedRwLockWriteGuard, RwLock, oneshot, watch},
    task::JoinHandle,
    time::Instant,
};
use uuid::Uuid;

use crate::adapter::{
    Found, FunctionQueueConfig, LOOK, LookedAt, QueueAdapter, QueueMessage, SharedQueues, Stage,
    TopicInfo,
};
use crate::config::broker_address;
use crate::fx::{Jobs, RabbitMq};
use crate::store::{Counted, TopicStats};
use crate::subscriber_config::SubscriberQueueConfig;
use crate::subscribers::{Invoker, Subscriber};
use crate::tries::now_ms;

use super::look::{Leaves, Way, counts_nacks, is_quorum, messages_in, write_again};
use super::naming::{FnQueueNames, RabbitNames};
use super::publisher::{AckOrErr, Publisher};
use super::retry::RetryHandler;
use super::taker::{Rest, Taker};
use super::topology::TopologyManager;
use super::types::{Job, QueueMode, RabbitMQConfig, priority_from_data};
use super::worker::Worker;
use crate::runtime::RECONNECT_CONNECT_TIMEOUT;

/// How long a stop waits for the consumers of a named queue to end, all of them
/// together: a broker needs milliseconds, and `queue::define` waits for this
/// under the runtime's apply lock.
const CONSUMER_STOP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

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
    /// Carries every other channel but the two below, see [`OpsConnection`].
    /// Opened on first use, so boot and reconnect need one connection only.
    ops: Mutex<Option<OpsConnection>>,
    /// Carries the looks at dead letters. Low on memory or disk the broker
    /// reads nothing more from a connection that sent it a message, and a look
    /// can have to: nobody else waits with it then.
    looks: Mutex<Option<OpsConnection>>,
    /// Only asks whether the broker takes messages now, for the same reason.
    asks: Mutex<Option<OpsConnection>>,
    publisher: Arc<Publisher>,
    retry_handler: Arc<RetryHandler>,
    topology: Arc<TopologyManager>,
    channel: Arc<Channel>,
    subscriptions: Arc<RwLock<HashMap<(String, String), SubscriptionInfo>>>,
    invoker: Arc<dyn Invoker>,
    config: RabbitMQConfig,
    delivery_map: Deliveries,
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
    /// Which DLQs are quorum queues.
    dlq_quorum: std::sync::Mutex<HashMap<String, bool>>,
    /// Whether the broker counts a nack as a return.
    counts_nacks: OnceCell<bool>,
    /// The DLQs that took nothing back from a look.
    refusals: Arc<Refusals>,
    /// How long `shutdown` lets in-flight topic jobs finish.
    shutdown_drain: std::time::Duration,
}

/// How long a dead letter that was sent back in line waits for the broker to
/// confirm that it has it. It does so in milliseconds, or, while it is low on
/// memory or disk, not at all.
const CONFIRM_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long the answer of a pass waits until the broker counts what it handed
/// back. The next pass waits longer: see [`RabbitMQAdapter::end_pass`].
const HAND_BACK_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// How long the channel of a pass stays open after it.
const LINGER: std::time::Duration = std::time::Duration::from_secs(1);

/// How long the broker has to take what a pass settles.
const SETTLE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

/// How long the broker has for the rest, before the next one gets the turn.
const TURN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(60);

/// How often whoever waits for a turn sees whether it can come.
const TURN_CHECK: std::time::Duration = std::time::Duration::from_millis(100);

/// How long a page may take: whoever asks waits 30 s.
const PEEK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(25);

/// How long after its own time is over a search waits for the broker's answer.
const BROKER_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

/// How long nobody looks at a DLQ that took nothing back. Each try returns
/// some messages to it, and RabbitMQ deletes one that was returned 20 times.
const AFTER_REFUSAL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// The DLQs that refused what a look had to write to them again, and when: one
/// entry for each, the last time.
#[derive(Debug, Default)]
struct Refusals(std::sync::Mutex<HashMap<String, Instant>>);

impl Refusals {
    fn all(&self) -> std::sync::MutexGuard<'_, HashMap<String, Instant>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn note(&self, dlq_name: &str) {
        self.all().insert(dlq_name.to_string(), Instant::now());
    }

    fn forget(&self, dlq_name: &str) {
        self.all().remove(dlq_name);
    }

    /// Why nobody looks there now, if so.
    fn check(&self, dlq_name: &str) -> Result<(), TookNoneBack> {
        let since = self.all().get(dlq_name).map(Instant::elapsed);
        let again = since.map_or(std::time::Duration::ZERO, |since| {
            AFTER_REFUSAL.saturating_sub(since)
        });
        if again.is_zero() {
            return Ok(());
        }
        Err(TookNoneBack {
            dlq_name: dlq_name.to_string(),
            again,
        })
    }
}

/// A DLQ refuses what a look has to write to it again.
#[derive(Debug)]
struct TookNoneBack {
    dlq_name: String,
    /// In so long somebody may look again.
    again: std::time::Duration,
}

// The native app knows it by "takes no messages back into" and "nobody looks for
// … min" (`why` in `native-ui/src/store.ts`).
impl std::fmt::Display for TookNoneBack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "RabbitMQ takes no messages back into '{}': it is full (`max-length` with \
             `reject-publish`), or its binding is gone. A look would count as a failed delivery \
             of what it reads, and RabbitMQ deletes a message with too many of them, so nobody \
             looks for {} min. To put all of them back in line still works",
            self.dlq_name,
            self.again.as_secs().div_ceil(60)
        )
    }
}

impl std::error::Error for TookNoneBack {}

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
            // Before the wait: a broker that never answers saw this too.
            .fx::<Connect<RabbitMq>>()
            .await
            .map_err(|e| connect_error(amqp_url, e))?;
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

    /// The broker reads nothing from it for now: it says so to who publishes
    /// while it is low on memory or disk.
    fn blocked(&self) -> bool {
        let status = self.connection.status();
        status.connected() && status.blocked()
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
    /// `None` until the runtime tells.
    stage: StdMutex<Option<Stage>>,
    operation: Arc<Mutex<()>>,
    settled: AtomicBool,
}

type Deliveries = Arc<RwLock<HashMap<u64, Arc<FunctionQueueDelivery>>>>;

/// A delivery that is not settled, and that nobody else settles while this is
/// held.
struct Unsettled {
    delivery: Arc<FunctionQueueDelivery>,
    _operation: OwnedMutexGuard<()>,
}

/// The delivery `id` of `queue`, after whoever has it in hand. `None`: the
/// queue has no such delivery, or it is settled.
async fn unsettled(deliveries: &Deliveries, queue: &str, id: u64) -> Option<Unsettled> {
    let of_queue = |delivery: &&Arc<FunctionQueueDelivery>| delivery.queue_name == queue;
    let found = deliveries.read().await.get(&id).filter(of_queue).cloned();
    let delivery = found?;
    let operation = delivery.operation.clone().lock_owned().await;
    if delivery.settled.load(Ordering::Acquire) {
        deliveries.write().await.remove(&id);
        return None;
    }
    Some(Unsettled {
        delivery,
        _operation: operation,
    })
}

struct FunctionConsumerHandle {
    queue_name: String,
    consumer_id: u64,
    consumer_tag: String,
    /// `true` ends the task: it cancels its consumer and gives back what nobody
    /// took.
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

struct SubscriptionInfo {
    consumer_tag: String,
    cancel: oneshot::Sender<()>,
    task_handle: JoinHandle<()>,
}

impl RabbitMQAdapter {
    /// The messages of a named queue that this worker took and that wait while
    /// nobody runs the function of one of them: the broker counts them no more.
    /// Any other one it took is on its way.
    async fn held_here(&self, queue: &str) -> u64 {
        let queue = queue.strip_prefix("__fn_queue::").unwrap_or(queue);
        let deliveries = self.delivery_map.read().await;
        let stages: Vec<_> = deliveries
            .values()
            .filter(|delivery| delivery.queue_name == queue)
            .filter_map(|delivery| {
                *delivery
                    .stage
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            })
            .filter(|stage| *stage != Stage::Runs)
            .collect();
        match stages.contains(&Stage::Held) {
            true => stages.len() as u64,
            false => 0,
        }
    }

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

    /// The ids of a topic's subscribers here.
    async fn subscribers_of(&self, topic: &str) -> Vec<String> {
        let subscriptions = self.subscriptions.read().await;
        let ours = subscriptions.keys().filter(|(t, _)| t == topic);
        let mut ids: Vec<String> = ours.map(|(_, id)| id.clone()).collect();
        ids.sort();
        ids
    }

    /// Every DLQ a name covers. A topic's failed jobs are dead-lettered per
    /// subscription (`RetryHandler`), so a topic with subscribers covers each
    /// subscription's DLQ; the bare `iii.<topic>.dlq` is only the answer for a
    /// topic with none here.
    async fn dlq_targets(&self, topic: &str) -> Vec<Target> {
        let (dlq_name, is_fn_queue) = self.resolve_dlq_name_for_topic(topic).await;
        // The broker's default exchange, which has them all by their names.
        let straight = |dlq_name: &str| Way {
            exchange: String::new(),
            key: dlq_name.to_string(),
        };
        let ids = match is_fn_queue {
            true => Vec::new(),
            false => self.subscribers_of(topic).await,
        };
        if ids.is_empty() {
            let queue_name = topic.strip_prefix("__fn_queue::").unwrap_or(topic);
            let way = match is_fn_queue {
                true => Way {
                    exchange: FnQueueNames::new(queue_name).dlq_exchange(),
                    key: queue_name.to_string(),
                },
                false => straight(&dlq_name),
            };
            return vec![Target {
                dlq_name,
                way,
                is_fn_queue,
                subscriber: None,
                one_of_many: false,
            }];
        }
        let names = RabbitNames::new(topic);
        let one_of_many = ids.len() > 1;
        ids.into_iter()
            .map(|id| Target {
                way: straight(&names.subscriber_dlq(&id)),
                dlq_name: names.subscriber_dlq(&id),
                is_fn_queue,
                subscriber: Some(id),
                one_of_many,
            })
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
        self.channel_on(&self.ops, operation).await
    }

    async fn channel_on(
        &self,
        connection: &Mutex<Option<OpsConnection>>,
        operation: &str,
    ) -> anyhow::Result<Channel> {
        self.ensure_connected()?;
        // One deadline for the wait on the lock, the connect and the channel
        // open, so a call queued behind a stalled connect fails in time too:
        // the broker client has no deadline of its own, and `queue::define`
        // waits on this under the runtime's apply lock.
        tokio::time::timeout(RECONNECT_CONNECT_TIMEOUT, async {
            let mut guard = connection.lock().await;
            let ops = match &mut *guard {
                Some(ops) if ops.usable() && !ops.blocked() => ops,
                slot => slot.insert(OpsConnection::connect(&self.config.amqp_url).await?),
            };
            ops.opened = ops.opened.saturating_add(1);
            let mut opened = ops
                .connection
                .create_channel()
                .await
                .fx::<Connect<RabbitMq>>();
            // A channel's id is free only once the broker says that it is
            // closed, and a busy one takes its time: calls one after the other
            // can have them all.
            if let Err(e) = &opened
                && matches!(e.kind(), lapin::ErrorKind::ChannelsLimitReached)
            {
                let ops = guard.insert(OpsConnection::connect(&self.config.amqp_url).await?);
                ops.opened = 1;
                opened = ops
                    .connection
                    .create_channel()
                    .await
                    .fx::<Connect<RabbitMq>>();
            }
            opened.map_err(|e| anyhow::anyhow!("Failed to create channel for {}: {}", operation, e))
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
                Some((count, at)) => (*count, Counted::At(Reverse(*at))),
                None => (0, Counted::Never),
            }));
        };
        let count = self.passive_queue_count(dlq_name).await?;
        if let Some(count) = count {
            self.dlq_counted(dlq_name, count);
        }
        Ok(count.map(|count| (count, Counted::Now)))
    }

    /// Whether a DLQ is a quorum queue. The broker is asked once for each: a
    /// queue doesn't change its type. One that was made again with another is
    /// found out by its messages ([`Taker::leave`]).
    async fn is_quorum_dlq(&self, dlq_name: &str) -> anyhow::Result<bool> {
        let known = |of: &Self| {
            let quorum = of.dlq_quorum.lock();
            let quorum = quorum.unwrap_or_else(PoisonError::into_inner);
            quorum.get(dlq_name).copied()
        };
        if let Some(quorum) = known(self) {
            return Ok(quorum);
        }
        let channel = self.operation_channel("queue type lookup").await?;
        let quorum = is_quorum(channel, dlq_name).await?;
        self.dlq_quorum
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(dlq_name.to_string(), quorum);
        Ok(quorum)
    }

    /// Whether the broker takes messages now. It is sent one that goes to no
    /// queue: it doesn't say so before, and then reads nothing more from the
    /// connection until it has memory and disk again.
    async fn takes_messages(&self, way: &Way) -> anyhow::Result<bool> {
        let blocked = async || self.asks.lock().await.as_ref().is_some_and(|c| c.blocked());
        if blocked().await {
            return Ok(false);
        }
        let ask = async {
            let channel = self.channel_on(&self.asks, "alarm lookup").await?;
            channel
                .confirm_select(ConfirmSelectOptions::default())
                .await
                .fx::<Connect<RabbitMq>>()?;
            let options = BasicPublishOptions::default();
            let properties = lapin::BasicProperties::default();
            let mut confirm = channel
                .basic_publish(&way.exchange, "iii.look", options, b"", properties)
                .await
                .fx::<Connect<RabbitMq>>()?;
            // What came with it in one packet the broker still takes, and
            // confirms, after it said that it takes no more.
            loop {
                let confirmed = tokio::select! {
                    answer = &mut confirm => answer.map(|_| true)?,
                    () = tokio::time::sleep(std::time::Duration::from_millis(20)) => false,
                };
                if blocked().await {
                    return Ok(false);
                }
                if confirmed {
                    return Ok(true);
                }
            }
        };
        let answer = tokio::time::timeout(CONFIRM_DEADLINE, ask).await;
        answer.unwrap_or(Ok(false))
    }

    /// How a DLQ takes back what a look leaves in it, and whether the look may
    /// write to it. Where it has to and can't, that is an error, before it
    /// takes any.
    async fn how_it_leaves(&self, target: &Target) -> anyhow::Result<(Leaves, bool)> {
        if !self.is_quorum_dlq(&target.dlq_name).await? {
            return Ok((Leaves::InPlace, true));
        }
        let takes = self.takes_messages(&target.way).await;
        let counts = match takes {
            Ok(false) => self.counts_nacks.get().copied(),
            // Trying it writes only to a queue of its own. Without an answer
            // they count: what is written again loses nothing either way.
            _ => Some(self.counts_nacks().await.unwrap_or(true)),
        };
        match (counts, takes) {
            (Some(false), takes) => Ok((Leaves::Returned, matches!(takes, Ok(true)))),
            (_, Ok(true)) => Ok((Leaves::Written, true)),
            (_, Ok(false)) => Err(takes_none()),
            (_, Err(e)) => Err(may_not_write(&target.way, e)),
        }
    }

    /// Whether a nack is a return on this broker. A user who may not have a
    /// queue of any name can't try it: then it may be one.
    async fn counts_nacks(&self) -> anyhow::Result<bool> {
        let counts = self.counts_nacks.get_or_try_init(|| async {
            let channel = self.channel_on(&self.asks, "delivery limit lookup").await?;
            let until = Instant::now() + CONFIRM_DEADLINE;
            match in_time(until, counts_nacks(&channel)).await? {
                Err(e) if is_refused(&e) => Ok(true),
                counts => anyhow::Ok(counts?),
            }
        });
        counts.await.copied()
    }

    /// Whether a look at this DLQ waits for the end of an alarm: only the ones
    /// at quorum queues write, and share a connection.
    fn looks_wait(&self, dlq_name: &str) -> bool {
        let quorum = self.dlq_quorum.lock();
        let quorum = quorum.unwrap_or_else(PoisonError::into_inner);
        if quorum.get(dlq_name) != Some(&true) {
            return false;
        }
        drop(quorum);
        // Taken, it is being made or a channel opens on it.
        let looks = self.looks.try_lock();
        looks.is_ok_and(|looks| looks.as_ref().is_some_and(OpsConnection::blocked))
    }

    /// A look didn't end in time, or not well: an alarm is why, when there is
    /// one.
    fn or_alarm(&self, dlq_name: &str, error: anyhow::Error) -> anyhow::Error {
        match self.looks_wait(dlq_name) {
            true => takes_none(),
            false => error,
        }
    }

    /// Waits for the turn at a DLQ; [`NoTurn`] when it didn't come in time.
    /// Whoever has it may be writing messages again as the broker stops taking
    /// any, and keeps it until that is over: then this says why at once.
    async fn wait_for_turn(
        &self,
        dlq_name: &str,
        until: Option<Instant>,
    ) -> anyhow::Result<OwnedRwLockWriteGuard<()>> {
        let mut turn = std::pin::pin!(self.dlq_turn(dlq_name).write_owned());
        loop {
            let next = Instant::now() + TURN_CHECK;
            let next = until.map_or(next, |until| until.min(next));
            if let Ok(turn) = tokio::time::timeout_at(next, &mut turn).await {
                return Ok(turn);
            }
            if self.looks_wait(dlq_name) {
                return Err(takes_none());
            }
            if until.is_some_and(|until| Instant::now() >= until) {
                return Err(NoTurn.into());
            }
        }
    }

    /// Waits for the turn at a DLQ, and begins a pass over it. Without `until`
    /// it waits as long as it takes, and all of them go back in line, also from
    /// a DLQ that takes none back: nothing is left there to write.
    async fn begin_pass(
        &self,
        target: Target,
        operation: &str,
        until: Option<Instant>,
    ) -> anyhow::Result<Pass> {
        let turn = self.wait_for_turn(&target.dlq_name, until).await?;
        if until.is_some() {
            self.refusals.check(&target.dlq_name)?;
        }
        let begin = self.open_pass(&target, operation);
        let taker = match until {
            None => begin.await?,
            Some(until) => in_time(until + BROKER_DEADLINE, begin).await??,
        };
        Ok(Pass {
            target,
            taker,
            turn,
            line: None,
        })
    }

    async fn open_pass(&self, target: &Target, operation: &str) -> anyhow::Result<Taker> {
        let dlq_name = target.dlq_name.as_str();
        let channel = self.operation_channel(operation).await?;
        let here = messages_in(&channel, dlq_name).await.map_err(|e| {
            let no_queue = is_not_found(&e).then_some(NoSuchQueue);
            let said = format!("Failed to get DLQ info: {e}");
            match no_queue {
                Some(no_queue) => anyhow::Error::new(no_queue).context(said),
                None => anyhow::anyhow!(said),
            }
        })?;
        self.dlq_counted(dlq_name, here);
        let (leaves, writes) = self.how_it_leaves(target).await?;
        // A connection of its own only where it can write.
        let connection = match leaves {
            Leaves::InPlace => &self.ops,
            Leaves::Returned | Leaves::Written => &self.looks,
        };
        let channel = self.channel_on(connection, operation).await?;
        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()?;
        let way = target.way.clone();
        let mut taker = Taker::new(channel, dlq_name.to_string(), way, here, leaves);
        if !writes {
            taker.never_writes();
        }
        Ok(taker)
    }

    /// Settles what a pass holds, and lets the next one begin once the broker
    /// counts `left` in the DLQ: until then it neither counts nor gives what is
    /// missing, so the next pass would say of a message that it is not there.
    /// That can take a busy broker seconds, which the answer of this pass does
    /// not wait for. After an error the channel is gone, and the broker takes
    /// everything back by itself, but for [`TookNoneBack`]: then all is settled.
    async fn end_pass(&self, pass: Pass, left: u64) -> anyhow::Result<()> {
        let Pass {
            target,
            mut taker,
            turn,
            line: _,
        } = pass;
        self.dlq_counted(&target.dlq_name, left);
        let settle = async {
            taker.take_the_returned().await?;
            taker.settle().await
        };
        in_time(Instant::now() + SETTLE_DEADLINE, settle)
            .await
            .flatten()
            .map_err(|e| self.or_alarm(&target.dlq_name, e))?;
        let refusals = Arc::clone(&self.refusals);
        let refused = match taker.refused() {
            true => {
                refusals.note(&target.dlq_name);
                refusals.check(&target.dlq_name)
            }
            false => Ok(()),
        };
        let (tell, back) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let done = async {
                taker.turn_round().await?;
                taker.until_counted(left).await?;
                anyhow::Ok(())
            };
            let done = in_time(Instant::now() + TURN_DEADLINE, done).await;
            if let Err(e) = done.flatten() {
                tracing::warn!(queue = %target.dlq_name, error = ?e, "A look at the dead letters did not end well");
            }
            if taker.refused() {
                refusals.note(&target.dlq_name);
            }
            drop(turn);
            let _ = tell.send(());
            // Acks go one by one when messages go back in line, and the ones
            // past 32 on their way wait in the channel. Nothing says when they
            // are through, as the broker doesn't count what is out.
            tokio::time::sleep(LINGER).await;
            drop(taker);
        });
        let _ = tokio::time::timeout(HAND_BACK_WAIT, back).await;
        Ok(refused?)
    }

    /// A search whose turn at the DLQ didn't come: it looked at none.
    fn not_begun(&self, dlq_name: &str) -> LookedAt {
        let counts = self
            .dlq_counts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        LookedAt {
            looked_at: 0,
            of: counts.get(dlq_name).map_or(0, |(count, _)| *count),
        }
    }

    /// Take the dead letters with these ids out of a name's DLQs, each in one
    /// pass, and put them back in line or discard them, in the order of
    /// `asked`. Answers the ones that were there.
    async fn settle_dlq_messages(
        &self,
        topic: &str,
        asked: &[String],
        settle: Settle,
        within: std::time::Duration,
    ) -> anyhow::Result<Found<String>> {
        let until = Instant::now() + within;
        let mut there: Found<String> = Vec::new().into();
        for target in self.dlq_targets(topic).await {
            let left: Vec<&String> = asked
                .iter()
                .filter(|id| !there.found.contains(id))
                .collect();
            if left.is_empty() {
                break;
            }
            let (settled, short, failure) =
                match self.settle_in(topic, target, &left, settle, until).await {
                    Ok(done) => done,
                    Err(e) => (Vec::new(), None, Some(e)),
                };
            there.found.extend(settled);
            there.short = further(there.short, short);
            match failure {
                None => {}
                Some(e) if there.found.is_empty() => return Err(e),
                Some(e) => {
                    return Err(e.context(format!(
                        "{} of {} were settled before this",
                        there.found.len(),
                        asked.len()
                    )));
                }
            }
        }
        Ok(there)
    }

    /// The same in one DLQ: the ones it settled, how far it came when it didn't
    /// find them all, and what went wrong.
    async fn settle_in(
        &self,
        topic: &str,
        target: Target,
        asked: &[&String],
        settle: Settle,
        until: Instant,
    ) -> anyhow::Result<(Vec<String>, Option<LookedAt>, Option<anyhow::Error>)> {
        let dlq_name = target.dlq_name.clone();
        let pass = self.begin_pass(target, "DLQ message lookup", Some(until));
        let mut pass = match pass.await {
            Ok(pass) => pass,
            Err(e) if e.is::<NoTurn>() => {
                return Ok((Vec::new(), Some(self.not_begun(&dlq_name)), None));
            }
            Err(e) => return Err(e),
        };
        let mut found = HashMap::new();
        let search = pass.search(asked, until, |_, _, id, delivery| {
            found.insert(id, delivery);
        });
        let search = search.await.map_err(|e| self.or_alarm(&dlq_name, e));
        let Searched { rest, short } = search?;

        let mut settled = Vec::new();
        let mut failure = None;
        for id in asked {
            if failure.is_some() {
                break;
            }
            let Some(delivery) = found.remove(id.as_str()) else {
                continue;
            };
            match settle {
                Settle::Redrive => failure = self.put_back(&mut pass, topic, delivery).await.err(),
                Settle::Discard => pass.taker.held.out(delivery.delivery_tag),
            }
            if failure.is_none() {
                settled.push(id.to_string());
            }
        }
        for delivery in found.into_values() {
            pass.taker.leave(delivery);
        }
        let gone = settled.len() as u64 + pass.taker.held.unconfirmed_count();
        if let Err(e) = self.end_pass(pass, rest.all.saturating_sub(gone)).await {
            match settle {
                // The ones it found are settled, and it looked no further.
                _ if e.is::<TookNoneBack>() => {
                    let all = settled.len() == asked.len();
                    failure = failure.or((!all).then_some(e));
                }
                // What went back in line did, and is out of the DLQ.
                Settle::Redrive => {
                    tracing::warn!(topic = %topic, error = ?e, "A pass did not end well")
                }
                Settle::Discard => {
                    settled.clear();
                    failure = Some(e.context("Failed to ack target message"));
                }
            }
        }
        Ok((settled, short, failure))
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
        pass: &mut Pass,
        topic: &str,
        delivery: Delivery,
    ) -> anyhow::Result<()> {
        // It says so to whoever published once. What is sent now would only
        // wait with the rest, and go when nobody expects it any more.
        let asks = self.asks.lock().await.as_ref().is_some_and(|c| c.blocked());
        if asks || self.connection.status().blocked() {
            pass.taker.leave(delivery);
            anyhow::bail!("RabbitMQ takes no messages now: it is low on memory or disk");
        }
        // After one that failed the next has another: what the broker still
        // says on this one is not about it.
        let line = match pass.line.take() {
            Some(line) => line,
            None => match self.open_line().await {
                Ok(line) => line,
                Err(e) => {
                    pass.taker.leave(delivery);
                    return Err(e);
                }
            },
        };
        let tag = delivery.delivery_tag;
        let (answer, mut answered) = oneshot::channel();
        let (channel, publisher) = (Arc::clone(&line.channel), Arc::clone(&line.publisher));
        let topic = topic.to_string();
        let target = pass.target.clone();
        let leaves = pass.taker.leaves();
        // Its channel stays open for as long as the dead letter is not settled.
        let dlq = pass.taker.channel().clone();
        let refusals = Arc::clone(&self.refusals);
        tokio::spawn(async move {
            let done =
                republish_dead_letter(&channel, &publisher, &topic, &delivery, &target).await;
            if let Err((delivery, done)) = answer.send((delivery, done)) {
                settle_late(&dlq, &target, leaves, delivery, done, &refusals).await;
            }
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
            Some((delivery, Ok(()))) => {
                pass.line = Some(line);
                take_out(&delivery).await
            }
            Some((delivery, Err(e))) => {
                pass.taker.leave(delivery);
                Err(e)
            }
            None => {
                pass.taker.held.unconfirmed(tag);
                anyhow::bail!("the broker didn't confirm; it may still go back")
            }
        }
    }

    /// Not on the connection of the consumers, which would be made again when
    /// the way to the line is gone, nor on the one of the looks, where it would
    /// wait with them for the end of an alarm.
    async fn open_line(&self) -> anyhow::Result<Line> {
        let channel = Arc::new(self.channel_on(&self.asks, "redrive").await?);
        let confirms = channel
            .confirm_select(ConfirmSelectOptions::default())
            .fx::<Connect<RabbitMq>>();
        in_time(Instant::now() + CONFIRM_DEADLINE, confirms).await??;
        let publisher = Arc::new(Publisher::new(Arc::clone(&channel)));
        Ok(Line { channel, publisher })
    }

    /// Puts back all that is in one DLQ. How many went, and what stopped it.
    async fn redrive_all_in(&self, topic: &str, target: Target) -> (u64, Option<anyhow::Error>) {
        let mut pass = match self.begin_pass(target, "DLQ redrive", None).await {
            Ok(pass) => pass,
            Err(e) => return (0, Some(e)),
        };
        let here = pass.taker.here();
        let mut went: HashSet<String> = HashSet::new();
        let mut count: u64 = 0;
        let mut failure = None;
        loop {
            let until = Instant::now() + SETTLE_DEADLINE;
            let next = in_time(until, pass.taker.next_letter()).await;
            let message = match next.flatten() {
                Ok(Some(message)) => message,
                Ok(None) => break,
                Err(e) => {
                    failure = Some(failed_to_get(e));
                    break;
                }
            };
            let id = dead_letter_id(&message, pass.target.is_fn_queue);
            // It went back and gave up again while the others went: it had its
            // turn, or this would never end. Two may have one id where
            // it is made of what they hold, so not before all had theirs.
            if count >= here && id.as_ref().is_some_and(|id| went.contains(id)) {
                pass.taker.leave(message);
                break;
            }
            if let Err(e) = self.put_back(&mut pass, topic, message).await {
                tracing::error!(error = ?e, "Failed to republish DLQ message");
                failure = Some(e);
                break;
            }
            count += 1;
            went.extend(id);
        }
        if failure.is_none() {
            // It is empty: whoever looks next sees whether it takes them now.
            self.refusals.forget(&pass.target.dlq_name);
        }
        let until = Instant::now() + SETTLE_DEADLINE;
        let rest = in_time(until, pass.taker.pause()).await;
        let ended = match rest.flatten() {
            Ok(rest) => {
                let gone = count + pass.taker.held.unconfirmed_count();
                self.end_pass(pass, rest.all.saturating_sub(gone)).await
            }
            Err(e) => {
                self.dlq_counted(&pass.target.dlq_name, here.saturating_sub(count));
                Err(failed_to_get(e))
            }
        };
        // One that came again and gave up again was left there. The others went.
        let ended = ended.err().filter(|e| !e.is::<TookNoneBack>());
        (count, failure.or(ended))
    }

    /// The first `upto` messages of one DLQ but for the first `offset`, left
    /// in place, in the order the broker has them.
    async fn peek_dlq(&self, target: Target, offset: u64, upto: u64) -> anyhow::Result<Vec<Value>> {
        let until = Instant::now() + PEEK_DEADLINE;
        let dlq_name = target.dlq_name.clone();
        let mut pass = match self.begin_pass(target, "DLQ browse", Some(until)).await {
            Ok(pass) => pass,
            Err(e) if e.downcast_ref::<NoSuchQueue>().is_some() => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        pass.taker.at_most(upto);
        let mut results = Vec::new();
        let Pass { target, taker, .. } = &mut pass;
        let look = async {
            let mut looked_at = 0;
            while let Some(delivery) = taker.next_letter().await? {
                if looked_at >= offset {
                    results.push(target.dead_letter(&delivery));
                }
                looked_at += 1;
                taker.leave(delivery);
            }
            taker.pause().await
        };
        let rest = in_time(until, look).await.flatten();
        let rest = rest.map_err(|e| self.or_alarm(&dlq_name, failed_to_get(e)))?;
        self.end_pass(pass, rest.all).await?;
        Ok(results)
    }

    /// How many dead letters a name has in all its DLQs, and when they were
    /// counted: the longest ago. `None` when the broker has none of the DLQs.
    async fn dlq_depth_of(&self, topic: &str) -> anyhow::Result<Option<(u64, Counted)>> {
        let mut all: Option<(u64, Counted)> = None;
        for target in self.dlq_targets(topic).await {
            let Some((count, counted)) = self.dlq_depth(&target.dlq_name).await? else {
                continue;
            };
            let (sum, oldest) = all.unwrap_or((0, Counted::Now));
            all = Some((sum + count, oldest.max(counted)));
        }
        Ok(all)
    }

    pub async fn new(config: RabbitMQConfig, invoker: Arc<dyn Invoker>) -> anyhow::Result<Self> {
        // One limit for the connect and what opens on it: the client has none of
        // its own, and a broker can stop at any step and leave it waiting.
        let url = config.amqp_url.clone();
        tokio::time::timeout(RECONNECT_CONNECT_TIMEOUT, Self::open(config, invoker))
            .await
            .map_err(|_| no_connection(&url))?
    }

    async fn open(config: RabbitMQConfig, invoker: Arc<dyn Invoker>) -> anyhow::Result<Self> {
        // Both `ring` and `aws-lc-rs` are compiled in, so rustls panics on the
        // first amqps:// connect unless a default is installed. Err means one
        // is already installed, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let connection = Arc::new(
            Connection::connect(&config.amqp_url, ConnectionProperties::default())
                .fx::<Connect<RabbitMq>>()
                .await
                .map_err(|e| connect_error(&config.amqp_url, e))?,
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
            .fx::<Connect<RabbitMq>>()
            .map_err(|e| anyhow::anyhow!("Failed to create RabbitMQ channel: {}", e))?;

        channel
            .confirm_select(ConfirmSelectOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()
            .map_err(|e| anyhow::anyhow!("Failed to enable RabbitMQ publisher confirms: {}", e))?;

        let effective_prefetch = match config.queue_mode {
            QueueMode::Fifo => 1,
            QueueMode::Standard => config.prefetch_count,
        };

        channel
            .basic_qos(effective_prefetch, BasicQosOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()
            .map_err(|e| anyhow::anyhow!("Failed to set QoS: {}", e))?;

        let channel = Arc::new(channel);
        let publisher = Arc::new(Publisher::new(Arc::clone(&channel)));
        let topology = Arc::new(TopologyManager::new(Arc::clone(&channel)));
        let retry_handler = Arc::new(RetryHandler::new(Arc::clone(&publisher)));

        Ok(Self {
            connection,
            lost,
            ops: Mutex::new(None),
            looks: Mutex::new(None),
            asks: Mutex::new(None),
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
            dlq_quorum: std::sync::Mutex::default(),
            counts_nacks: OnceCell::new(),
            refusals: Arc::default(),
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

/// The broker has no queue with the name of the DLQ.
#[derive(Debug)]
struct NoSuchQueue;

impl std::fmt::Display for NoSuchQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("there is no such queue")
    }
}

impl std::error::Error for NoSuchQueue {}

/// The turn at a DLQ didn't come in time: somebody else goes through it.
#[derive(Debug)]
struct NoTurn;

impl std::fmt::Display for NoTurn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the dead letters are being gone through: try again")
    }
}

impl std::error::Error for NoTurn {}

/// The broker did not answer the connect in time: names it without the user and
/// the password, in the log too.
fn no_connection(amqp_url: &str) -> anyhow::Error {
    let broker = broker_address(amqp_url);
    let error = anyhow::anyhow!(
        "Failed to connect to RabbitMQ at {broker}: no answer in {RECONNECT_CONNECT_TIMEOUT:?}"
    );
    tracing::error!("{error}");
    error
}

/// The client's error for a URL it cannot read quotes the whole URL.
fn connect_error(amqp_url: &str, error: lapin::Error) -> anyhow::Error {
    let address = broker_address(amqp_url);
    let text = error
        .to_string()
        .replace(&format!("'{amqp_url}'"), &format!("'{address}'"));
    anyhow::anyhow!("Failed to connect to RabbitMQ at {address}: {text}")
}

/// One of the DLQs a name covers.
#[derive(Debug, Clone)]
struct Target {
    dlq_name: String,
    /// How a message gets there.
    way: Way,
    is_fn_queue: bool,
    /// Whose it is, for a topic.
    subscriber: Option<String>,
    /// The topic has other subscribers here.
    one_of_many: bool,
}

/// What is between a job's id and its subscriber's.
const AT: char = '@';

impl Target {
    /// The id a dead letter is shown by. All subscribers of a topic get one job
    /// with one id, and it can give up at several: then it says at which.
    fn shown_id(&self, id: String) -> String {
        match &self.subscriber {
            Some(subscriber) if self.one_of_many => format!("{id}{AT}{subscriber}"),
            _ => id,
        }
    }

    /// The id a dead letter has here that is asked for by `asked`: a shown one,
    /// or a job's own, which means the first subscriber's that has it.
    fn id_of<'a>(&self, asked: &'a str) -> &'a str {
        let subscriber = self.subscriber.as_deref();
        let own = subscriber.and_then(|id| asked.strip_suffix(id)?.strip_suffix(AT));
        own.unwrap_or(asked)
    }

    /// A dead letter as this adapter answers it.
    fn dead_letter(&self, delivery: &Delivery) -> Value {
        let mut dead = dead_letter(delivery, self.is_fn_queue);
        if let Some(Value::String(id)) = dead.get_mut("id") {
            *id = self.shown_id(std::mem::take(id));
        }
        dead
    }
}

/// A turn at a DLQ. What it takes out nobody else sees or counts until it is
/// handed back, so passes over one DLQ take turns
/// ([`RabbitMQAdapter::dlq_turns`]).
struct Pass {
    target: Target,
    taker: Taker,
    turn: OwnedRwLockWriteGuard<()>,
    /// What it puts back goes through here, see [`RabbitMQAdapter::put_back`].
    line: Option<Line>,
}

/// A channel for the messages that one pass puts back, on which one at a time
/// is out. When no queue takes a message the broker returns it, and lapin
/// gives it to the next confirm that comes on the channel, whichever message
/// that confirms: with others on their way there, one that went nowhere would
/// pass for one that arrived, and be deleted.
struct Line {
    channel: Arc<Channel>,
    publisher: Arc<Publisher>,
}

/// What a search knows of its DLQ.
struct Searched {
    rest: Rest,
    /// How far it came, when the time was over before it had them all.
    short: Option<LookedAt>,
}

impl Pass {
    /// Looks for the ones with these ids, until it has them all, there is no
    /// more, or the time is over.
    ///
    /// The broker gives a queue's messages from its head, and a message handed
    /// back goes to its old place there. So the ones that are not asked for
    /// are held until the pass is over: handed back one by one, the same one
    /// would come again and again. Of those only the tags stay in memory.
    /// `found` gets each one with the id that was asked for, in the order of
    /// the queue, and settles it or leaves it.
    async fn search<T: AsRef<str>>(
        &mut self,
        asked: &[T],
        until: Instant,
        mut found: impl FnMut(&Target, &mut Taker, String, Delivery),
    ) -> anyhow::Result<Searched> {
        let Self { target, taker, .. } = self;
        let search = async {
            let ids = asked.iter().map(AsRef::as_ref);
            let mut wanted: HashMap<&str, &str> = ids.map(|id| (target.id_of(id), id)).collect();
            taker.until(until);
            while !wanted.is_empty() {
                let Some(delivery) = taker.next_letter().await? else {
                    break;
                };
                let id = dead_letter_id(&delivery, target.is_fn_queue);
                match id.and_then(|id| wanted.remove(id.as_str())) {
                    Some(asked) => found(target, taker, asked.to_string(), delivery),
                    None => taker.leave(delivery),
                }
            }
            let rest = taker.pause().await?;
            let short = !rest.whole && !wanted.is_empty();
            anyhow::Ok(Searched {
                rest,
                short: short.then_some(LookedAt {
                    looked_at: rest.given,
                    of: rest.all,
                }),
            })
        };
        in_time(until + BROKER_DEADLINE, search)
            .await?
            .map_err(failed_to_get)
    }
}

/// Waits for the broker, but not longer than `until`: its client has no
/// deadline of its own.
async fn in_time<T>(until: Instant, answer: impl Future<Output = T>) -> anyhow::Result<T> {
    let answer = tokio::time::timeout_at(until, answer).await;
    answer.map_err(|_| anyhow::anyhow!("RabbitMQ didn't answer in time"))
}

fn failed_to_get(e: anyhow::Error) -> anyhow::Error {
    anyhow::anyhow!("Failed to get message from DLQ: {e:#}")
}

/// How far a search came in two places.
fn further(one: Option<LookedAt>, other: Option<LookedAt>) -> Option<LookedAt> {
    match (one, other) {
        (Some(one), Some(other)) => Some(LookedAt {
            looked_at: one.looked_at + other.looked_at,
            of: one.of + other.of,
        }),
        (one, other) => one.or(other),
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
        .fx::<Connect<RabbitMq>>()
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("Failed to ack target message: {}", e))
}

/// The broker's word on a dead letter came after its pass was over.
async fn settle_late(
    dlq: &Channel,
    target: &Target,
    leaves: Leaves,
    delivery: Delivery,
    done: anyhow::Result<()>,
    refusals: &Refusals,
) {
    let dlq_name = target.dlq_name.as_str();
    let hand_back = async |delivery: &Delivery| {
        let requeue = true;
        let multiple = false;
        delivery
            .nack(BasicNackOptions { requeue, multiple })
            .await
            .fx::<Connect<RabbitMq>>()
            // Past the delivery limit of the queue, the broker deletes it.
            .fx::<Delete<Jobs>>()
            .map(|_| ())
            .map_err(anyhow::Error::from)
    };
    let settled = match (&done, leaves) {
        (Ok(()), _) => take_out(&delivery).await,
        (Err(_), Leaves::Written) => {
            let all = std::slice::from_ref(&delivery);
            match write_again(dlq, &target.way, all, Some(0)).await {
                Ok(refused) if refused.is_empty() => Ok(()),
                Ok(_) => {
                    refusals.note(dlq_name);
                    hand_back(&delivery).await
                }
                Err(e) => Err(e),
            }
        }
        (Err(_), Leaves::InPlace | Leaves::Returned) => hand_back(&delivery).await,
    };
    match (done, settled) {
        (Ok(()), Ok(())) => {
            tracing::info!(queue = %dlq_name, "A dead letter went back in line after its deadline")
        }
        (Err(e), Ok(())) => {
            tracing::warn!(queue = %dlq_name, error = ?e, "A dead letter did not go back in line")
        }
        // Its channel is gone, and the broker has it in the DLQ again.
        (_, Err(e)) => {
            tracing::warn!(queue = %dlq_name, error = ?e, "A dead letter was not settled")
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
    target: &Target,
) -> anyhow::Result<()> {
    if !target.is_fn_queue {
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
            .redrive(topic, &job, target.subscriber.as_deref())
            .await
            .map_err(|e| anyhow::anyhow!("Failed to republish message: {}", e));
    }

    // Function queue: republish raw data to the function queue exchange,
    // with its headers, its id, its priority and a fresh attempt counter.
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
    if let Some(priority) = delivery.properties.priority() {
        properties = properties.with_priority(*priority);
    }
    let confirmation = channel
        .basic_publish(
            &FnQueueNames::new(queue_name).exchange(),
            queue_name,
            BasicPublishOptions {
                mandatory: true,
                ..Default::default()
            },
            &delivery.data,
            properties,
        )
        .await
        .fx::<Connect<RabbitMq>>()
        .map_err(|e| anyhow::anyhow!("Failed to republish to function queue: {}", e))?
        .await
        .map_err(|e| anyhow::anyhow!("Failed to confirm republish: {}", e))?;
    // The dead letter goes only when a queue has the other one.
    confirmation
        .queue_or_err()
        .map_err(|e| anyhow::anyhow!("Failed to republish to function queue: {}", e))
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
    answered(error, 404)
}

/// The broker answered that this user may not.
fn is_refused(error: &lapin::Error) -> bool {
    answered(error, 403)
}

fn answered(error: &lapin::Error, code: u16) -> bool {
    matches!(error.kind(), lapin::ErrorKind::ProtocolError(e) if e.get_id() == code)
}

/// A look that has to write can't, as the broker takes nothing.
fn takes_none() -> anyhow::Error {
    anyhow::anyhow!(
        "RabbitMQ takes no messages now, it is low on memory or disk: \
         a look at this queue has to write them again"
    )
}

/// A look that has to write can't: where to, for whoever gives the rights.
fn may_not_write(way: &Way, error: anyhow::Error) -> anyhow::Error {
    let exchange = match way.exchange.as_str() {
        "" => "amq.default",
        exchange => exchange,
    };
    let refused = error.downcast_ref().is_some_and(is_refused);
    error.context(match refused {
        true => format!(
            "a look at this queue has to write its messages again, and this \
             RabbitMQ user may not write to the exchange '{exchange}'"
        ),
        false => "a look at this queue has to write its messages again".to_string(),
    })
}

#[async_trait]
impl SharedQueues for RabbitMQAdapter {
    async fn give_back(&self, queue_name: &str, delivery_id: u64) -> anyhow::Result<()> {
        let held = unsettled(&self.delivery_map, queue_name, delivery_id).await;
        let Some(Unsettled { delivery, .. }) = &held else {
            return Ok(());
        };
        delivery
            .delivery
            .nack(BasicNackOptions {
                requeue: true,
                ..BasicNackOptions::default()
            })
            .await
            .fx::<Connect<RabbitMq>>()
            .map_err(|e| anyhow::anyhow!("Failed to requeue: {}", e))?;
        delivery.settled.store(true, Ordering::Release);
        self.delivery_map.write().await.remove(&delivery_id);
        Ok(())
    }
}

#[async_trait]
impl QueueAdapter for RabbitMQAdapter {
    fn function_queues(
        self: std::sync::Arc<Self>,
    ) -> Option<std::sync::Arc<dyn crate::adapter::FunctionQueues>> {
        Some(self)
    }

    async fn enqueue(
        &self,
        topic: &str,
        data: Value,
        traceparent: Option<String>,
        baggage: Option<String>,
    ) -> anyhow::Result<()> {
        // Topic fanout publishes one message to every bound subscriber queue, so
        // the priority is resolved once here from the adapter-level
        // `priority_field`. Each subscriber queue honors it only if declared with
        // `max_priority`, and clamps it to its own `x-max-priority`.
        let not_published = || format!("the message was not published to RabbitMQ topic '{topic}'");
        self.ensure_connected().with_context(not_published)?;
        let priority = priority_from_data(&data, self.config.priority_field.as_deref());
        let job = Job::new(topic, data, self.config.max_attempts, traceparent, baggage)
            .with_priority(priority);

        self.topology
            .setup_topic(topic)
            .await
            .with_context(not_published)?;
        self.publisher
            .publish(topic, &job)
            .await
            .with_context(not_published)?;
        tracing::debug!(
            topic = %topic,
            job_id = %job.id,
            "Published to RabbitMQ queue"
        );
        Ok(())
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
                .fx::<Connect<RabbitMq>>()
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
        let mut count = 0;
        for target in self.dlq_targets(topic).await {
            let (went, failure) = self.redrive_all_in(topic, target).await;
            count += went;
            match failure {
                None => {}
                Some(e) if count == 0 => return Err(e),
                Some(e) => return Err(e.context(format!("{count} went back before this"))),
            }
        }
        Ok(count)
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
        let mut left: Vec<&String> = message_ids.iter().collect();
        let mut there: Found<Value> = Vec::new().into();
        for target in self.dlq_targets(topic).await {
            if left.is_empty() {
                break;
            }
            let dlq_name = target.dlq_name.clone();
            let pass = self.begin_pass(target, "DLQ message lookup", Some(until));
            let mut pass = match pass.await {
                Ok(pass) => pass,
                Err(e) if e.is::<NoTurn>() => {
                    there.short = further(there.short, Some(self.not_begun(&dlq_name)));
                    continue;
                }
                Err(e) if e.downcast_ref::<NoSuchQueue>().is_some() => continue,
                Err(e) => return Err(e),
            };
            let mut found = HashSet::new();
            let search = pass.search(&left, until, |target, taker, id, delivery| {
                there.found.push(target.dead_letter(&delivery));
                found.insert(id);
                // At once, or it would go behind the ones after it.
                taker.leave(delivery);
            });
            let search = search.await.map_err(|e| self.or_alarm(&dlq_name, e));
            let Searched { rest, short } = search?;
            left.retain(|id| !found.contains(id.as_str()));
            there.short = further(there.short, short);
            self.end_pass(pass, rest.all).await?;
        }
        in_order_of_giving_up(&mut there.found);
        Ok(there)
    }

    async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
        match self.dlq_depth_of(topic).await? {
            Some((_, Counted::Never)) => {
                anyhow::bail!("the dead letters are being gone through and can't be counted now")
            }
            Some((count, _)) => Ok(count),
            None => anyhow::bail!("Failed to get DLQ info: RabbitMQ has no queue for '{topic}'"),
        }
    }

    /// Merges the engine's separate `dlq_messages`/`dlq_peek` methods (see
    /// the module doc) into this trait's single paginated shape.
    async fn dlq_peek(&self, topic: &str, offset: u64, limit: u64) -> anyhow::Result<Vec<Value>> {
        let upto = offset.saturating_add(limit);
        let mut targets = self.dlq_targets(topic).await;
        if targets.len() == 1 {
            let mut page = self.peek_dlq(targets.remove(0), offset, upto).await?;
            in_order_of_giving_up(&mut page);
            return Ok(page);
        }
        // The first of all are among the first of each.
        let mut first = Vec::new();
        for target in targets {
            first.extend(self.peek_dlq(target, 0, upto).await?);
        }
        in_order_of_giving_up(&mut first);
        Ok(first
            .into_iter()
            .skip(offset as usize)
            .take(limit as usize)
            .collect())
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
        let queues = if let Some(name) = topic.strip_prefix("__fn_queue::") {
            vec![FnQueueNames::new(name).queue()]
        } else if is_configured_function_queue {
            vec![FnQueueNames::new(topic).queue()]
        } else {
            // A topic's jobs sit in its subscriptions' queues (waiting, or in
            // the retry queue for a backoff) and dead-letter into their DLQs.
            let names = RabbitNames::new(topic);
            let ids = self.subscribers_of(topic).await;
            let each = |id: &String| [names.subscriber_queue(id), names.subscriber_retry(id)];
            match ids.is_empty() {
                true => vec![names.queue()],
                false => ids.iter().flat_map(each).collect(),
            }
        };
        let mut depth = 0;
        for queue_name in &queues {
            depth += self.passive_queue_count(queue_name).await?.unwrap_or(0);
        }
        if is_configured_function_queue || topic.starts_with("__fn_queue::") {
            depth += self.held_here(topic).await;
        }
        let dlq = self.dlq_depth_of(topic).await?;
        let (dlq_depth, dlq_counted) = dlq.unwrap_or((0, Counted::Now));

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
                entry.insert(depth.unwrap_or(0) + self.held_here(&queue_name).await);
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
                .await
                .fx::<Connect<RabbitMq>>();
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
            let _ = self
                .channel
                .basic_cancel(&handle.consumer_tag, BasicCancelOptions::default())
                .await
                .fx::<Connect<RabbitMq>>();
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
            self.connection
                .close(200, "queue worker stopping")
                .fx::<Connect<RabbitMq>>(),
        )
        .await;
    }
}

#[allow(clippy::too_many_arguments)]
#[async_trait::async_trait]
impl crate::adapter::FunctionQueues for RabbitMQAdapter {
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

        let payload = serde_json::to_vec(&data).expect("a JSON value always serializes");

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

        // Not sent, or sent and nothing came back: the caller can do the same.
        let unconfirmed = |err: lapin::Error| {
            anyhow::anyhow!(
                "RabbitMQ did not confirm the job for function queue '{queue_name}', \
                 so it may or may not be stored: {err}"
            )
        };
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
            .fx::<Connect<RabbitMq>>()
            .map_err(unconfirmed)?
            .await
            .map_err(unconfirmed)?;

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
            .fx::<Connect<RabbitMq>>()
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
            .fx::<Connect<RabbitMq>>()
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

        let (stop, stopped) = watch::channel(false);

        let task = tokio::spawn(async move {
            let stopped = async || {
                let _ = stopped.clone().wait_for(|stop| *stop).await;
            };
            let ended = async || {
                select(pin!(stopped()), pin!(tx.closed())).await;
            };
            let mut cancelled = false;
            loop {
                let delivery_result = tokio::select! {
                    // Ready one time, at a stop or when the receiver is gone:
                    // it holds no delivery back. The broker sends until it
                    // knows of the cancel, so the stream is read to its end:
                    // what nobody took would stay held until the channel
                    // closes. Only the task cancels: the broker answers a
                    // second cancel before messages that are still on their
                    // way, and the client then drops these. A cancel fails
                    // only when the channel is gone, and the consumer with it.
                    biased;
                    _ = ended(), if !cancelled => {
                        cancelled = true;
                        let _ = channel
                            .basic_cancel(&task_consumer_tag, BasicCancelOptions::default())
                            .await
                            .fx::<Connect<RabbitMq>>();
                        continue;
                    }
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
                                    .await
                                    .fx::<Connect<RabbitMq>>();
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
                                stage: StdMutex::default(),
                                operation: Arc::default(),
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

                        // A message that nobody takes goes back from the map
                        // after the loop.
                        select(pin!(stopped()), pin!(tx.send(msg))).await;
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "Error receiving delivery from function queue");
                    }
                }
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
                stop,
                task,
            });

        Ok(rx)
    }

    async fn stop_function_queue_consumer(&self, queue_name: &str) -> anyhow::Result<()> {
        let mut matching = {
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

        for handle in &matching {
            let _ = handle.stop.send(true);
        }
        // Once the connection is gone the broker has already dropped these
        // consumers and requeued their unacked deliveries: nothing to wait for,
        // and nothing to give back.
        let connected = self.is_connected();
        let limit = match connected {
            true => CONSUMER_STOP_TIMEOUT,
            false => std::time::Duration::ZERO,
        };
        // A task ends when the broker has answered the cancel and all that it
        // sent before is given back.
        let end = futures::future::join_all(matching.iter_mut().map(|handle| &mut handle.task));
        if tokio::time::timeout(limit, end).await.is_err() && connected {
            tracing::warn!(queue = %queue_name, "a RabbitMQ function queue consumer did not end in time; a message it was about to get can stay held until the connection closes");
        }
        for handle in matching {
            if handle.task.is_finished() {
                continue;
            }
            handle.task.abort();
            let _ = handle.task.await;
            if connected {
                // It says each failure in the log. Only a channel that is gone
                // fails, and then the broker has the messages already.
                let _ =
                    requeue_rabbitmq_deliveries(&self.delivery_map, Some(handle.consumer_id)).await;
            }
        }
        Ok(())
    }

    async fn forget_function_queue(&self, queue_name: &str) -> anyhow::Result<()> {
        self.function_queue_configs.write().await.remove(queue_name);
        Ok(())
    }

    async fn ack_function_queue(&self, queue_name: &str, delivery_id: u64) -> anyhow::Result<()> {
        let held = unsettled(&self.delivery_map, queue_name, delivery_id).await;
        let Some(Unsettled { delivery, .. }) = &held else {
            return Ok(());
        };
        delivery
            .delivery
            .ack(BasicAckOptions::default())
            .await
            .fx::<Connect<RabbitMq>>()
            .map(|_| ())
            .map_err(|e| anyhow::anyhow!("Failed to ack: {}", e))?;
        delivery.settled.store(true, Ordering::Release);
        self.delivery_map.write().await.remove(&delivery_id);
        Ok(())
    }

    async fn note_stage(&self, _queue_name: &str, delivery_id: u64, stage: Stage) {
        if let Some(delivery) = self.delivery_map.read().await.get(&delivery_id) {
            *delivery
                .stage
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(stage);
        }
    }

    fn shared(&self) -> Option<&dyn SharedQueues> {
        Some(self)
    }

    async fn nack_function_queue(
        &self,
        queue_name: &str,
        delivery_id: u64,
        attempt: u32,
        max_retries: u32,
    ) -> anyhow::Result<()> {
        let held = unsettled(&self.delivery_map, queue_name, delivery_id).await;
        let Some(Unsettled { delivery, .. }) = &held else {
            return Ok(());
        };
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
                    .fx::<Connect<RabbitMq>>()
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
                    .await
                    .fx::<Connect<RabbitMq>>();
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
                .fx::<Connect<RabbitMq>>()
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
                .fx::<Connect<RabbitMq>>()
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
}

async fn requeue_rabbitmq_deliveries(
    delivery_map: &Deliveries,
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
        let held = unsettled(delivery_map, &delivery.queue_name, delivery.delivery_id).await;
        let Some(Unsettled { delivery, .. }) = &held else {
            continue;
        };
        if let Err(err) = delivery
            .delivery
            .nack(BasicNackOptions {
                requeue: true,
                ..Default::default()
            })
            .await
            .fx::<Connect<RabbitMq>>()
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
    use crate::test_invoker::{TestInvoker, test_invoker};

    /// A broker that takes a connection and stops: after `tune`, or, when
    /// `opens`, at the first channel. The receiver ends when the client waits
    /// for the answer that does not come.
    fn silent_broker(opens: bool) -> (u16, tokio::sync::oneshot::Receiver<()>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let frame = |method: &[u8]| {
            let size = (method.len() as u32).to_be_bytes();
            [&[1u8, 0, 0][..], &size[..], method, &[0xCE]].concat()
        };
        let start = frame(b"\0\x0a\0\x0a\0\x09\0\0\0\0\0\0\0\x05PLAIN\0\0\0\x05en_US");
        let tune = frame(b"\0\x0a\0\x1e\x07\xff\0\x02\0\0\0\x3c");
        let open_ok = frame(b"\0\x0a\0\x29\0");
        let (waiting, waits) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut read = Vec::new();
            // Reads on until the client has sent the method `class`, `method`.
            let mut until = |socket: &mut std::net::TcpStream, method: [u8; 4]| {
                while !read.windows(4).any(|bytes| bytes == method) {
                    let mut more = [0; 4096];
                    let n = socket.read(&mut more).unwrap();
                    assert!(n > 0);
                    read.extend_from_slice(&more[..n]);
                }
            };
            // The protocol header, `start-ok`, then `open`.
            until(&mut socket, *b"AMQP");
            socket.write_all(&start).unwrap();
            until(&mut socket, [0, 10, 0, 11]);
            socket.write_all(&tune).unwrap();
            until(&mut socket, [0, 10, 0, 40]);
            if opens {
                socket.write_all(&open_ok).unwrap();
                until(&mut socket, [0, 20, 0, 10]);
            }
            waiting.send(()).unwrap();
            while socket.read(&mut [0; 4096]).is_ok_and(|n| n > 0) {}
        });
        (port, waits)
    }

    #[tokio::test]
    async fn a_url_the_client_cannot_read_is_not_in_the_error() {
        let url = "amqp:user:made-up@host";
        let error = OpsConnection::connect(url).await.err().unwrap().to_string();
        assert!(
            error.starts_with("Failed to connect to RabbitMQ at "),
            "{error}"
        );
        assert!(!error.contains("made-up"), "{error}");
    }

    #[tokio::test]
    async fn an_empty_url_does_not_break_up_the_error() {
        let error = OpsConnection::connect("").await.err().unwrap().to_string();
        let start = "Failed to connect to RabbitMQ at the configured address: ";
        let client = error.strip_prefix(start).expect(&error);
        assert!(!client.contains("the configured address"), "{error}");
    }

    #[tokio::test]
    async fn a_refused_connect_names_the_broker() {
        // Port 1: nothing listens.
        let url = "amqp://user:made-up@127.0.0.1:1";
        let error = OpsConnection::connect(url).await.err().unwrap().to_string();
        let start = "Failed to connect to RabbitMQ at 127.0.0.1:1: ";
        assert!(error.starts_with(start), "{error}");
        assert!(!error.contains("made-up"), "{error}");
    }

    /// What the adapter says of a broker that stops, when its time is over.
    async fn connect_to_a_broker_that_stops(opens: bool) {
        struct Nobody;
        #[async_trait]
        impl TestInvoker for Nobody {
            async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
                Ok(None)
            }
        }
        test_invoker!(Nobody);
        let (port, waits) = silent_broker(opens);
        let config = RabbitMQConfig {
            amqp_url: format!("amqp://user:secret@127.0.0.1:{port}/%2f"),
            ..RabbitMQConfig::default()
        };
        let connect = tokio::spawn(RabbitMQAdapter::new(config, Arc::new(Nobody)));
        waits.await.unwrap();
        // The broker has stopped: the rest is the clock's.
        tokio::time::pause();
        let ended = tokio::time::timeout(2 * RECONNECT_CONNECT_TIMEOUT, connect).await;
        let error = ended
            .expect("the connect has a limit")
            .unwrap()
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!("Failed to connect to RabbitMQ at 127.0.0.1:{port}: no answer in 30s")
        );
    }

    #[tokio::test]
    async fn a_broker_that_never_ends_the_handshake_fails_the_connect() {
        connect_to_a_broker_that_stops(false).await;
    }

    #[tokio::test]
    async fn a_broker_that_never_opens_the_channel_fails_the_connect() {
        connect_to_a_broker_that_stops(true).await;
    }

    #[tokio::test(start_paused = true)]
    async fn a_queue_that_took_none_back_is_let_alone_for_a_while() {
        let refusals = Refusals::default();
        refusals.check("a").unwrap();
        refusals.note("a");
        refusals.note("b");
        refusals.check("c").unwrap();
        tokio::time::advance(std::time::Duration::from_secs(60 * 28 + 1)).await;
        let error = refusals.check("a").unwrap_err().to_string();
        assert!(
            error.contains("'a'") && error.contains("for 2 min"),
            "{error}"
        );
        refusals.forget("b");
        refusals.check("b").unwrap();
        tokio::time::advance(std::time::Duration::from_secs(120)).await;
        refusals.check("a").unwrap();
        // It refuses again: the same entry, with the new time.
        refusals.note("a");
        let error = refusals.check("a").unwrap_err().to_string();
        assert!(error.contains("for 30 min"), "{error}");
        assert_eq!(refusals.all().len(), 1);
    }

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
    fn a_dead_letter_says_whose_it_is_when_a_topic_has_several() {
        let target = |subscriber: &str, one_of_many| Target {
            dlq_name: "iii.paid.dlq".into(),
            way: Way {
                exchange: String::new(),
                key: "iii.paid.dlq".into(),
            },
            is_fn_queue: false,
            subscriber: Some(subscriber.into()),
            one_of_many,
        };
        let (alone, billing) = (target("@billing", false), target("@billing", true));
        assert_eq!(alone.shown_id("j-1".into()), "j-1");
        assert_eq!(billing.shown_id("j-1".into()), "j-1@@billing");
        // As it was shown, before and after another one came, and bare.
        for asked in ["j-1@@billing", "j-1"] {
            assert_eq!(alone.id_of(asked), "j-1");
            assert_eq!(billing.id_of(asked), "j-1");
        }
        assert_eq!(
            target("mail", true).id_of("j-1@@billing"),
            "j-1@@billing",
            "somebody else's"
        );
    }

    #[test]
    fn bare_function_queue_name_resolves_to_function_dlq() {
        assert_eq!(
            RabbitMQAdapter::resolve_dlq_name("tax-returns", true),
            ("iii.__fn_queue::tax-returns::dlq.queue".to_string(), true,)
        );
    }
}

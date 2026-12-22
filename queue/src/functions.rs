//! Queue and DLQ service function registration.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::adapter::{FunctionQueueConfig, QueueAdapter, SwappableAdapter};
use crate::runtime::{DefineQueueInput, EnqueueInput, FunctionQueueRuntime};
use crate::store::Job;
use crate::tries::Try;

pub const PUBLISH_FN_ID: &str = "iii::durable::publish";
pub const REDRIVE_FN_ID: &str = "iii::queue::redrive";
pub const REDRIVE_MESSAGE_FN_ID: &str = "iii::queue::redrive_message";
pub const DISCARD_MESSAGE_FN_ID: &str = "iii::queue::discard_message";
pub const LIST_TOPICS_FN_ID: &str = "engine::queue::list_topics";
pub const TOPIC_STATS_FN_ID: &str = "engine::queue::topic_stats";
pub const DLQ_TOPICS_FN_ID: &str = "engine::queue::dlq_topics";
pub const DLQ_MESSAGES_FN_ID: &str = "engine::queue::dlq_messages";
pub const DEFINE_QUEUE_FN_ID: &str = "queue::define";
pub const ENQUEUE_FUNCTION_FN_ID: &str = "engine::queue::enqueue";

// The same functions under the worker's own name, where its screen may call
// them (a native app calls only its worker's namespace), and what is only
// there. The names above stay for everyone who has them.
pub const QUEUE_TOPICS_FN_ID: &str = "queue::topics";
pub const QUEUE_STATS_FN_ID: &str = "queue::stats";
pub const QUEUE_DEAD_FN_ID: &str = "queue::dead";
pub const QUEUE_REDRIVE_FN_ID: &str = "queue::redrive";
pub const QUEUE_REDRIVE_MESSAGE_FN_ID: &str = "queue::redrive-message";
pub const QUEUE_DISCARD_FN_ID: &str = "queue::discard";
pub const QUEUE_PUBLISH_FN_ID: &str = "queue::publish";
pub const QUEUE_ENQUEUE_FN_ID: &str = "queue::enqueue";
pub const QUEUE_REPLACE_FN_ID: &str = "queue::replace";
pub const QUEUE_WAITING_FN_ID: &str = "queue::waiting";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PublishInput {
    /// Topic to publish to. `queue` is accepted for the migration worker API.
    #[serde(alias = "queue")]
    pub topic: String,
    pub data: Value,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RedriveInput {
    #[serde(alias = "topic")]
    pub queue: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct RedriveResult {
    pub queue: String,
    pub redriven: u64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RedriveSingleInput {
    #[serde(alias = "topic")]
    pub queue: String,
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct RedriveSingleResult {
    pub queue: String,
    pub message_id: String,
    pub redriven: u64,
}

/// Acknowledgement type for `iii::durable::publish`. The function always
/// returns `null` on the wire (engine parity — the builtin returns
/// `Success(None)`); this type exists so the registered response schema is
/// typed instead of `AnyValue`, which the registry publish gate rejects.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct PublishAck {}

/// Input for `engine::queue::list_topics`. The function takes no
/// parameters; any provided fields are ignored (engine parity). The empty
/// struct keeps the registered request schema typed for the registry
/// publish gate.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListTopicsInput {}

/// Input for `engine::queue::dlq_topics` — same story as
/// [`ListTopicsInput`].
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DlqTopicsInput {}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct TopicInfo {
    pub name: String,
    pub broker_type: String,
    pub subscriber_count: u64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TopicStatsInput {
    #[serde(alias = "queue")]
    pub topic: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct TopicStatsOutput {
    pub depth: u64,
    pub consumer_count: u64,
    pub dlq_depth: u64,
    pub delivered: u64,
    pub failed: u64,
    /// The rules of a named queue (`queue::define`'s `config`, whole). `null`
    /// for a topic: its rules are in the code of whoever subscribes to it.
    pub config: Option<Value>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct DlqTopicInfo {
    pub topic: String,
    pub broker_type: String,
    pub message_count: u64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DlqMessagesInput {
    #[serde(alias = "queue")]
    pub topic: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_dlq_limit")]
    pub limit: u64,
}

fn default_dlq_limit() -> u64 {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct DlqMessage {
    pub id: String,
    pub payload: Value,
    /// Why its last delivery failed, or that it did when that was not kept.
    pub error: String,
    /// When it gave up. For a message that gave up before its tries were
    /// kept (no `tries`), when it was sent.
    pub failed_at: u64,
    pub retries: u32,
    pub size_bytes: u64,
    /// When it was sent, epoch ms. Absent when the transport doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
    /// Its failed deliveries, oldest first, the last 20 of them. Absent when
    /// they were not kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tries: Vec<Try>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReplaceInput {
    #[serde(alias = "topic")]
    pub queue: String,
    /// The dead letter's id, as `queue::dead` gives it.
    pub message_id: String,
    /// What the function gets instead: the data alone, also for a named
    /// queue, whose dead letters `queue::dead` shows in their envelope.
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ReplaceResult {
    pub queue: String,
    pub message_id: String,
    /// `false`: it was not among the dead letters any more, and nothing
    /// changed.
    pub replaced: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WaitingInput {
    #[serde(alias = "topic")]
    pub queue: String,
    /// At most 200.
    #[serde(default = "default_waiting_limit")]
    pub limit: u64,
    /// Also what each one holds.
    #[serde(default)]
    pub payloads: bool,
}

/// The most messages one `queue::waiting` answers.
pub const MAX_WAITING: u64 = 200;

fn default_waiting_limit() -> u64 {
    50
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WaitingMessage {
    pub id: String,
    /// Epoch ms.
    pub sent_at: u64,
    /// The deliveries that failed so far.
    pub tries: u32,
    /// When it is handed out next, epoch ms: a past time means as soon as one
    /// of the running ones ends.
    pub next_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WaitingOutput {
    pub queue: String,
    /// The ids of the ones handed out and not settled yet, at most 200.
    pub running: Vec<String>,
    /// How many wait, also past `limit`.
    pub waiting: u64,
    /// How many of `waiting` failed before.
    pub retrying: u64,
    /// The ones that wait for their next try first, the soonest first, then
    /// the others in line.
    pub messages: Vec<WaitingMessage>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AdapterDlqMessage {
    Normalized(DlqMessage),
    Job(Job),
}

pub fn register_all(
    project_iii: &Arc<IIIClient>,
    adapter: Arc<SwappableAdapter>,
    runtime: FunctionQueueRuntime,
) {
    let define_runtime = runtime.clone();
    project_iii.register_function(
        DEFINE_QUEUE_FN_ID,
        RegisterFunction::new_async(move |input: DefineQueueInput| {
            let runtime = define_runtime.clone();
            async move { runtime.define(input).await }
        })
        .description(
            "Set the rules of a named queue: how often it tries, how long it waits, how many \
             run at a time. Writes; a field left out goes back to its default",
        ),
    );

    for (id, description) in [
        (
            ENQUEUE_FUNCTION_FN_ID,
            "Internal provider for CallAction::Enqueue",
        ),
        (
            QUEUE_ENQUEUE_FN_ID,
            "Send a job to a named queue, to run any function you name. Writes: the function \
             is called",
        ),
    ] {
        let runtime = runtime.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: EnqueueInput| {
                let runtime = runtime.clone();
                async move { runtime.enqueue(input).await }
            })
            .description(description),
        );
    }

    for (id, description) in [
        (PUBLISH_FN_ID, "Enqueue a message onto a queue topic"),
        (
            QUEUE_PUBLISH_FN_ID,
            "Send a message to everyone who listens to a topic. Writes: each listener is called",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: PublishInput| {
                let adapter = adapter.clone();
                async move { publish(adapter, input).await }
            })
            .description(description),
        );
    }

    for (id, description) in [
        (
            REDRIVE_FN_ID,
            "Redrive all DLQ messages back to the main queue",
        ),
        (
            QUEUE_REDRIVE_FN_ID,
            "Put back every message of a queue that gave up. Writes: each is tried again from \
             the first try",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: RedriveInput| {
                let adapter = adapter.clone();
                async move { redrive(adapter, input).await }
            })
            .description(description),
        );
    }

    for (id, description) in [
        (
            REDRIVE_MESSAGE_FN_ID,
            "Redrive a single DLQ message by ID back to the main queue",
        ),
        (
            QUEUE_REDRIVE_MESSAGE_FN_ID,
            "Put back one message that gave up. Writes: it is tried again from the first try",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: RedriveSingleInput| {
                let adapter = adapter.clone();
                async move { redrive_message(adapter, input).await }
            })
            .description(description),
        );
    }

    for (id, description) in [
        (
            DISCARD_MESSAGE_FN_ID,
            "Discard (purge) a single DLQ message by ID",
        ),
        (
            QUEUE_DISCARD_FN_ID,
            "Throw away one message that gave up, for good. Writes: it cannot be brought back",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: RedriveSingleInput| {
                let adapter = adapter.clone();
                async move { discard_message(adapter, input).await }
            })
            .description(description),
        );
    }

    let replace_adapter = adapter.clone();
    let replace_runtime = runtime.clone();
    project_iii.register_function(
        QUEUE_REPLACE_FN_ID,
        RegisterFunction::new_async(move |input: ReplaceInput| {
            let (adapter, runtime) = (replace_adapter.clone(), replace_runtime.clone());
            async move {
                let config = runtime.config_snapshot().await;
                replace(adapter, config.queue_configs.get(&input.queue), input).await
            }
        })
        .description(
            "Put back one message that gave up with other data in it, in one step. Writes: the \
             data it had is gone, and it is tried again from the first try",
        ),
    );

    for (id, description) in [
        (
            LIST_TOPICS_FN_ID,
            "List all queue topics with their broker type",
        ),
        (
            QUEUE_TOPICS_FN_ID,
            "The queues and topics there are, with their broker type. Read-only",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |_input: ListTopicsInput| {
                let adapter = adapter.clone();
                async move { list_topics(adapter).await }
            })
            .description(description),
        );
    }

    for (id, description) in [
        (
            TOPIC_STATS_FN_ID,
            "Get queue depth, delivered and failed counts for a topic",
        ),
        (
            QUEUE_STATS_FN_ID,
            "What waits in a queue, what gave up, what it did so far and its rules. Read-only",
        ),
    ] {
        let (adapter, runtime) = (adapter.clone(), runtime.clone());
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: TopicStatsInput| {
                let (adapter, runtime) = (adapter.clone(), runtime.clone());
                async move {
                    let config = runtime.config_snapshot().await;
                    topic_stats(adapter, config.queue_configs.get(&input.topic), input).await
                }
            })
            .description(description),
        );
    }

    let dlq_topics_adapter = adapter.clone();
    project_iii.register_function(
        DLQ_TOPICS_FN_ID,
        RegisterFunction::new_async(move |_input: DlqTopicsInput| {
            let adapter = dlq_topics_adapter.clone();
            async move { dlq_topics(adapter).await }
        })
        .description("List dead-letter (DLQ) topics with their message counts"),
    );

    for (id, description) in [
        (
            DLQ_MESSAGES_FN_ID,
            "Browse the dead-lettered (DLQ) messages of a queue",
        ),
        (
            QUEUE_DEAD_FN_ID,
            "The messages of a queue that gave up, whole, with why each try failed. Read-only, \
             and it can hold customers' data",
        ),
    ] {
        let adapter = adapter.clone();
        project_iii.register_function(
            id,
            RegisterFunction::new_async(move |input: DlqMessagesInput| {
                let adapter = adapter.clone();
                async move { dlq_messages(adapter, input).await }
            })
            .description(description),
        );
    }

    project_iii.register_function(
        QUEUE_WAITING_FN_ID,
        RegisterFunction::new_async(move |input: WaitingInput| {
            let adapter = adapter.clone();
            async move { waiting(adapter, input).await }
        })
        .description(
            "Which messages wait in a queue, when each is tried next, and how many run now. \
             Read-only; with `payloads` it can hold customers' data",
        ),
    );
}

pub async fn publish(
    adapter: Arc<SwappableAdapter>,
    input: PublishInput,
) -> Result<Option<PublishAck>, Error> {
    if input.topic.is_empty() {
        return Err(Error::Handler("Topic is not set".to_string()));
    }
    adapter.enqueue(&input.topic, input.data, None, None).await;
    // Always `None` → `null` on the wire, matching the engine builtin's
    // `Success(None)`. The `PublishAck` type only exists to keep the
    // registered response schema typed.
    Ok(None)
}

pub async fn redrive(
    adapter: Arc<SwappableAdapter>,
    input: RedriveInput,
) -> Result<RedriveResult, Error> {
    if input.queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    let redriven = adapter
        .redrive_dlq(&input.queue)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(RedriveResult {
        queue: input.queue,
        redriven,
    })
}

pub async fn redrive_message(
    adapter: Arc<SwappableAdapter>,
    input: RedriveSingleInput,
) -> Result<RedriveSingleResult, Error> {
    validate_single_input(&input)?;
    let found = adapter
        .redrive_dlq_message(&input.queue, &input.message_id)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(RedriveSingleResult {
        queue: input.queue,
        message_id: input.message_id,
        redriven: u64::from(found),
    })
}

pub async fn discard_message(
    adapter: Arc<SwappableAdapter>,
    input: RedriveSingleInput,
) -> Result<RedriveSingleResult, Error> {
    validate_single_input(&input)?;
    let found = adapter
        .discard_dlq_message(&input.queue, &input.message_id)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(RedriveSingleResult {
        queue: input.queue,
        message_id: input.message_id,
        redriven: u64::from(found),
    })
}

pub async fn list_topics(adapter: Arc<SwappableAdapter>) -> Result<Vec<TopicInfo>, Error> {
    let broker_type = adapter.current_name().await;
    let topics = adapter
        .list_topics()
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(topics
        .into_iter()
        .map(|topic| TopicInfo {
            name: topic.name,
            broker_type: broker_type.clone(),
            subscriber_count: 0,
        })
        .collect())
}

/// `config`: the rules of the named queue the topic is, if it is one.
pub async fn topic_stats(
    adapter: Arc<SwappableAdapter>,
    config: Option<&FunctionQueueConfig>,
    input: TopicStatsInput,
) -> Result<TopicStatsOutput, Error> {
    if input.topic.is_empty() {
        return Err(Error::Handler("topic is required".to_string()));
    }
    let stats = adapter
        .topic_stats(&input.topic)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(TopicStatsOutput {
        depth: stats.depth,
        consumer_count: 0,
        dlq_depth: stats.dlq_depth,
        delivered: stats.delivered,
        failed: stats.failed,
        config: config.and_then(|config| serde_json::to_value(config).ok()),
    })
}

/// `config`: the rules of the named queue the message is in, if it is one.
pub async fn replace(
    adapter: Arc<SwappableAdapter>,
    config: Option<&FunctionQueueConfig>,
    input: ReplaceInput,
) -> Result<ReplaceResult, Error> {
    let ReplaceInput {
        queue,
        message_id,
        data,
    } = input;
    validate_message(&queue, &message_id)?;
    // Without its group a FIFO message is dead-lettered as it is taken.
    if let Some(field) = config
        .filter(|config| config.r#type == "fifo")
        .and_then(|config| config.message_group_field.as_deref())
    {
        let grouped = match data.get(field) {
            Some(Value::String(group)) => !group.is_empty(),
            Some(Value::Number(_)) => true,
            _ => false,
        };
        if !grouped {
            return Err(Error::Handler(format!(
                "queue '{queue}' runs in order by '{field}': it must be a non-empty string or a number"
            )));
        }
    }
    let replaced = adapter
        .replace_dlq_message(&queue, &message_id, data)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(ReplaceResult {
        queue,
        message_id,
        replaced,
    })
}

pub async fn waiting(
    adapter: Arc<SwappableAdapter>,
    input: WaitingInput,
) -> Result<WaitingOutput, Error> {
    if input.queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    let Some(mut waiting) = adapter
        .waiting(&input.queue, input.limit.min(MAX_WAITING) as usize)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?
    else {
        let name = adapter.current_name().await;
        return Err(Error::Handler(format!(
            "the {name} adapter cannot say which messages wait without taking them"
        )));
    };
    waiting.running.truncate(MAX_WAITING as usize);
    Ok(WaitingOutput {
        queue: input.queue,
        running: waiting.running,
        waiting: waiting.waiting,
        retrying: waiting.retrying,
        messages: waiting
            .jobs
            .into_iter()
            .map(|job| WaitingMessage {
                id: job.id,
                sent_at: job.enqueued_at_ms,
                tries: job.attempts,
                next_at: job.ready_at_ms,
                payload: input.payloads.then_some(job.payload),
            })
            .collect(),
    })
}

/// Ported from the engine builtin's `console_dlq_topics`
/// (`engine/src/workers/queue/queue.rs:524-560`): iterate every known topic
/// and pair it with its DLQ depth, keeping only topics that actually have
/// dead-lettered messages. A per-topic `dlq_count` failure is treated as
/// zero (matching the engine's `unwrap_or(0)`) rather than failing the
/// whole call.
pub async fn dlq_topics(adapter: Arc<SwappableAdapter>) -> Result<Vec<DlqTopicInfo>, Error> {
    let broker_type = adapter.current_name().await;
    let topics = adapter
        .list_topics()
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;

    let mut dlq_topics = Vec::new();
    for topic in topics {
        let dlq_count = adapter.dlq_count(&topic.name).await.unwrap_or(0);
        if dlq_count > 0 {
            dlq_topics.push(DlqTopicInfo {
                topic: topic.name,
                broker_type: broker_type.clone(),
                message_count: dlq_count,
            });
        }
    }
    Ok(dlq_topics)
}

pub async fn dlq_messages(
    adapter: Arc<SwappableAdapter>,
    input: DlqMessagesInput,
) -> Result<Vec<DlqMessage>, Error> {
    if input.topic.is_empty() {
        return Err(Error::Handler("topic is required".to_string()));
    }
    let count = input.offset.saturating_add(input.limit) as usize;
    let values = adapter
        .dlq_messages(&input.topic, count)
        .await
        .map_err(|e| Error::Handler(e.to_string()))?;
    let messages = values
        .into_iter()
        .skip(input.offset as usize)
        .take(input.limit as usize)
        .filter_map(
            |value| match serde_json::from_value::<AdapterDlqMessage>(value).ok()? {
                AdapterDlqMessage::Normalized(message) => Some(message),
                AdapterDlqMessage::Job(job) => Some(dlq_message_from_job(job)),
            },
        )
        .collect();
    Ok(messages)
}

fn validate_single_input(input: &RedriveSingleInput) -> Result<(), Error> {
    validate_message(&input.queue, &input.message_id)
}

fn validate_message(queue: &str, message_id: &str) -> Result<(), Error> {
    if queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    if message_id.is_empty() {
        return Err(Error::Handler("Message ID is required".to_string()));
    }
    Ok(())
}

fn dlq_message_from_job(job: Job) -> DlqMessage {
    let size_bytes = serde_json::to_vec(&job.payload).map_or(0, |bytes| bytes.len() as u64);
    let last = job.tries.last();
    DlqMessage {
        id: job.id,
        payload: job.payload,
        error: last.map_or_else(
            || "function call failed".to_string(),
            |last| last.error.clone(),
        ),
        failed_at: last.map_or(job.enqueued_at_ms, Try::failed_at),
        retries: job.attempts,
        size_bytes,
        sent_at: Some(job.enqueued_at_ms),
        tries: job.tries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::TopicInfo as AdapterTopicInfo;
    use crate::store::TopicStats;
    use crate::subscriber_config::SubscriberQueueConfig;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;
    use std::time::Duration;

    #[derive(Debug, Clone, PartialEq)]
    enum Call {
        Enqueue { topic: String, data: Value },
        RedriveDlq { topic: String },
        RedriveDlqMessage { topic: String, message_id: String },
        DiscardDlqMessage { topic: String, message_id: String },
        DlqCount { topic: String },
        ListTopics,
        TopicStats { topic: String },
        DlqMessages { topic: String, count: usize },
    }

    /// Records every call and lets a test script canned return values (an
    /// `Err` here is how a real adapter surfaces a transport-specific
    /// failure, e.g. redis's "does not support DLQ" -- functions must
    /// propagate it 1:1).
    #[derive(Default)]
    struct MockAdapter {
        calls: StdMutex<Vec<Call>>,
        redrive_dlq_result: StdMutex<Option<anyhow::Result<u64>>>,
        redrive_dlq_message_result: StdMutex<Option<anyhow::Result<bool>>>,
        discard_dlq_message_result: StdMutex<Option<anyhow::Result<bool>>>,
        dlq_count_result: StdMutex<Option<anyhow::Result<u64>>>,
        list_topics_result: StdMutex<Option<anyhow::Result<Vec<AdapterTopicInfo>>>>,
        topic_stats_result: StdMutex<Option<anyhow::Result<TopicStats>>>,
        dlq_messages_result: StdMutex<Option<anyhow::Result<Vec<Value>>>>,
    }

    impl MockAdapter {
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait::async_trait]
    impl QueueAdapter for MockAdapter {
        async fn enqueue(
            &self,
            topic: &str,
            data: Value,
            _traceparent: Option<String>,
            _baggage: Option<String>,
        ) {
            self.calls.lock().unwrap().push(Call::Enqueue {
                topic: topic.to_string(),
                data,
            });
        }

        async fn subscribe(
            &self,
            _topic: &str,
            _id: &str,
            _subscriber: crate::subscribers::Subscriber,
            _queue_config: Option<SubscriberQueueConfig>,
        ) {
        }

        async fn unsubscribe(&self, _topic: &str, _id: &str, _retain: Duration) {}

        async fn redrive_dlq(&self, topic: &str) -> anyhow::Result<u64> {
            self.calls.lock().unwrap().push(Call::RedriveDlq {
                topic: topic.to_string(),
            });
            self.redrive_dlq_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(0))
        }

        async fn redrive_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().push(Call::RedriveDlqMessage {
                topic: topic.to_string(),
                message_id: message_id.to_string(),
            });
            self.redrive_dlq_message_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(false))
        }

        async fn discard_dlq_message(&self, topic: &str, message_id: &str) -> anyhow::Result<bool> {
            self.calls.lock().unwrap().push(Call::DiscardDlqMessage {
                topic: topic.to_string(),
                message_id: message_id.to_string(),
            });
            self.discard_dlq_message_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(false))
        }

        async fn dlq_count(&self, topic: &str) -> anyhow::Result<u64> {
            self.calls.lock().unwrap().push(Call::DlqCount {
                topic: topic.to_string(),
            });
            self.dlq_count_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(0))
        }

        async fn dlq_messages(&self, topic: &str, count: usize) -> anyhow::Result<Vec<Value>> {
            self.calls.lock().unwrap().push(Call::DlqMessages {
                topic: topic.to_string(),
                count,
            });
            self.dlq_messages_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(vec![]))
        }

        async fn list_topics(&self) -> anyhow::Result<Vec<AdapterTopicInfo>> {
            self.calls.lock().unwrap().push(Call::ListTopics);
            self.list_topics_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(vec![]))
        }

        async fn topic_stats(&self, topic: &str) -> anyhow::Result<TopicStats> {
            self.calls.lock().unwrap().push(Call::TopicStats {
                topic: topic.to_string(),
            });
            self.topic_stats_result
                .lock()
                .unwrap()
                .take()
                .unwrap_or(Ok(TopicStats::default()))
        }

        async fn shutdown(&self) {}
    }

    fn adapter() -> (Arc<SwappableAdapter>, Arc<MockAdapter>) {
        let mock = Arc::new(MockAdapter::default());
        let dyn_adapter: Arc<dyn QueueAdapter> = mock.clone();
        (Arc::new(SwappableAdapter::new(dyn_adapter, "mock")), mock)
    }

    fn job_value(id: &str, payload: Value, attempts: u32) -> Value {
        serde_json::to_value(Job {
            id: id.to_string(),
            payload,
            attempts,
            enqueued_at_ms: 0,
            ready_at_ms: 0,
            tries: vec![],
        })
        .unwrap()
    }

    #[tokio::test]
    async fn publish_calls_adapter_enqueue() {
        let (adapter, mock) = adapter();
        publish(
            adapter,
            PublishInput {
                topic: "demo".to_string(),
                data: json!({"hello": "world"}),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            mock.calls(),
            vec![Call::Enqueue {
                topic: "demo".to_string(),
                data: json!({"hello": "world"}),
            }]
        );
    }

    #[tokio::test]
    async fn publish_rejects_empty_topic() {
        let (adapter, mock) = adapter();
        let err = publish(
            adapter,
            PublishInput {
                topic: String::new(),
                data: Value::Null,
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Topic"));
        assert!(mock.calls().is_empty());
    }

    #[tokio::test]
    async fn redrive_returns_adapter_count() {
        let (adapter, mock) = adapter();
        *mock.redrive_dlq_result.lock().unwrap() = Some(Ok(3));
        let result = redrive(
            adapter,
            RedriveInput {
                queue: "demo".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(result.redriven, 3);
        assert_eq!(
            mock.calls(),
            vec![Call::RedriveDlq {
                topic: "demo".to_string(),
            }]
        );
    }

    #[tokio::test]
    async fn redrive_propagates_adapter_error() {
        let (adapter, mock) = adapter();
        *mock.redrive_dlq_result.lock().unwrap() =
            Some(Err(anyhow::anyhow!("redis does not support DLQ")));
        let err = redrive(
            adapter,
            RedriveInput {
                queue: "demo".to_string(),
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("does not support DLQ"));
    }

    #[tokio::test]
    async fn redrive_message_moves_one_dlq_message() {
        let (adapter, mock) = adapter();
        *mock.redrive_dlq_message_result.lock().unwrap() = Some(Ok(true));
        let result = redrive_message(
            adapter,
            RedriveSingleInput {
                queue: "demo".to_string(),
                message_id: "m1".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(result.redriven, 1);
        assert_eq!(
            mock.calls(),
            vec![Call::RedriveDlqMessage {
                topic: "demo".to_string(),
                message_id: "m1".to_string(),
            }]
        );
    }

    #[tokio::test]
    async fn discard_message_purges_one_dlq_message() {
        let (adapter, mock) = adapter();
        *mock.discard_dlq_message_result.lock().unwrap() = Some(Ok(true));
        let result = discard_message(
            adapter,
            RedriveSingleInput {
                queue: "demo".to_string(),
                message_id: "m1".to_string(),
            },
        )
        .await
        .unwrap();
        assert_eq!(result.redriven, 1);
        assert_eq!(
            mock.calls(),
            vec![Call::DiscardDlqMessage {
                topic: "demo".to_string(),
                message_id: "m1".to_string(),
            }]
        );
    }

    #[tokio::test]
    async fn list_and_stats_return_adapter_state() {
        let (adapter, _mock) = adapter();
        {
            let mock = _mock.clone();
            *mock.list_topics_result.lock().unwrap() = Some(Ok(vec![AdapterTopicInfo {
                name: "demo".to_string(),
                depth: 1,
            }]));
        }
        let topics = list_topics(adapter.clone()).await.unwrap();
        assert_eq!(
            topics[0],
            TopicInfo {
                name: "demo".to_string(),
                broker_type: "mock".to_string(),
                subscriber_count: 0,
            }
        );

        *_mock.topic_stats_result.lock().unwrap() = Some(Ok(TopicStats {
            depth: 1,
            dlq_depth: 1,
            delivered: 2,
            failed: 1,
        }));
        let demo = || TopicStatsInput {
            topic: "demo".to_string(),
        };
        let stats = topic_stats(adapter.clone(), None, demo()).await.unwrap();
        assert_eq!(stats.depth, 1);
        assert_eq!(stats.dlq_depth, 1);
        assert_eq!(stats.delivered, 2);
        assert_eq!(stats.failed, 1);
        // A topic's rules are in its subscribers' code.
        assert_eq!(stats.config, None);
    }

    /// `queue::define` sets every field: what the stats say can be sent back
    /// with one changed.
    #[tokio::test]
    async fn the_stats_of_a_named_queue_carry_rules_that_define_takes() {
        let (adapter, _mock) = adapter();
        let rules = FunctionQueueConfig {
            max_retries: 4,
            backoff_ms: 10_000,
            r#type: "fifo".to_string(),
            message_group_field: Some("to".to_string()),
            ..FunctionQueueConfig::default()
        };
        let input = TopicStatsInput {
            topic: "emails".to_string(),
        };
        let stats = topic_stats(adapter, Some(&rules), input).await.unwrap();
        let define = json!({"queue": "emails", "config": stats.config});
        let back: DefineQueueInput = serde_json::from_value(define).unwrap();
        assert_eq!(back.config, rules);
    }

    #[tokio::test]
    async fn dlq_topics_only_includes_topics_with_positive_dlq_depth() {
        let (adapter, mock) = adapter();
        *mock.list_topics_result.lock().unwrap() = Some(Ok(vec![
            AdapterTopicInfo {
                name: "demo".to_string(),
                depth: 0,
            },
            AdapterTopicInfo {
                name: "empty".to_string(),
                depth: 0,
            },
        ]));
        // dlq_count is called once per topic in list order; queue the "demo"
        // answer first, then "empty"'s.
        *mock.dlq_count_result.lock().unwrap() = Some(Ok(1));
        let result = dlq_topics(adapter.clone()).await.unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].topic, "demo");
        assert_eq!(result[0].message_count, 1);
        assert_eq!(result[0].broker_type, "mock");
    }

    #[tokio::test]
    async fn dlq_browse_returns_messages() {
        let (adapter, mock) = adapter();
        *mock.dlq_messages_result.lock().unwrap() =
            Some(Ok(vec![job_value("m1", json!({"dead": true}), 1)]));
        let messages = dlq_messages(
            adapter,
            DlqMessagesInput {
                topic: "demo".to_string(),
                offset: 0,
                limit: 50,
            },
        )
        .await
        .unwrap();
        assert_eq!(messages[0].id, "m1");
        assert_eq!(messages[0].retries, 1);
        assert_eq!(
            mock.calls(),
            vec![Call::DlqMessages {
                topic: "demo".to_string(),
                count: 50,
            }]
        );
    }

    #[tokio::test]
    async fn dlq_browse_preserves_normalized_messages() {
        let (adapter, mock) = adapter();
        *mock.dlq_messages_result.lock().unwrap() = Some(Ok(vec![json!({
            "id": "m1",
            "payload": {"dead": true},
            "error": "Function tax::process exhausted retries",
            "failed_at": 123,
            "retries": 1,
            "size_bytes": 13
        })]));

        let messages = dlq_messages(
            adapter,
            DlqMessagesInput {
                topic: "__fn_queue::tax-returns".to_string(),
                offset: 0,
                limit: 50,
            },
        )
        .await
        .unwrap();

        assert_eq!(
            messages,
            vec![DlqMessage {
                id: "m1".to_string(),
                payload: json!({"dead": true}),
                error: "Function tax::process exhausted retries".to_string(),
                failed_at: 123,
                retries: 1,
                size_bytes: 13,
                sent_at: None,
                tries: vec![],
            }]
        );
    }

    #[tokio::test]
    async fn a_dead_letter_says_when_it_was_sent_and_why_each_try_failed() {
        let (adapter, mock) = adapter();
        let tries = [(1_000, 30, "no reply"), (11_100, 20, "refused")]
            .map(|(at, took_ms, error)| json!({"at": at, "took_ms": took_ms, "error": error}));
        let mut job = job_value("m1", json!({"to": "lia"}), 2);
        job["enqueued_at_ms"] = json!(900);
        let old = job.clone();
        job["tries"] = json!(tries);
        *mock.dlq_messages_result.lock().unwrap() = Some(Ok(vec![job, old]));
        let messages = dlq_messages(
            adapter,
            DlqMessagesInput {
                topic: "demo".to_string(),
                offset: 0,
                limit: 50,
            },
        )
        .await
        .unwrap();
        let [message, old] = messages.as_slice() else {
            panic!("{messages:?}");
        };
        assert_eq!((message.sent_at, message.failed_at), (Some(900), 11_120));
        assert_eq!(message.error, "refused");
        assert_eq!(serde_json::to_value(&message.tries).unwrap(), json!(tries));
        // From before they were kept: as it was, and no field that pretends.
        assert_eq!(old.error, "function call failed");
        assert_eq!((old.sent_at, old.failed_at), (Some(900), 900));
        assert!(serde_json::to_value(old).unwrap().get("tries").is_none());
    }

    #[tokio::test]
    async fn waiting_and_replace_are_refused_by_an_adapter_without_them() {
        let (adapter, _mock) = adapter();
        let input = json!({"queue": "demo", "limit": 5});
        let err = waiting(adapter.clone(), serde_json::from_value(input).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("mock adapter"), "{err}");
        let input = json!({"queue": "demo", "message_id": "m1", "data": 1});
        let err = replace(adapter, None, serde_json::from_value(input).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("in one step"), "{err}");
    }

    /// Without its group a FIFO message would be dead-lettered as it is taken.
    #[tokio::test]
    async fn a_replaced_message_of_a_fifo_queue_keeps_a_group() {
        let (adapter, _mock) = adapter();
        let rules = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            message_group_field: Some("to".to_string()),
            ..FunctionQueueConfig::default()
        };
        for data in [json!({}), json!({"to": ""}), json!({"to": null}), json!(1)] {
            let input = ReplaceInput {
                queue: "emails".to_string(),
                message_id: "m1".to_string(),
                data,
            };
            let err = replace(adapter.clone(), Some(&rules), input)
                .await
                .unwrap_err();
            assert!(err.to_string().contains("'to'"), "{err}");
        }
    }

    #[tokio::test]
    async fn dlq_messages_rejects_empty_topic() {
        let (adapter, _mock) = adapter();
        let err = dlq_messages(
            adapter,
            DlqMessagesInput {
                topic: String::new(),
                offset: 0,
                limit: 50,
            },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("topic"));
    }
}

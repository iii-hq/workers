//! Queue and DLQ service function registration.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::fx::{Commutative, Delete, Fx, Idempotent, Read, Write};
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::adapter::{Found, FunctionQueueConfig, LOOK, LookedAt, QueueAdapter, SwappableAdapter};
use crate::adapters::builtin::is_envelope;
use crate::cut::{Cut, shorten};
use crate::fx::Jobs;
use crate::runtime::{DefineQueueInput, EnqueueInput, FunctionQueueRuntime};
use crate::steps::Steps;
use crate::store::{Job, Look, Waiting};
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
// there. The names above stay for everyone who has them. A call through a
// queue has no second name: it runs any function, and a guard that lists the
// ones it knows (an fp or a mesh of another version) would let a new one pass.
pub const QUEUE_TOPICS_FN_ID: &str = "queue::topics";
pub const QUEUE_STATS_FN_ID: &str = "queue::stats";
pub const QUEUE_DEAD_FN_ID: &str = "queue::dead";
pub const QUEUE_FIND_FN_ID: &str = "queue::find";
pub const QUEUE_REDRIVE_FN_ID: &str = "queue::redrive";
pub const QUEUE_REDRIVE_MESSAGE_FN_ID: &str = "queue::redrive-message";
pub const QUEUE_REDRIVE_MESSAGES_FN_ID: &str = "queue::redrive-messages";
pub const QUEUE_DISCARD_FN_ID: &str = "queue::discard";
pub const QUEUE_DISCARD_MESSAGES_FN_ID: &str = "queue::discard-messages";
pub const QUEUE_PUBLISH_FN_ID: &str = "queue::publish";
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

/// The most ids one call takes.
pub const MAX_MESSAGE_IDS: usize = 300;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MessagesInput {
    #[serde(alias = "topic")]
    pub queue: String,
    /// The dead letters' ids, as `queue::dead` gives them: 1 to 300, in the
    /// order to do it.
    pub message_ids: Vec<String>,
    /// How long it may look for them, in ms: 10,000 when absent, at most
    /// 100,000. Only RabbitMQ takes any time, with many dead letters.
    #[serde(default)]
    pub max_ms: Option<u64>,
}

/// The time was over before the end of the dead letters was reached.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct NotFoundYet {
    /// The ones that may still be there.
    pub message_ids: Vec<String>,
    /// So many were looked at, from the first.
    pub looked_at: u64,
    /// About how many there are.
    pub of: u64,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct RedriveMessagesResult {
    pub queue: String,
    /// The ones that went back in line, in that order.
    pub redriven: Vec<String>,
    /// The ones that were not among the dead letters any more: nothing was
    /// done to them.
    pub gone: Vec<String>,
    /// The ones that were not found in time; absent when all were looked for
    /// to the end. Nothing was done to them. The same call with a larger
    /// `max_ms` looks further.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_found_yet: Option<NotFoundYet>,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct DiscardMessagesResult {
    pub queue: String,
    /// The ones that were deleted.
    pub discarded: Vec<String>,
    /// The ones that were not among the dead letters any more: nothing was
    /// done to them.
    pub gone: Vec<String>,
    /// The ones that were not found in time; absent when all were looked for
    /// to the end. Nothing was done to them. The same call with a larger
    /// `max_ms` looks further.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_found_yet: Option<NotFoundYet>,
}

/// Acknowledgement type for `iii::durable::publish`. A message the transport
/// took returns `null` on the wire (engine parity — the builtin returns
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
    /// When `dlq_depth` was counted, epoch ms, where it can't be counted now:
    /// on RabbitMQ, while something goes through the dead letters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dlq_counted_at: Option<u64>,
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

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DeadInput {
    #[serde(alias = "queue")]
    pub topic: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "default_dlq_limit")]
    pub limit: u64,
    /// Stops before the answer is larger than this many bytes, but never
    /// before the first message: fewer than `limit` doesn't mean they ended.
    #[serde(default)]
    pub max_bytes: Option<u64>,
    /// `false` leaves out what each one holds: when they were sent and why
    /// they gave up is all there is then.
    #[serde(default = "yes")]
    pub payloads: bool,
    /// `true`: of a message that holds a lot, only the start, and `cut` says
    /// of what. Enough to show it, not to send it on.
    #[serde(default)]
    pub shorten: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FindInput {
    #[serde(alias = "queue")]
    pub topic: String,
    /// The dead letters' ids, as `queue::dead` gives them: 1 to 300.
    pub message_ids: Vec<String>,
    /// As in `queue::redrive-messages`.
    #[serde(default)]
    pub max_ms: Option<u64>,
    /// These three as in `queue::dead`.
    #[serde(default)]
    pub max_bytes: Option<u64>,
    #[serde(default = "yes")]
    pub payloads: bool,
    #[serde(default)]
    pub shorten: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
pub struct FindResult {
    /// The ones that are there, the oldest first. With `max_bytes` not always
    /// all of them.
    pub messages: Vec<DeadMessage>,
    /// The ones that are not there any more.
    pub gone: Vec<String>,
    /// As in `queue::redrive-messages`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_found_yet: Option<NotFoundYet>,
}

fn yes() -> bool {
    true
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
    /// What is changed in it. Everything else goes back as it is stored.
    pub changes: Vec<Change>,
}

/// One value of a message's data, put in place of what is there.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Change {
    /// Where, from the data the function gets (a named queue's messages are
    /// in an envelope: from its `data`): a field's name, or an item's place in
    /// a list from 0. Empty: the whole data. A field that is not there is
    /// added; whatever it is in has to be there.
    pub path: Vec<Step>,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum Step {
    Item(u64),
    Field(String),
}

#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq, Eq)]
pub struct ReplaceResult {
    pub queue: String,
    pub message_id: String,
    /// `false`: it was not among the dead letters any more, and nothing
    /// changed.
    pub replaced: bool,
}

/// A message that gave up, as `queue::dead` answers it: a [`DlqMessage`]
/// whose payload can be left out.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct DeadMessage {
    pub id: String,
    /// What it holds; absent when the call asked for none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// What of `payload` is here only from its start, as the call asked for;
    /// absent when all of it is here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cut: Vec<Cut>,
    /// The function a named queue's message calls, when its payload, which
    /// says so, was left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_id: Option<String>,
    /// Why its last delivery failed, or that it did when that was not kept.
    pub error: String,
    /// When it gave up, or when it was sent for one without `tries`.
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

impl DeadMessage {
    fn new(mut message: DlqMessage, payload: bool, short: bool) -> Self {
        let (payload, cut) = for_a_reply(&mut message.payload, payload, short);
        let function_id = (!payload && is_envelope(&message.payload))
            .then(|| message.payload["function_id"].as_str().map(str::to_owned))
            .flatten();
        Self {
            id: message.id,
            payload: payload.then_some(message.payload),
            cut,
            function_id,
            error: message.error,
            failed_at: message.failed_at,
            retries: message.retries,
            size_bytes: message.size_bytes,
            sent_at: message.sent_at,
            tries: message.tries,
        }
    }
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
    /// As in `queue::dead`: of one that holds a lot, only the start.
    #[serde(default)]
    pub shorten: bool,
    /// Only the ones with these ids (at most 300), wherever they are in the
    /// line: `limit` doesn't count then, and `running` has only these too.
    /// One that is in neither doesn't wait and doesn't run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_ids: Vec<String>,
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
    /// of the running ones ends, or somebody runs its function.
    pub next_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// What of `payload` is here only from its start, as the call asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cut: Vec<Cut>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct WaitingOutput {
    pub queue: String,
    /// The ids of the ones that run, at most 200: their function is called and
    /// did not answer yet.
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
    // Asked only for the names an fp may not know. Every fp refuses the older
    // ones for what they begin with.
    steps: Steps,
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
        )
        .metadata(json!({ "title": "Set the rules of a queue" })),
    );

    let enqueue_runtime = runtime.clone();
    project_iii.register_function(
        ENQUEUE_FUNCTION_FN_ID,
        RegisterFunction::new_async(move |input: EnqueueInput| {
            let runtime = enqueue_runtime.clone();
            async move { runtime.enqueue(input).await }
        })
        .description("Internal provider for CallAction::Enqueue. Data is nested at most 122 levels")
        .metadata(json!({ "title": "Call a function through a queue" })),
    );

    let publish_adapter = adapter.clone();
    project_iii.register_function(
        PUBLISH_FN_ID,
        RegisterFunction::new_async(move |input: PublishInput| {
            let adapter = publish_adapter.clone();
            async move { publish(adapter, input).await }
        })
        .description("Enqueue a message onto a queue topic. Data is nested at most 122 levels")
        .metadata(json!({ "title": "Send a message to a topic" })),
    );
    let (publish_runtime, publish_steps) = (runtime.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_PUBLISH_FN_ID,
        RegisterFunction::new_async(move |input: PublishInput| {
            let (runtime, steps) = (publish_runtime.clone(), publish_steps.clone());
            async move {
                steps.refuse(QUEUE_PUBLISH_FN_ID).await?;
                runtime.publish(input).await
            }
        })
        .description(
            "Send a message to everyone who listens to a topic. Writes: each listener is \
             called. A named queue is no topic: it is refused. Wait for the answer: when the \
             caller leaves before, the message may not be stored. iii::durable::publish \
             stores it. Data is nested at most 122 levels",
        )
        .metadata(json!({ "title": "Send a message to a topic" })),
    );

    // The three older ids reach no more than the listeners, and refuse no step.
    let own_adapter = adapter.clone();
    project_iii.register_function(
        REDRIVE_FN_ID,
        RegisterFunction::new_async(move |input: RedriveInput| {
            let adapter = own_adapter.clone();
            async move { redrive(adapter, Scope::Listened, input).await }
        })
        .description("Redrive all DLQ messages back to the main queue")
        .metadata(json!({ "title": "Put back all that gave up in a queue" })),
    );

    let (own_adapter, own_steps) = (adapter.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_REDRIVE_FN_ID,
        RegisterFunction::new_async(move |input: RedriveInput| {
            let (adapter, steps) = (own_adapter.clone(), own_steps.clone());
            async move {
                steps.refuse(QUEUE_REDRIVE_FN_ID).await?;
                redrive(adapter, Scope::All, input).await
            }
        })
        .description(
            "Put back every message of a queue that gave up. Writes: each is tried again from \
             the first try",
        )
        .metadata(json!({ "title": "Put back all that gave up in a queue" })),
    );

    let own_adapter = adapter.clone();
    project_iii.register_function(
        REDRIVE_MESSAGE_FN_ID,
        RegisterFunction::new_async(move |input: RedriveSingleInput| {
            let adapter = own_adapter.clone();
            async move { redrive_message(adapter, Scope::Listened, input).await }
        })
        .description("Redrive a single DLQ message by ID back to the main queue")
        .metadata(json!({ "title": "Put back one message that gave up" })),
    );

    let (own_adapter, own_steps) = (adapter.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_REDRIVE_MESSAGE_FN_ID,
        RegisterFunction::new_async(move |input: RedriveSingleInput| {
            let (adapter, steps) = (own_adapter.clone(), own_steps.clone());
            async move {
                steps.refuse(QUEUE_REDRIVE_MESSAGE_FN_ID).await?;
                redrive_message(adapter, Scope::All, input).await
            }
        })
        .description(
            "Put back one message that gave up. Writes: it is tried again from the first try",
        )
        .metadata(json!({ "title": "Put back one message that gave up" })),
    );

    let own_adapter = adapter.clone();
    project_iii.register_function(
        DISCARD_MESSAGE_FN_ID,
        RegisterFunction::new_async(move |input: RedriveSingleInput| {
            let adapter = own_adapter.clone();
            async move { discard_message(adapter, Scope::Listened, input).await }
        })
        // No law, here and in `queue::discard`: on RabbitMQ a second call
        // removes the copy of the job in the DLQ of another subscription.
        .description("Discard (purge) a single DLQ message by ID")
        .metadata(json!({ "title": "Throw away one message that gave up" })),
    );

    let (own_adapter, own_steps) = (adapter.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_DISCARD_FN_ID,
        RegisterFunction::new_async(move |input: RedriveSingleInput| {
            let (adapter, steps) = (own_adapter.clone(), own_steps.clone());
            async move {
                steps.refuse(QUEUE_DISCARD_FN_ID).await?;
                discard_message(adapter, Scope::All, input).await
            }
        })
        .description(
            "Throw away one message that gave up, for good. Writes: it cannot be brought back",
        )
        .metadata(json!({ "title": "Throw away one message that gave up" })),
    );

    let (many_adapter, many_steps) = (adapter.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_REDRIVE_MESSAGES_FN_ID,
        RegisterFunction::new_async(move |input: MessagesInput| {
            let (adapter, steps) = (many_adapter.clone(), many_steps.clone());
            async move {
                steps.refuse(QUEUE_REDRIVE_MESSAGES_FN_ID).await?;
                redrive_messages(adapter, input).await
            }
        })
        .description(
            "Put back up to 300 messages that gave up, in the order given. Writes: each is \
             tried again from the first try. Answers which went and which were gone",
        )
        .metadata(json!({ "title": "Put back the messages you pick" })),
    );
    let (many_adapter, many_steps) = (adapter.clone(), steps.clone());
    project_iii.register_function(
        QUEUE_DISCARD_MESSAGES_FN_ID,
        RegisterFunction::new_async(move |input: MessagesInput| {
            let (adapter, steps) = (many_adapter.clone(), many_steps.clone());
            async move {
                steps.refuse(QUEUE_DISCARD_MESSAGES_FN_ID).await?;
                discard_messages(adapter, input).await
            }
        })
        .description(
            "Throw away up to 300 messages that gave up, for good. Writes: they cannot be \
             brought back. Answers which went and which were gone",
        )
        .metadata(json!({ "title": "Throw away the messages you pick" })),
    );

    let (replace_adapter, replace_steps) = (adapter.clone(), steps.clone());
    let replace_runtime = runtime.clone();
    project_iii.register_function(
        QUEUE_REPLACE_FN_ID,
        RegisterFunction::new_async(move |input: ReplaceInput| {
            let (adapter, steps) = (replace_adapter.clone(), replace_steps.clone());
            let runtime = replace_runtime.clone();
            async move {
                steps.refuse(QUEUE_REPLACE_FN_ID).await?;
                let config = runtime.config_snapshot().await;
                replace(adapter, config.queue_configs.get(&input.queue), input).await
            }
        })
        .description(
            "Put back one message that gave up with some of its data changed, in one step. \
             Writes: the values it had are gone, and it is tried again from the first try. Data is \
             nested at most 122 levels",
        )
        .metadata(json!({ "title": "Fix a message and put it back" })),
    );

    // One statement for each id: a law goes on the registration of one function.
    let list_adapter = adapter.clone();
    project_iii.register_function(
        LIST_TOPICS_FN_ID,
        RegisterFunction::new_async(move |_input: ListTopicsInput| {
            let adapter = list_adapter.clone();
            async move { list_topics(adapter).await }
        })
        .description("List all queue topics with their broker type")
        .metadata(json!({ "title": "List the queues and topics" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );
    let topics_adapter = adapter.clone();
    project_iii.register_function(
        QUEUE_TOPICS_FN_ID,
        RegisterFunction::new_async(move |_input: ListTopicsInput| {
            let adapter = topics_adapter.clone();
            async move { list_topics(adapter).await }
        })
        .description("The queues and topics there are, with their broker type. Read-only")
        .metadata(json!({ "title": "List the queues and topics" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );

    let (topic_stats_adapter, topic_stats_runtime) = (adapter.clone(), runtime.clone());
    project_iii.register_function(
        TOPIC_STATS_FN_ID,
        RegisterFunction::new_async(move |input: TopicStatsInput| {
            let (adapter, runtime) = (topic_stats_adapter.clone(), topic_stats_runtime.clone());
            async move {
                let config = runtime.config_snapshot().await;
                topic_stats(adapter, config.queue_configs.get(&input.topic), input).await
            }
        })
        .description("Get queue depth, delivered and failed counts for a topic")
        .metadata(json!({ "title": "See what waits and gave up in a queue" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );
    let (stats_adapter, stats_runtime) = (adapter.clone(), runtime.clone());
    project_iii.register_function(
        QUEUE_STATS_FN_ID,
        RegisterFunction::new_async(move |input: TopicStatsInput| {
            let (adapter, runtime) = (stats_adapter.clone(), stats_runtime.clone());
            async move {
                let config = runtime.config_snapshot().await;
                topic_stats(adapter, config.queue_configs.get(&input.topic), input).await
            }
        })
        .description(
            "What waits in a queue, what gave up, what it did so far and its rules. Read-only",
        )
        .metadata(json!({ "title": "See what waits and gave up in a queue" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );

    let dlq_topics_adapter = adapter.clone();
    project_iii.register_function(
        DLQ_TOPICS_FN_ID,
        RegisterFunction::new_async(move |_input: DlqTopicsInput| {
            let adapter = dlq_topics_adapter.clone();
            async move { dlq_topics(adapter).await }
        })
        .description("List dead-letter (DLQ) topics with their message counts")
        .metadata(json!({ "title": "List the queues where messages gave up" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );

    let dlq_messages_adapter = adapter.clone();
    project_iii.register_function(
        DLQ_MESSAGES_FN_ID,
        RegisterFunction::new_async(move |input: DlqMessagesInput| {
            let adapter = dlq_messages_adapter.clone();
            async move { dlq_messages(adapter, input).await }
        })
        // No law: a look at a quorum DLQ puts what it saw behind the others.
        .description("Browse the dead-lettered (DLQ) messages of a queue")
        .metadata(json!({ "title": "See the messages that gave up, and why" })),
    );

    let dead_adapter = adapter.clone();
    project_iii.register_function(
        QUEUE_DEAD_FN_ID,
        RegisterFunction::new_async(move |input: DeadInput| {
            let adapter = dead_adapter.clone();
            async move { dead(adapter, input).await }
        })
        // No law, as for `engine::queue::dlq_messages`.
        .description(
            "The messages of a queue that gave up, whole, with why each try failed. Read-only, \
             and it can hold customers' data",
        )
        .metadata(json!({ "title": "See the messages that gave up, and why" })),
    );

    let find_adapter = adapter.clone();
    project_iii.register_function(
        QUEUE_FIND_FN_ID,
        RegisterFunction::new_async(move |input: FindInput| {
            let adapter = find_adapter.clone();
            async move { find(adapter, input).await }
        })
        // No law, as for `engine::queue::dlq_messages`.
        .description(
            "The messages with these ids among the ones that gave up, wherever they are in the \
             list. Read-only, and it can hold customers' data",
        )
        .metadata(json!({ "title": "Find messages that gave up by their ids" })),
    );

    project_iii.register_function(
        QUEUE_WAITING_FN_ID,
        RegisterFunction::new_async(move |input: WaitingInput| {
            let (adapter, steps) = (adapter.clone(), steps.clone());
            async move {
                steps.refuse(QUEUE_WAITING_FN_ID).await?;
                waiting(adapter, input).await
            }
        })
        .description(
            "Which messages wait in a queue, when each is tried next, and how many run now. \
             Read-only; with `payloads` it can hold customers' data",
        )
        .metadata(json!({ "title": "See which messages wait in a queue" }))
        .fx::<Idempotent>()
        .fx::<Commutative>(),
    );
}

/// `name` is a named queue, and what is published there runs nothing.
pub(crate) fn not_a_topic(name: &str) -> Error {
    Error::Handler(format!(
        "'{name}' is a named queue, not a topic: a message published to it names no function \
         to run. Call the function itself, through the queue: CallAction.Enqueue({{ queue: \
         '{name}' }})"
    ))
}

/// Publishes to a topic. One that is only a named queue is refused: nobody
/// would ever get the message.
pub async fn publish(
    adapter: Arc<SwappableAdapter>,
    input: PublishInput,
) -> Result<Option<PublishAck>, Error> {
    if input.topic.is_empty() {
        return Err(Error::Handler("Topic is not set".to_string()));
    }
    if adapter.is_only_a_queue(&input.topic).await {
        return Err(not_a_topic(&input.topic));
    }
    check_depth(&input.data).map_err(handler_error)?;
    adapter
        .enqueue(&input.topic, input.data, None, None)
        .fx::<Write<Jobs>>()
        .await
        .map_err(|e| Error::Handler(format!("{e:#}")))?;
    // Always `None` → `null` on the wire, matching the engine builtin's
    // `Success(None)`. The `PublishAck` type only exists to keep the
    // registered response schema typed.
    Ok(None)
}

/// What a call by topic reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// The queues of whoever listens to it now: the older ids.
    Listened,
    /// Those, and what the store still holds for subscribers that are gone.
    All,
}

/// The names the adapter's calls take for `topic`: itself first.
async fn places(adapter: &SwappableAdapter, scope: Scope, topic: &str) -> Vec<String> {
    let mut places = vec![topic.to_string()];
    if scope == Scope::All {
        let left = adapter.left_behind().await.fx::<Read<Jobs>>();
        places.extend(
            left.into_iter()
                .filter(|left| left.topic == topic && left.queue != topic)
                .map(|left| left.queue),
        );
    }
    places
}

/// How deep a job's data can be nested. The store file, the delivery and the
/// replies each put a few levels around it, and their readers take 127.
pub const MAX_DATA_DEPTH: usize = 122;

pub(crate) fn check_depth(data: &Value) -> anyhow::Result<()> {
    within_limit(depth_of(data))
}

fn within_limit(depth: usize) -> anyhow::Result<()> {
    anyhow::ensure!(
        depth <= MAX_DATA_DEPTH,
        "data is nested {depth} levels deep; a job takes at most {MAX_DATA_DEPTH}"
    );
    Ok(())
}

/// serde_json, with its `raw_value` feature, does not read an object that
/// begins with this key as an object.
const RESERVED_KEY: &str = "$serde_json::private::RawValue";

/// The arrays and objects around the innermost value.
fn depth_of(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth_of).max().unwrap_or(0),
        Value::Object(fields) => 1 + fields.values().map(depth_of).max().unwrap_or(0),
        _ => 0,
    }
}

/// A store file can hold deeper data than a job takes now; a reply with it
/// could not be read, so it goes without it. The data of a named queue's
/// message is one level further in, in its envelope.
fn fits_a_reply(payload: &Value) -> bool {
    depth_of(payload) <= MAX_DATA_DEPTH + 1
}

/// Whether a reply has the payload, shortened when `short`, and what was cut
/// from it: nothing when the reply goes without it.
fn for_a_reply(payload: &mut Value, wanted: bool, short: bool) -> (bool, Vec<Cut>) {
    let cut = match wanted && short {
        true => shorten(payload),
        false => Vec::new(),
    };
    match wanted && fits_a_reply(payload) {
        true => (true, cut),
        false => (false, Vec::new()),
    }
}

fn handler_error(error: anyhow::Error) -> Error {
    Error::Handler(format!("{error:#}"))
}

pub async fn redrive(
    adapter: Arc<SwappableAdapter>,
    scope: Scope,
    input: RedriveInput,
) -> Result<RedriveResult, Error> {
    if input.queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    let mut redriven = 0;
    for place in places(&adapter, scope, &input.queue).await {
        redriven += adapter
            .redrive_dlq(&place)
            .await
            .fx::<Read<Jobs>>()
            .fx::<Write<Jobs>>()
            .map_err(handler_error)?;
    }
    Ok(RedriveResult {
        queue: input.queue,
        redriven,
    })
}

pub async fn redrive_message(
    adapter: Arc<SwappableAdapter>,
    scope: Scope,
    input: RedriveSingleInput,
) -> Result<RedriveSingleResult, Error> {
    validate_single_input(&input)?;
    let mut found = false;
    for place in places(&adapter, scope, &input.queue).await {
        found = adapter
            .redrive_dlq_message(&place, &input.message_id)
            .await
            .fx::<Read<Jobs>>()
            .fx::<Write<Jobs>>()
            .map_err(handler_error)?;
        if found {
            break;
        }
    }
    Ok(RedriveSingleResult {
        queue: input.queue,
        message_id: input.message_id,
        redriven: u64::from(found),
    })
}

pub async fn discard_message(
    adapter: Arc<SwappableAdapter>,
    scope: Scope,
    input: RedriveSingleInput,
) -> Result<RedriveSingleResult, Error> {
    validate_single_input(&input)?;
    let mut found = false;
    for place in places(&adapter, scope, &input.queue).await {
        found = adapter
            .discard_dlq_message(&place, &input.message_id)
            .await
            .fx::<Read<Jobs>>()
            .fx::<Delete<Jobs>>()
            .fx::<Write<Jobs>>() // the builtin store journals the discard
            .map_err(handler_error)?;
        if found {
            break;
        }
    }
    Ok(RedriveSingleResult {
        queue: input.queue,
        message_id: input.message_id,
        redriven: u64::from(found),
    })
}

/// Puts back the messages with these ids, in this order.
pub async fn redrive_messages(
    adapter: Arc<SwappableAdapter>,
    input: MessagesInput,
) -> Result<RedriveMessagesResult, Error> {
    let mut search = Search::new(message_ids(&input.queue, &input.message_ids)?, input.max_ms);
    let mut redriven = Vec::new();
    for place in places(&adapter, Scope::All, &input.queue).await {
        if search.left.is_empty() {
            break;
        }
        let went = adapter
            .redrive_dlq_messages(&place, &search.left, search.time_left())
            .await
            .fx::<Read<Jobs>>()
            .fx::<Write<Jobs>>()
            .map_err(handler_error)?;
        redriven.extend(search.found(went, |id| id));
    }
    let (gone, not_found_yet) = search.end();
    Ok(RedriveMessagesResult {
        queue: input.queue,
        redriven,
        gone,
        not_found_yet,
    })
}

/// Deletes the messages with these ids.
pub async fn discard_messages(
    adapter: Arc<SwappableAdapter>,
    input: MessagesInput,
) -> Result<DiscardMessagesResult, Error> {
    let mut search = Search::new(message_ids(&input.queue, &input.message_ids)?, input.max_ms);
    let mut discarded = Vec::new();
    for place in places(&adapter, Scope::All, &input.queue).await {
        if search.left.is_empty() {
            break;
        }
        let went = adapter
            .discard_dlq_messages(&place, &search.left, search.time_left())
            .await
            .fx::<Read<Jobs>>()
            .fx::<Delete<Jobs>>()
            .fx::<Write<Jobs>>() // the builtin store journals the discard
            .map_err(handler_error)?;
        discarded.extend(search.found(went, |id| id));
    }
    let (gone, not_found_yet) = search.end();
    Ok(DiscardMessagesResult {
        queue: input.queue,
        discarded,
        gone,
        not_found_yet,
    })
}

/// The most a search by id may take: an app waits two minutes for its answer.
const LONGEST_LOOK: Duration = Duration::from_secs(100);

/// A search by id through all the places a queue's dead letters are in.
struct Search {
    /// The ones that were not found.
    left: Vec<String>,
    until: Instant,
    /// How far it came in the places it did not get through.
    short: Option<LookedAt>,
}

impl Search {
    fn new(left: Vec<String>, max_ms: Option<u64>) -> Self {
        let within = max_ms.map_or(LOOK, Duration::from_millis);
        Self {
            left,
            until: Instant::now() + within.min(LONGEST_LOOK),
            short: None,
        }
    }

    fn time_left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// Notes what one place had.
    fn found<T>(&mut self, there: Found<T>, id: impl Fn(&T) -> &str) -> Vec<T> {
        self.left
            .retain(|left| !there.found.iter().any(|found| id(found) == left));
        if let Some(LookedAt { looked_at, of }) = there.short {
            let short = self.short.get_or_insert(LookedAt {
                looked_at: 0,
                of: 0,
            });
            short.looked_at += looked_at;
            short.of += of;
        }
        there.found
    }

    /// The ones that are gone, or the ones that may still be there.
    fn end(self) -> (Vec<String>, Option<NotFoundYet>) {
        match self.short {
            Some(LookedAt { looked_at, of }) if !self.left.is_empty() => {
                let not_found_yet = NotFoundYet {
                    message_ids: self.left,
                    looked_at,
                    of,
                };
                (Vec::new(), Some(not_found_yet))
            }
            _ => (self.left, None),
        }
    }
}

/// The ids asked for, once each.
fn message_ids(queue: &str, asked: &[String]) -> Result<Vec<String>, Error> {
    if queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    if asked.is_empty() || asked.len() > MAX_MESSAGE_IDS {
        return Err(Error::Handler(format!(
            "message_ids takes 1 to {MAX_MESSAGE_IDS} ids"
        )));
    }
    let mut ids: Vec<String> = Vec::with_capacity(asked.len());
    for id in asked {
        if id.is_empty() {
            return Err(Error::Handler("Message ID is required".to_string()));
        }
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    Ok(ids)
}

pub async fn list_topics(adapter: Arc<SwappableAdapter>) -> Result<Vec<TopicInfo>, Error> {
    let broker_type = adapter.current_name().await;
    let topics = adapter
        .list_topics()
        .await
        .fx::<Read<Jobs>>()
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
        .fx::<Read<Jobs>>()
        .map_err(|e| Error::Handler(e.to_string()))?;
    let dlq_depth = stats.known_dlq_depth().ok_or_else(|| {
        Error::Handler(
            "the dead letters are being gone through and can't be counted now".to_string(),
        )
    })?;
    Ok(TopicStatsOutput {
        depth: stats.depth,
        consumer_count: 0,
        dlq_depth,
        dlq_counted_at: stats.dlq_counted_at(),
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
        changes,
    } = input;
    validate_message(&queue, &message_id)?;
    if changes.is_empty() {
        return Err(Error::Handler("changes is required".to_string()));
    }
    // Without its group a FIFO message is dead-lettered without a try.
    let group = config
        .filter(|config| config.r#type == "fifo")
        .and_then(|config| config.message_group_field.as_deref());
    let fixed = |data: &Value| {
        let data = changed(data, &changes)?;
        check_depth(&data)?;
        if let Some(field) = group {
            let grouped = match data.get(field) {
                Some(Value::String(group)) => !group.is_empty(),
                Some(Value::Number(_)) => true,
                _ => false,
            };
            anyhow::ensure!(
                grouped,
                "queue '{queue}' runs in order by '{field}': it must be a non-empty string or a number"
            );
        }
        Ok(data)
    };
    let mut replaced = false;
    for place in places(&adapter, Scope::All, &queue).await {
        replaced = adapter
            .replace_dlq_message(&place, &message_id, &fixed)
            .await
            .fx::<Read<Jobs>>()
            .fx::<Write<Jobs>>()
            .map_err(handler_error)?;
        if replaced {
            break;
        }
    }
    Ok(ReplaceResult {
        queue,
        message_id,
        replaced,
    })
}

/// `data` with each change made, in order: what nobody named is as it was, a
/// number too large for a reader among them.
fn changed(data: &Value, changes: &[Change]) -> anyhow::Result<Value> {
    let mut data = data.clone();
    for Change { path, value } in changes {
        let reserved = |step: &Step| matches!(step, Step::Field(name) if name == RESERVED_KEY);
        anyhow::ensure!(!path.iter().any(reserved), "this key is reserved");
        // Before the value goes in: the next change can build on this one.
        within_limit(path.len() + depth_of(value))?;
        let Some((last, parents)) = path.split_last() else {
            data = value.clone();
            continue;
        };
        let mut place = &mut data;
        for step in parents {
            place = at(place, step).ok_or_else(|| missing(path))?;
        }
        match (place, last) {
            (Value::Object(fields), Step::Field(name)) => {
                fields.insert(name.clone(), value.clone());
            }
            (place, last) => *at(place, last).ok_or_else(|| missing(path))? = value.clone(),
        }
    }
    Ok(data)
}

fn at<'a>(value: &'a mut Value, step: &Step) -> Option<&'a mut Value> {
    match (value, step) {
        (Value::Object(fields), Step::Field(name)) => fields.get_mut(name),
        (Value::Array(items), Step::Item(place)) => items.get_mut(usize::try_from(*place).ok()?),
        _ => None,
    }
}

/// Names the place only: the message's values are nobody's to read in an error.
fn missing(path: &[Step]) -> anyhow::Error {
    let path: Vec<String> = path
        .iter()
        .map(|step| match step {
            Step::Item(place) => place.to_string(),
            Step::Field(name) => name.clone(),
        })
        .collect();
    anyhow::anyhow!("there is no '{}' in this message", path.join("."))
}

pub async fn waiting(
    adapter: Arc<SwappableAdapter>,
    input: WaitingInput,
) -> Result<WaitingOutput, Error> {
    if input.queue.is_empty() {
        return Err(Error::Handler("Queue name is required".to_string()));
    }
    let by_id = !input.message_ids.is_empty();
    if input.message_ids.len() > MAX_MESSAGE_IDS {
        return Err(Error::Handler(format!(
            "message_ids takes at most {MAX_MESSAGE_IDS} ids"
        )));
    }
    let look = match by_id {
        true => Look::Ids(&input.message_ids),
        false => Look::First(input.limit.min(MAX_WAITING) as usize),
    };
    let mut waiting = Waiting::default();
    for place in places(&adapter, Scope::All, &input.queue).await {
        let one = adapter.waiting(&place, look).await.fx::<Read<Jobs>>();
        let Some(one) = one else {
            let name = adapter.current_name().await;
            return Err(Error::Handler(format!(
                "the {name} adapter cannot say which messages wait without taking them"
            )));
        };
        waiting.running.extend(one.running);
        waiting.waiting += one.waiting;
        waiting.retrying += one.retrying;
        waiting.jobs.extend(one.jobs);
    }
    if by_id {
        waiting.running.retain(|id| input.message_ids.contains(id));
    }
    waiting.running.truncate(MAX_WAITING as usize);
    if let Look::First(limit) = look {
        waiting.jobs.truncate(limit);
    }
    Ok(WaitingOutput {
        queue: input.queue,
        running: waiting.running,
        waiting: waiting.waiting,
        retrying: waiting.retrying,
        messages: waiting
            .jobs
            .into_iter()
            .map(|mut job| {
                let (payload, cut) = for_a_reply(&mut job.payload, input.payloads, input.shorten);
                WaitingMessage {
                    id: job.id,
                    sent_at: job.enqueued_at_ms,
                    tries: job.attempts,
                    next_at: job.ready_at_ms,
                    payload: payload.then_some(job.payload),
                    cut,
                }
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
        .fx::<Read<Jobs>>()
        .map_err(|e| Error::Handler(e.to_string()))?;

    let mut dlq_topics = Vec::new();
    for topic in topics {
        let dlq_count = adapter
            .dlq_count(&topic.name)
            .await
            .fx::<Read<Jobs>>()
            .unwrap_or(0);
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
    let count = input.offset.saturating_add(input.limit);
    let values = adapter
        .dlq_peek(&input.topic, 0, count)
        .await
        .fx::<Read<Jobs>>()
        .map_err(|e| Error::Handler(e.to_string()))?;
    Ok(values
        .into_iter()
        .skip(input.offset as usize)
        .take(input.limit as usize)
        .filter_map(dlq_message)
        .map(|mut message| {
            if !fits_a_reply(&message.payload) {
                message.payload = Value::Null;
            }
            message
        })
        .collect())
}

/// The dead letters of a topic, also of the subscribers that are gone.
pub async fn dead(
    adapter: Arc<SwappableAdapter>,
    input: DeadInput,
) -> Result<Vec<DeadMessage>, Error> {
    if input.topic.is_empty() {
        return Err(Error::Handler("topic is required".to_string()));
    }
    let count = input.offset.saturating_add(input.limit) as usize;
    let mut values = Vec::new();
    for place in places(&adapter, Scope::All, &input.topic).await {
        if values.len() < count {
            let left = (count - values.len()) as u64;
            let more = adapter
                .dlq_peek(&place, 0, left)
                .await
                .fx::<Read<Jobs>>()
                .map_err(handler_error)?;
            values.extend(more);
        }
    }
    let page = values
        .into_iter()
        .skip(input.offset as usize)
        .take(input.limit as usize);
    let show = Show {
        max_bytes: input.max_bytes,
        payloads: input.payloads,
        shorten: input.shorten,
    };
    Ok(show.these(page))
}

/// The dead letters with these ids, wherever they are.
pub async fn find(adapter: Arc<SwappableAdapter>, input: FindInput) -> Result<FindResult, Error> {
    let mut search = Search::new(message_ids(&input.topic, &input.message_ids)?, input.max_ms);
    let mut values = Vec::new();
    for place in places(&adapter, Scope::All, &input.topic).await {
        if search.left.is_empty() {
            break;
        }
        let there = adapter
            .dlq_find(&place, &search.left, search.time_left())
            .await
            .fx::<Read<Jobs>>()
            .map_err(handler_error)?;
        values.extend(search.found(there, |value| value["id"].as_str().unwrap_or_default()));
    }
    let (gone, not_found_yet) = search.end();
    let show = Show {
        max_bytes: input.max_bytes,
        payloads: input.payloads,
        shorten: input.shorten,
    };
    Ok(FindResult {
        messages: show.these(values),
        gone,
        not_found_yet,
    })
}

/// How much of each dead letter an answer has.
struct Show {
    max_bytes: Option<u64>,
    payloads: bool,
    shorten: bool,
}

impl Show {
    fn these(&self, values: impl IntoIterator<Item = Value>) -> Vec<DeadMessage> {
        let mut room = self.max_bytes.unwrap_or(u64::MAX);
        let mut messages: Vec<DeadMessage> = Vec::new();
        for message in values.into_iter().filter_map(dlq_message) {
            let message = DeadMessage::new(message, self.payloads, self.shorten);
            if self.max_bytes.is_some() {
                let bytes = serde_json::to_vec(&message).map_or(0, |bytes| bytes.len() as u64);
                if bytes > room && !messages.is_empty() {
                    break;
                }
                room = room.saturating_sub(bytes);
            }
            messages.push(message);
        }
        messages
    }
}

fn dlq_message(value: Value) -> Option<DlqMessage> {
    match serde_json::from_value::<AdapterDlqMessage>(value).ok()? {
        AdapterDlqMessage::Normalized(message) => Some(message),
        AdapterDlqMessage::Job(job) => Some(dlq_message_from_job(job)),
    }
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
    use crate::store::{Counted, TopicStats};
    use crate::subscriber_config::SubscriberQueueConfig;
    use crate::test_invoker::{TestInvoker, test_invoker};
    use serde_json::json;
    use std::cmp::Reverse;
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
        enqueue_error: Option<&'static str>,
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
            self.calls.lock().unwrap().push(Call::Enqueue {
                topic: topic.to_string(),
                data,
            });
            match self.enqueue_error {
                Some(error) => Err(anyhow::anyhow!(error).context("the message was not stored")),
                None => Ok(()),
            }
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

        async fn dlq_find(
            &self,
            topic: &str,
            message_ids: &[String],
            _within: Duration,
        ) -> anyhow::Result<Found<Value>> {
            let mut all = self.dlq_peek(topic, 0, u64::MAX).await?;
            all.retain(|message| message_ids.iter().any(|id| message["id"] == **id));
            Ok(all.into())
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

        async fn dlq_peek(
            &self,
            topic: &str,
            _offset: u64,
            count: u64,
        ) -> anyhow::Result<Vec<Value>> {
            self.calls.lock().unwrap().push(Call::DlqMessages {
                topic: topic.to_string(),
                count: count as usize,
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

    #[allow(clippy::too_many_arguments)]
    #[async_trait::async_trait]
    impl crate::adapter::FunctionQueues for MockAdapter {
        async fn note_stage(&self, _: &str, _: u64, _: crate::adapter::Stage) {}

        #[allow(clippy::too_many_arguments)]
        async fn publish_to_function_queue(
            &self,
            _: &str,
            _: &str,
            _: serde_json::Value,
            _: &str,
            _: u32,
            _: u64,
            _: Option<String>,
            _: Option<String>,
            _: Option<String>,
            _: Option<u8>,
        ) -> anyhow::Result<()> {
            anyhow::bail!("function queue publishing is not supported by this adapter")
        }

        async fn setup_function_queue(
            &self,
            _: &str,
            _: &crate::adapter::FunctionQueueConfig,
        ) -> anyhow::Result<()> {
            Ok(())
        }

        async fn consume_function_queue(
            &self,
            _: &str,
            _: u32,
        ) -> anyhow::Result<tokio::sync::mpsc::Receiver<crate::adapter::QueueMessage>> {
            anyhow::bail!("function queue consumption is not supported by this adapter")
        }

        async fn stop_function_queue_consumer(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }

        async fn forget_function_queue(&self, _: &str) -> anyhow::Result<()> {
            Ok(())
        }

        async fn ack_function_queue(&self, _: &str, _: u64) -> anyhow::Result<()> {
            Ok(())
        }

        async fn nack_function_queue(&self, _: &str, _: u64, _: u32, _: u32) -> anyhow::Result<()> {
            Ok(())
        }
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
            written_by: None,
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

    struct NoInvoker;

    #[async_trait::async_trait]
    impl TestInvoker for NoInvoker {
        async fn call(&self, function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
            panic!("{function_id} was called")
        }
    }
    test_invoker!(NoInvoker);

    #[tokio::test]
    async fn publish_refuses_a_name_that_is_only_a_queue() {
        let store = Arc::new(crate::store::InMemoryStore::new());
        let builtin = crate::adapters::builtin::BuiltinAdapter::new(store, Arc::new(NoInvoker));
        let memory = crate::adapters::memory::MemoryAdapter::new(Arc::new(NoInvoker));
        let adapters: [Arc<dyn QueueAdapter>; 2] = [Arc::new(builtin), Arc::new(memory)];
        for adapter in adapters {
            let adapter = Arc::new(SwappableAdapter::new(adapter, "builtin"));
            let queues = adapter.current().await.function_queues().unwrap();
            queues
                .setup_function_queue("emails", &FunctionQueueConfig::default())
                .await
                .unwrap();
            let send = |topic: &str| {
                let input = PublishInput {
                    topic: topic.to_string(),
                    data: json!({"to": "x"}),
                };
                publish(adapter.clone(), input)
            };
            let refused = send("emails").await.unwrap_err().to_string();
            assert!(
                refused.contains("CallAction.Enqueue({ queue: 'emails' })"),
                "{refused}"
            );
            let depth = async |topic| adapter.topic_stats(topic).await.unwrap().depth;
            assert_eq!(depth("emails").await, 0);
            assert!(send("orders.created").await.is_ok());
            assert_eq!(depth("orders.created").await, 1);
        }
    }

    #[tokio::test]
    async fn publish_fails_when_the_message_was_not_stored() {
        let mock = Arc::new(MockAdapter {
            enqueue_error: Some("no space left on device"),
            ..MockAdapter::default()
        });
        let adapter = Arc::new(SwappableAdapter::new(mock.clone(), "mock"));
        let err = publish(
            adapter,
            PublishInput {
                topic: "demo".to_string(),
                data: Value::Null,
            },
        )
        .await
        .unwrap_err();
        // The whole chain: what did not happen, and why.
        let message = err.to_string();
        assert!(message.contains("was not stored"), "{message}");
        assert!(message.contains("no space left on device"), "{message}");
        assert_eq!(mock.calls().len(), 1);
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
            Scope::Listened,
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
            Scope::Listened,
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
            Scope::Listened,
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
            Scope::Listened,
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
            ..TopicStats::default()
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
        assert_eq!(stats.dlq_counted_at, None);

        // Counted before, or never: a number says which, or there is none.
        let counted = |dlq_counted| {
            Some(Ok(TopicStats {
                dlq_depth: 7,
                dlq_counted,
                ..TopicStats::default()
            }))
        };
        *_mock.topic_stats_result.lock().unwrap() = counted(Counted::At(Reverse(1_000)));
        let stats = topic_stats(adapter.clone(), None, demo()).await.unwrap();
        assert_eq!((stats.dlq_depth, stats.dlq_counted_at), (7, Some(1_000)));
        *_mock.topic_stats_result.lock().unwrap() = counted(Counted::Never);
        assert!(topic_stats(adapter.clone(), None, demo()).await.is_err());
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
        let input =
            json!({"queue": "demo", "message_id": "m1", "changes": [{"path": [], "value": 1}]});
        let err = replace(adapter, None, serde_json::from_value(input).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("in one step"), "{err}");
    }

    fn changes(value: Value) -> Vec<Change> {
        serde_json::from_value(value).unwrap()
    }

    /// What is not named stays exactly as it is stored: a reader that holds
    /// numbers as doubles never sends the others back.
    #[test]
    fn a_change_touches_only_what_it_names() {
        let was = json!({
            "to": "casa-lume",
            "account_id": 1_234_567_890_123_456_789_u64,
            "items": [{"sku": 1, "n": 2}, {"sku": 9_007_199_254_740_993_u64}],
        });
        let now = changed(
            &was,
            &changes(json!([
                {"path": ["to"], "value": "casa-lume.com.br"},
                {"path": ["items", 0, "n"], "value": 3},
                {"path": ["locale"], "value": "pt-BR"},
            ])),
        )
        .unwrap();
        assert_eq!(
            now,
            json!({
                "to": "casa-lume.com.br",
                "account_id": 1_234_567_890_123_456_789_u64,
                "items": [{"sku": 1, "n": 3}, {"sku": 9_007_199_254_740_993_u64}],
                "locale": "pt-BR",
            })
        );
        let whole = changed(&was, &changes(json!([{"path": [], "value": "text"}])));
        assert_eq!(whole.unwrap(), json!("text"));
    }

    #[test]
    fn a_change_of_what_is_not_there_is_refused() {
        let was = json!({"to": "lia", "items": [1]});
        for path in [
            json!(["data", "to"]),
            json!(["items", 1]),
            json!(["to", "x"]),
            json!(["items", "x"]),
            json!([0]),
        ] {
            let error = changed(&was, &changes(json!([{"path": path, "value": 1}]))).unwrap_err();
            assert!(error.to_string().contains("there is no"), "{error}");
            assert!(!error.to_string().contains("lia"), "{error}");
        }
    }

    /// Three listeners' dead letters: one listens to `orders`, one did.
    async fn orders() -> (
        Arc<crate::store::InMemoryStore>,
        Arc<SwappableAdapter>,
        Vec<String>,
    ) {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::{InMemoryStore, QueueStore};

        let store = Arc::new(InMemoryStore::new());
        let mut ids = Vec::new();
        for (queue, n) in [("orders::observer:here", 1), ("orders::observer:gone", 2)] {
            for _ in 0..n {
                let payload = json!({"n": ids.len(), "body": "x".repeat(100)});
                ids.push(store.enqueue(queue, payload).await.unwrap());
                let job = store.dequeue(queue).await.unwrap().unwrap();
                store.nack_job(queue, job, 1, 1).await.unwrap();
            }
        }
        let builtin = BuiltinAdapter::new(store.clone(), Arc::new(Quiet));
        // `concurrency: 0`: it listens and takes nothing.
        let paused = SubscriberQueueConfig {
            concurrency: Some(0),
            ..Default::default()
        };
        let here = crate::subscribers::Subscriber::new("here");
        builtin
            .subscribe("orders", "observer:here", here, Some(paused))
            .await;
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        (store, adapter, ids)
    }

    struct Quiet;

    #[async_trait::async_trait]
    impl TestInvoker for Quiet {
        async fn call(&self, _: &str, _: Value) -> Result<Option<Value>, String> {
            Ok(None)
        }
    }
    test_invoker!(Quiet);

    fn dead_input(input: Value) -> DeadInput {
        serde_json::from_value(input).unwrap()
    }

    #[tokio::test]
    async fn the_new_ids_reach_what_a_gone_listener_left_and_the_older_do_not() {
        let (store, adapter, ids) = orders().await;
        let older = serde_json::from_value(json!({"topic": "orders"})).unwrap();
        let older = dlq_messages(adapter.clone(), older).await.unwrap();
        assert_eq!(older.len(), 1);
        let all = dead(adapter.clone(), dead_input(json!({"topic": "orders"})))
            .await
            .unwrap();
        let told: Vec<_> = all.iter().map(|message| message.id.clone()).collect();
        assert_eq!(told, ids);

        let input = MessagesInput {
            queue: "orders".to_string(),
            message_ids: vec![
                ids[2].clone(),
                "nope".to_string(),
                ids[0].clone(),
                ids[2].clone(),
            ],
            max_ms: None,
        };
        let went = redrive_messages(adapter.clone(), input.clone())
            .await
            .unwrap();
        assert_eq!(went.redriven, [ids[0].clone(), ids[2].clone()]);
        assert_eq!(went.gone, ["nope"]);
        use crate::store::QueueStore;
        assert_eq!(store.topic_stats("orders::observer:gone").await.depth, 1);
        // Both wait, the one nobody takes now among them.
        let line = serde_json::from_value(json!({"queue": "orders"})).unwrap();
        assert_eq!(waiting(adapter.clone(), line).await.unwrap().waiting, 2);

        let input = MessagesInput {
            message_ids: vec![ids[1].clone(), ids[0].clone()],
            ..input
        };
        let went = discard_messages(adapter.clone(), input).await.unwrap();
        assert_eq!(
            (went.discarded, went.gone),
            (vec![ids[1].clone()], vec![ids[0].clone()])
        );
        let none = dead(adapter, dead_input(json!({"topic": "orders"})));
        assert!(none.await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn one_call_takes_so_many_ids_and_at_least_one() {
        let (_, adapter, _) = orders().await;
        for message_ids in [vec![], vec![String::new()], vec!["m".to_string(); 301]] {
            let input = MessagesInput {
                queue: "orders".to_string(),
                message_ids,
                max_ms: None,
            };
            assert!(
                redrive_messages(adapter.clone(), input.clone())
                    .await
                    .is_err()
            );
            assert!(discard_messages(adapter.clone(), input).await.is_err());
        }
    }

    #[tokio::test]
    async fn dead_letters_are_found_by_id_and_cut_by_size() {
        let (_, adapter, ids) = orders().await;
        let input = json!({"queue": "orders", "message_ids": [ids[2], "nope"]});
        let input = serde_json::from_value(input).unwrap();
        let found = find(adapter.clone(), input).await.unwrap();
        assert_eq!(found.messages.len(), 1);
        assert_eq!(found.messages[0].id, ids[2]);
        assert_eq!(found.gone, ["nope"]);
        assert_eq!(found.not_found_yet, None);

        let of = |max_bytes: u64, offset: u64| {
            let input = json!({"topic": "orders", "max_bytes": max_bytes, "offset": offset});
            let adapter = adapter.clone();
            async move { dead(adapter, dead_input(input)).await.unwrap() }
        };
        // One is never too large, and the next page begins after it.
        assert_eq!(of(1, 0).await.len(), 1);
        assert_eq!(of(1, 1).await[0].id, ids[1]);
        let one = serde_json::to_vec(&of(1, 0).await[0]).unwrap().len() as u64;
        assert_eq!(of(2 * one + 1, 0).await.len(), 2);
        assert_eq!(of(u64::MAX, 0).await.len(), 3);
    }

    /// One place was gone through and the next was not: what was not found may
    /// be in the rest of that one, so nothing is said to be gone.
    #[test]
    fn nothing_is_gone_when_the_search_did_not_come_to_the_end() {
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        let of = |found: &[&str], short: Option<(u64, u64)>| Found {
            found: ids(found),
            short: short.map(|(looked_at, of)| LookedAt { looked_at, of }),
        };
        let mut search = Search::new(ids(&["a", "b", "c"]), None);
        assert!(search.time_left() > Duration::from_secs(9));
        search.found(of(&["a"], None), |id| id);
        search.found(of(&["b"], Some((2_400, 6_000))), |id| id);
        search.found(of(&[], Some((0, 40))), |id| id);
        let (gone, not_yet) = search.end();
        assert!(gone.is_empty());
        let not_yet = not_yet.unwrap();
        assert_eq!(not_yet.message_ids, ["c"]);
        assert_eq!((not_yet.looked_at, not_yet.of), (2_400, 6_040));

        let mut search = Search::new(ids(&["a"]), Some(u64::MAX));
        assert!(search.time_left() <= LONGEST_LOOK);
        search.found(of(&["a"], Some((3, 6_000))), |id| id);
        assert_eq!(search.end(), (vec![], None));
    }

    /// What a page asks again and again must not carry what the messages hold:
    /// the engine keeps every answer in its traces.
    #[tokio::test]
    async fn a_reading_can_leave_out_what_the_messages_hold() {
        let (_, adapter, ids) = orders().await;
        let input = json!({"topic": "orders", "payloads": false});
        let bare = dead(adapter.clone(), dead_input(input)).await.unwrap();
        let whole = dead(adapter.clone(), dead_input(json!({"topic": "orders"})))
            .await
            .unwrap();
        assert_eq!(bare.len(), 3);
        for (bare, whole) in bare.iter().zip(&whole) {
            let mut told = serde_json::to_value(whole).unwrap();
            assert!(told.as_object_mut().unwrap().remove("payload").is_some());
            assert_eq!(serde_json::to_value(bare).unwrap(), told);
        }
        // Of a named queue's message the function it calls is still said.
        let of = |payload: Value| {
            let message = json!({"id": "a", "payload": payload, "error": "", "failed_at": 1,
                "retries": 1, "size_bytes": 2});
            let message = serde_json::from_value(message).unwrap();
            serde_json::to_value(DeadMessage::new(message, false, true)).unwrap()
        };
        let mut sent = json!({"function_id": "emails::send", "data": {}, "message_id": "a",
            "max_retries": 3, "backoff_ms": 1000});
        assert_eq!(of(sent.clone())["function_id"], json!("emails::send"));
        sent["order"] = json!(1);
        assert!(of(sent).get("function_id").is_none());

        let input = MessagesInput {
            queue: "orders".to_string(),
            message_ids: ids.clone(),
            max_ms: None,
        };
        redrive_messages(adapter.clone(), input).await.unwrap();
        let line = |input: Value| {
            let adapter = adapter.clone();
            async move {
                let input = serde_json::from_value(input).unwrap();
                waiting(adapter, input).await.unwrap()
            }
        };
        let all = line(json!({"queue": "orders", "limit": 2})).await;
        assert_eq!((all.waiting, all.messages.len()), (3, 2));
        assert!(all.messages.iter().all(|m| m.payload.is_none()));
        let input =
            json!({"queue": "orders", "limit": 1, "payloads": true, "message_ids": [ids[2]]});
        let one = line(input).await;
        assert_eq!((one.waiting, one.messages.len()), (3, 1));
        assert_eq!(one.messages[0].id, ids[2]);
        assert!(one.messages[0].payload.is_some());
    }

    #[tokio::test]
    async fn a_long_message_comes_as_its_start_when_asked_short() {
        use crate::store::QueueStore;

        let (store, adapter, ids) = orders().await;
        let rows: Vec<Value> = (0..10_000).map(|i| json!({"sku": i, "n": 1})).collect();
        let long = json!({"to": "lisbon", "rows": rows});
        let queue = "orders::observer:here";
        let id = store.enqueue(queue, long.clone()).await.unwrap();
        let line = |input: Value| waiting(adapter.clone(), serde_json::from_value(input).unwrap());
        let list = async |input: Value| {
            let input = serde_json::from_value(input).unwrap();
            find(adapter.clone(), input).await.unwrap().messages
        };
        let cut = json!([{"path": ["rows"], "kept": 200, "of": 10_000}]);

        let ask = json!({"queue": "orders", "message_ids": [id], "payloads": true});
        assert_eq!(
            line(ask.clone()).await.unwrap().messages[0].payload,
            Some(long.clone())
        );
        let mut short = ask;
        short["shorten"] = json!(true);
        let [one] = &line(short.clone()).await.unwrap().messages[..] else {
            panic!("it waits");
        };
        assert_eq!(serde_json::to_value(&one.cut).unwrap(), cut);
        assert_eq!(one.payload.as_ref().unwrap()["to"], "lisbon");
        short["payloads"] = json!(false);
        assert!(line(short).await.unwrap().messages[0].cut.is_empty());

        let job = store.dequeue(queue).await.unwrap().unwrap();
        store.nack_job(queue, job, 1, 1).await.unwrap();
        let ask = json!({"topic": "orders", "message_ids": [id]});
        let whole = list(ask.clone()).await;
        assert_eq!(whole[0].payload, Some(long.clone()));
        assert!(
            serde_json::to_value(&whole[0])
                .unwrap()
                .get("cut")
                .is_none()
        );
        let mut short = ask;
        short["shorten"] = json!(true);
        let one = list(short.clone()).await.remove(0);
        assert_eq!(serde_json::to_value(&one.cut).unwrap(), cut);
        let kept = &one.payload.as_ref().unwrap()["rows"];
        assert_eq!(kept.as_array().unwrap()[..], rows[..200]);
        // Its size is still the whole one's.
        assert_eq!(one.size_bytes, whole[0].size_bytes);
        short["payloads"] = json!(false);
        assert!(list(short).await[0].cut.is_empty());

        // An answer is as long as what is in it: the short one leaves room.
        let page = |input: Value| dead(adapter.clone(), dead_input(input));
        let room = json!({"topic": "orders", "max_bytes": 20_000, "shorten": true});
        assert_eq!(page(room.clone()).await.unwrap().len(), ids.len() + 1);
        let mut whole = room;
        whole["shorten"] = json!(false);
        assert!(page(whole).await.unwrap().len() < ids.len() + 1);
    }

    /// Without its group a FIFO message would be dead-lettered without a try.
    #[tokio::test]
    async fn a_replaced_message_of_a_fifo_queue_keeps_a_group() {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::{InMemoryStore, QueueStore};

        let store = Arc::new(InMemoryStore::new());
        let id = store
            .enqueue("emails", json!({"to": "lia", "n": 1}))
            .await
            .unwrap();
        let job = store.dequeue("emails").await.unwrap().unwrap();
        store.nack_job("emails", job, 1, 1).await.unwrap();
        let builtin = BuiltinAdapter::new(store.clone(), Arc::new(Quiet));
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        let rules = FunctionQueueConfig {
            r#type: "fifo".to_string(),
            message_group_field: Some("to".to_string()),
            ..FunctionQueueConfig::default()
        };
        let fix = |path: Value, value: Value| ReplaceInput {
            queue: "emails".to_string(),
            message_id: id.clone(),
            changes: changes(json!([{"path": path, "value": value}])),
        };
        for (path, value) in [
            (json!([]), json!({})),
            (json!(["to"]), json!("")),
            (json!(["to"]), json!(null)),
            (json!([]), json!(1)),
        ] {
            let err = replace(adapter.clone(), Some(&rules), fix(path, value))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("'to'"), "{err}");
        }
        assert_eq!(store.topic_stats("emails").await.dlq_depth, 1);
        // Another field may change: the group is the one it has.
        let answer = replace(adapter, Some(&rules), fix(json!(["n"]), json!(2))).await;
        assert!(answer.unwrap().replaced);
        let job = store.dequeue("emails").await.unwrap().unwrap();
        assert_eq!(job.payload, json!({"to": "lia", "n": 2}));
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

    fn nested(depth: usize) -> Value {
        (0..depth).fold(json!(1), |inner, _| json!([inner]))
    }

    /// Whether a worker on the SDK can read what carries `value`.
    fn reads(value: Value, delivery: bool) -> bool {
        use iii_sdk::protocol::Message;
        let id = uuid::Uuid::new_v4();
        let message = if delivery {
            json!({"type": "invokefunction", "invocation_id": id, "function_id": "f", "data": value})
        } else {
            json!({"type": "invocationresult", "invocation_id": id, "function_id": "f", "result": value})
        };
        serde_json::from_str::<Message>(&message.to_string()).is_ok()
    }

    /// A named queue's messages, one dead and one waiting, with this data.
    async fn stored(data: Value) -> Arc<SwappableAdapter> {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::{InMemoryStore, QueueStore};

        let store = Arc::new(InMemoryStore::new());
        let envelope = json!({"function_id": "f", "data": data, "message_id": "r"});
        store
            .enqueue_call("emails", envelope.clone())
            .await
            .unwrap();
        let job = store.dequeue("emails").await.unwrap().unwrap();
        store.nack_job("emails", job, 1, 1).await.unwrap();
        store.enqueue_call("emails", envelope).await.unwrap();
        let builtin = BuiltinAdapter::new(store, Arc::new(Quiet));
        Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"))
    }

    async fn replies(adapter: Arc<SwappableAdapter>) -> [Value; 3] {
        let older = serde_json::from_value(json!({"topic": "emails"})).unwrap();
        let older = dlq_messages(adapter.clone(), older).await.unwrap();
        let newer = dead(adapter.clone(), dead_input(json!({"topic": "emails"})))
            .await
            .unwrap();
        let input = serde_json::from_value(json!({"queue": "emails", "payloads": true})).unwrap();
        let line = waiting(adapter, input).await.unwrap();
        assert_eq!((older.len(), newer.len(), line.messages.len()), (1, 1, 1));
        [json!(older), json!(newer), json!(line)]
    }

    #[tokio::test]
    async fn data_at_the_limit_fits_each_reply_and_delivery() {
        assert!(reads(nested(MAX_DATA_DEPTH), true));
        for reply in replies(stored(nested(MAX_DATA_DEPTH)).await).await {
            assert!(reply.to_string().contains("[[1]]"));
            assert!(reads(reply, false));
        }
        // The limit is the most: one level more does not fit the deepest
        // reply, `queue::waiting`.
        let data = nested(MAX_DATA_DEPTH + 1);
        let envelope = json!({"messages": [{"payload": {"data": data}}]});
        assert!(!reads(envelope, false));
    }

    #[tokio::test]
    async fn a_reply_leaves_out_data_it_could_not_carry() {
        for reply in replies(stored(nested(MAX_DATA_DEPTH + 3)).await).await {
            assert!(!reply.to_string().contains("[[1]]"), "{reply}");
            assert!(reads(reply, false));
        }
    }

    #[tokio::test]
    async fn a_payload_that_is_left_out_has_no_cuts() {
        // `deep` is one level further in than the data.
        for (depth, there) in [(MAX_DATA_DEPTH - 1, true), (MAX_DATA_DEPTH, false)] {
            let data = json!({"deep": nested(depth), "text": "x".repeat(100_000)});
            let adapter = stored(data).await;
            let input = dead_input(json!({"topic": "emails", "shorten": true}));
            let dead = dead(adapter.clone(), input).await.unwrap().remove(0);
            assert_eq!(
                (dead.payload.is_some(), !dead.cut.is_empty()),
                (there, there)
            );
            let input = json!({"queue": "emails", "payloads": true, "shorten": true});
            let input = serde_json::from_value(input).unwrap();
            let waits = waiting(adapter, input).await.unwrap().messages.remove(0);
            assert_eq!(
                (waits.payload.is_some(), !waits.cut.is_empty()),
                (there, there)
            );
        }
    }

    #[tokio::test]
    async fn publish_and_replace_hold_the_limit_of_nesting() {
        use crate::adapters::builtin::BuiltinAdapter;
        use crate::store::{InMemoryStore, QueueStore};

        let store = Arc::new(InMemoryStore::new());
        let builtin = BuiltinAdapter::new(store.clone(), Arc::new(Quiet));
        builtin
            .subscribe(
                "orders",
                "observer:here",
                crate::subscribers::Subscriber::new("here"),
                Some(SubscriberQueueConfig {
                    concurrency: Some(0),
                    ..Default::default()
                }),
            )
            .await;
        let adapter = Arc::new(SwappableAdapter::new(Arc::new(builtin), "builtin"));
        let send = |depth| {
            let input = PublishInput {
                topic: "orders".to_string(),
                data: nested(depth),
            };
            publish(adapter.clone(), input)
        };
        send(MAX_DATA_DEPTH).await.unwrap();
        let refused = send(MAX_DATA_DEPTH + 1).await.unwrap_err().to_string();
        assert!(refused.contains("at most 122"), "{refused}");

        let queue = "orders::observer:here";
        let job = store.dequeue(queue).await.unwrap().unwrap();
        assert!(store.dequeue(queue).await.unwrap().is_none());
        let id = job.id.clone();
        store.nack_job(queue, job, 1, 1).await.unwrap();
        let input = serde_json::from_value(json!({
            "queue": "orders", "message_id": id,
            "changes": [{"path": [0], "value": nested(MAX_DATA_DEPTH)}],
        }))
        .unwrap();
        let refused = replace(adapter.clone(), None, input).await.unwrap_err();
        assert!(refused.to_string().contains("at most 122"), "{refused}");
        assert_eq!(store.dlq_messages(queue, 9).await.len(), 1);
    }

    #[test]
    fn a_change_of_a_reserved_key_is_refused() {
        let was = json!({"to": {"a": 1}});
        for path in [
            json!([RESERVED_KEY]),
            json!(["to", RESERVED_KEY]),
            json!([RESERVED_KEY, "a"]),
        ] {
            let error = changed(&was, &changes(json!([{"path": path, "value": "1"}]))).unwrap_err();
            assert_eq!(error.to_string(), "this key is reserved");
        }
    }

    #[test]
    fn each_change_holds_the_limit_of_nesting() {
        let deep = nested(MAX_DATA_DEPTH);
        let path = vec![0; MAX_DATA_DEPTH];
        let one = json!([{"path": [], "value": deep}]);
        assert_eq!(changed(&json!(1), &changes(one)).unwrap(), deep);
        let two = json!([{"path": [], "value": deep}, {"path": path, "value": deep}]);
        let error = changed(&json!(1), &changes(two)).unwrap_err().to_string();
        assert!(error.contains("at most 122"), "{error}");
    }
}

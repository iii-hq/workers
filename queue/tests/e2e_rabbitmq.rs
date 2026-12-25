#![cfg(feature = "rabbitmq")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iii_queue::adapter::{
    Found, FunctionQueueConfig, FunctionQueues, LOOK, LookedAt, QueueAdapter, Stage,
    SwappableAdapter,
};
use iii_queue::adapters::builtin::BuiltinAdapter;
use iii_queue::adapters::rabbitmq::RabbitMQAdapter;
use iii_queue::store::InMemoryStore;
use iii_queue::subscriber_config::SubscriberQueueConfig;
use iii_queue::subscribers::{Invoker, RegisteredSubscriber, Subscriber, Subscribers};
use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use lapin::options::{
    BasicGetOptions, BasicNackOptions, BasicPublishOptions, ConfirmSelectOptions,
    ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions,
};
use lapin::types::{AMQPValue, FieldTable};
use lapin::{BasicProperties, Channel, Connection, ConnectionProperties, ExchangeKind};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::Mutex;
use tokio::time::Instant;
use uuid::Uuid;

use common::docker;
use common::engine;
use common::invoker::FunctionInvoker;
use common::test_invoker::{TestInvoker, test_invoker};

/// Polls `pred` until it returns `true` or `timeout` elapses, then asserts
/// once more (for a useful panic message) -- same pattern as this crate's
/// `adapters::builtin` unit tests and `e2e_redis.rs`.
async fn wait_until<F, Fut>(mut pred: F, timeout: Duration)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(pred().await, "condition did not become true before timeout");
}

// -- Naming helpers mirroring `adapters::rabbitmq::naming::RabbitNames`
// (private to the crate) -- needed here only to pre-declare a subscriber's
// topology by hand for the priority test, see its comment below.
fn exchange_name(topic: &str) -> String {
    format!("iii.{topic}.exchange")
}
fn subscriber_queue_name(topic: &str, subscription_id: &str) -> String {
    format!("iii.{topic}.{subscription_id}.queue")
}
fn subscriber_dlq_name(topic: &str, subscription_id: &str) -> String {
    format!("iii.{topic}.{subscription_id}.dlq")
}

/// Declares the exact same topology `RabbitMQAdapter::subscribe` would
/// declare for `(topic, subscription_id)` -- fanout exchange, per-subscription
/// DLQ, per-subscription priority queue (`x-max-priority`), and the binding --
/// via a raw `lapin` channel, so messages can be published into the queue
/// BEFORE any adapter-owned consumer exists. All declarations use identical
/// arguments to what `topology::TopologyManager` declares, so the later,
/// real `subscribe()` call's redeclare is an idempotent no-op (AMQP rejects a
/// redeclare with mismatched arguments).
async fn predeclare_priority_subscriber_queue(
    channel: &Channel,
    topic: &str,
    subscription_id: &str,
    max_priority: i32,
) {
    channel
        .exchange_declare(
            &exchange_name(topic),
            ExchangeKind::Fanout,
            ExchangeDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .expect("declare fanout exchange");

    channel
        .queue_declare(
            &subscriber_dlq_name(topic, subscription_id),
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .expect("declare dlq");

    let mut args = FieldTable::default();
    args.insert("x-max-priority".into(), AMQPValue::LongInt(max_priority));
    channel
        .queue_declare(
            &subscriber_queue_name(topic, subscription_id),
            QueueDeclareOptions {
                durable: true,
                ..Default::default()
            },
            args,
        )
        .await
        .expect("declare priority queue");

    channel
        .queue_bind(
            &subscriber_queue_name(topic, subscription_id),
            &exchange_name(topic),
            "",
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await
        .expect("bind priority queue");
}

/// Never actually invoked -- used for the function-queue DLQ/redrive test,
/// which drives ack/nack directly through the `QueueAdapter` trait instead
/// of going through a live engine + registered function.
struct NoopInvoker;

#[async_trait]
impl TestInvoker for NoopInvoker {
    async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
        panic!("NoopInvoker::call should never be invoked in this test")
    }
}
test_invoker!(NoopInvoker);

/// Records every delivery's payload — for adapter-direct tests that need a
/// broker but no live engine.
#[derive(Default)]
struct RecordingInvoker {
    deliveries: Mutex<Vec<Value>>,
}

#[async_trait]
impl TestInvoker for RecordingInvoker {
    /// The `deliver` of a test invoker calls this with the subscriber id.
    async fn call(&self, _subscriber: &str, payload: Value) -> Result<Option<Value>, String> {
        self.deliveries.lock().await.push(payload);
        Ok(None)
    }
}
test_invoker!(RecordingInvoker);

/// (a) Basic delivery: subscribe, enqueue, the registered function receives
/// the raw data.
#[tokio::test]
#[serial]
async fn basic_delivery_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let Some(iii) = engine::connect_fresh().await else {
        return; // skip: engine not reachable
    };

    let invoker = Arc::new(FunctionInvoker::new(iii.clone()));
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": container.amqp_url()})), invoker)
            .await
            .expect("rabbitmq adapter should connect");

    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let function_id = format!("queue.e2e.rabbitmq.basic.{}", Uuid::new_v4());
    {
        let seen = seen.clone();
        iii.register_function(
            function_id.as_str(),
            RegisterFunction::new_async(move |payload: Value| {
                let seen = seen.clone();
                async move {
                    seen.lock().await.push(payload);
                    Ok::<Value, Error>(json!({"ok": true}))
                }
            }),
        );
    }

    let topic = format!("e2e-rmq-basic-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub-1", Subscriber::new(&function_id), None)
        .await;
    // Give the consumer task a beat to actually attach before the first
    // publish.
    tokio::time::sleep(Duration::from_millis(300)).await;

    adapter
        .enqueue(&topic, json!({"hello": "world"}), None, None)
        .await
        .unwrap();

    wait_until(
        || {
            let seen = seen.clone();
            async move { !seen.lock().await.is_empty() }
        },
        Duration::from_secs(10),
    )
    .await;

    let seen = seen.lock().await;
    assert_eq!(seen[0].get("hello"), Some(&json!("world")));
    drop(seen);

    adapter.unsubscribe(&topic, "sub-1", Duration::ZERO).await;
    adapter.shutdown().await;
    iii.shutdown_async().await;
}

/// (b) Failing handler retries per `max_attempts`, lands in the DLQ, and
/// `redrive_dlq` redelivers it so it can succeed.
///
/// Exercised through the function-queue trait methods
/// (`setup_function_queue`/`publish_to_function_queue`/
/// `consume_function_queue`/`ack_function_queue`/`nack_function_queue`)
/// rather than through `subscribe`'s topic-fanout path. DLQ operations use
/// the same bare function-queue name returned by `list_topics`; the adapter
/// must resolve it to the internal `__fn_queue::` RabbitMQ topology.
#[tokio::test]
#[serial]
async fn function_queue_retry_then_dlq_then_redrive_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };

    let invoker: Arc<dyn Invoker> = Arc::new(NoopInvoker);
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": container.amqp_url()})), invoker)
            .await
            .expect("rabbitmq adapter should connect");

    let queue_name = format!("e2e-rmq-fnq-{}", Uuid::new_v4());

    adapter
        .setup_function_queue(
            &queue_name,
            &FunctionQueueConfig {
                max_retries: 1,
                concurrency: 1,
                backoff_ms: 200,
                ..FunctionQueueConfig::default()
            },
        )
        .await
        .expect("setup_function_queue should succeed");

    adapter
        .publish_to_function_queue(
            &queue_name,
            "target-fn",
            json!({"n": 1}),
            "msg-1",
            1,
            200,
            None,
            None,
            Some("my-harness-ns".to_string()),
            None,
        )
        .await
        .expect("publish_to_function_queue should succeed");

    let mut rx = adapter
        .consume_function_queue(&queue_name, 10)
        .await
        .expect("consume_function_queue should succeed");

    let msg1 = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("first delivery should arrive")
        .expect("channel should stay open");
    assert_eq!(msg1.attempt, 0);
    assert_eq!(msg1.namespace.as_deref(), Some("my-harness-ns"));
    adapter
        .nack_function_queue(&queue_name, msg1.delivery_id, msg1.attempt, 1)
        .await
        .expect("nack (retry) should succeed");

    let msg2 = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("retried delivery should arrive")
        .expect("channel should stay open");
    assert_eq!(msg2.attempt, 1, "attempt should be incremented on retry");
    assert_eq!(msg2.namespace.as_deref(), Some("my-harness-ns"));
    adapter
        .nack_function_queue(&queue_name, msg2.delivery_id, msg2.attempt, 1)
        .await
        .expect("nack (exhausted) should succeed");

    wait_until(
        || {
            let adapter = &adapter;
            let queue_name = queue_name.clone();
            async move { adapter.dlq_count(&queue_name).await.unwrap_or(0) >= 1 }
        },
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), 1);

    let messages = adapter.dlq_peek(&queue_name, 0, 10).await.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["payload"], json!({"n": 1}));

    let redriven = adapter
        .redrive_dlq(&queue_name)
        .await
        .expect("redrive_dlq should succeed");
    assert_eq!(redriven, 1);
    assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), 0);

    let msg3 = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("redriven delivery should arrive")
        .expect("channel should stay open");
    assert_eq!(msg3.attempt, 0, "redrive resets the attempt counter");
    assert_eq!(msg3.namespace.as_deref(), Some("my-harness-ns"));
    adapter
        .ack_function_queue(&queue_name, msg3.delivery_id)
        .await
        .expect("ack should succeed");

    adapter.shutdown().await;
}

/// A topic has its own exchange, whatever it is called, and the function of a
/// call is a header: what is published names none, in any words.
#[tokio::test]
#[serial]
async fn a_published_message_never_comes_to_a_named_queue_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let config = json!({"amqp_url": container.amqp_url()});
    let adapter = RabbitMQAdapter::from_config(Some(&config), Arc::new(NoopInvoker))
        .await
        .expect("rabbitmq adapter should connect");
    let queue = format!("e2e-rmq-forged-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue, &FunctionQueueConfig::default())
        .await
        .expect("setup_function_queue should succeed");
    let mut rx = adapter
        .consume_function_queue(&queue, 10)
        .await
        .expect("consume_function_queue should succeed");

    let forged = json!({
        "function_id": "forged", "data": {}, "message_id": "m1", "max_retries": 1, "backoff_ms": 1,
    });
    for topic in [
        queue.clone(),
        format!("__fn_queue::{queue}"),
        format!("__fn_queue::{queue}::retry"),
    ] {
        adapter
            .enqueue(&topic, forged.clone(), None, None)
            .await
            .unwrap();
    }
    adapter
        .publish_to_function_queue(
            &queue, "sent", forged, "msg-1", 1, 200, None, None, None, None,
        )
        .await
        .expect("publish_to_function_queue should succeed");

    let only = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("the call should arrive")
        .expect("channel should stay open");
    assert_eq!(only.function_id, "sent");
    adapter
        .ack_function_queue(&queue, only.delivery_id)
        .await
        .expect("ack should succeed");
    let more = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await;
    assert!(more.is_err(), "{more:?}");
    assert_eq!(adapter.dlq_count(&queue).await.unwrap(), 0);
    adapter.shutdown().await;
}

/// The broker counts no longer what a worker took. Of a queue whose function
/// nobody runs these wait all the same, and the ones behind them too.
#[tokio::test]
#[serial]
async fn what_waits_for_a_function_nobody_runs_is_counted_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let config = json!({"amqp_url": container.amqp_url()});
    let adapter = RabbitMQAdapter::from_config(Some(&config), Arc::new(NoopInvoker))
        .await
        .expect("rabbitmq adapter should connect");
    let queue = format!("e2e-rmq-held-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue, &FunctionQueueConfig::default())
        .await
        .expect("setup_function_queue should succeed");
    let mut taken = adapter
        .consume_function_queue(&queue, 3)
        .await
        .expect("consume_function_queue should succeed");
    for i in 0..4 {
        let (id, data) = (format!("m-{i}"), json!({"n": i}));
        adapter
            .publish_to_function_queue(&queue, "nobody", data, &id, 1, 1, None, None, None, None)
            .await
            .expect("publish should succeed");
    }
    let mut ids = Vec::new();
    for _ in 0..3 {
        let next = tokio::time::timeout(Duration::from_secs(5), taken.recv()).await;
        ids.push(next.expect("in time").expect("open").delivery_id);
    }
    // One is in line at the broker, however it goes with the three taken.
    let waits = async |all: u64| {
        let depth = async || adapter.topic_stats(&queue).await.unwrap().depth;
        wait_until(async || depth().await == all, Duration::from_secs(5)).await;
        let topics = adapter.list_topics().await.unwrap();
        let listed = topics.iter().find(|topic| topic.name == queue).unwrap();
        assert_eq!(listed.depth, all);
    };
    waits(1).await;
    adapter.note_stage(&queue, ids[0], Stage::Runs).await;
    adapter.note_stage(&queue, ids[1], Stage::Behind).await;
    waits(1).await;
    adapter.note_stage(&queue, ids[2], Stage::Held).await;
    waits(3).await;
    adapter.note_stage(&queue, ids[2], Stage::Runs).await;
    waits(1).await;
    adapter.note_stage(&queue, ids[2], Stage::Held).await;
    adapter
        .nack_function_queue(&queue, ids[2], 1, 1)
        .await
        .expect("nack should succeed");
    // It gave up, and the last one was taken in its place.
    waits(0).await;
    adapter.shutdown().await;
}

/// A named queue with the messages `m-0` to `m-{n-1}`, in any order.
async fn queue_with(adapter: &RabbitMQAdapter, n: usize) -> String {
    let queue = format!("e2e-rmq-ends-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue, &FunctionQueueConfig::default())
        .await
        .expect("setup_function_queue should succeed");
    let publish = async |i: usize| {
        let (id, data) = (format!("m-{i}"), json!({"n": i}));
        adapter
            .publish_to_function_queue(&queue, "fn", data, &id, 1, 1, None, None, None, None)
            .await
            .expect("publish should succeed");
    };
    futures::future::join_all((0..n).map(publish)).await;
    queue
}

/// How many messages of `queue` nobody holds, as the broker counts them.
async fn ready(channel: &Channel, queue: &str) -> u32 {
    let options = QueueDeclareOptions {
        passive: true,
        ..QueueDeclareOptions::default()
    };
    channel
        .queue_declare(queue, options, FieldTable::default())
        .await
        .expect("the queue should exist")
        .message_count()
}

async fn has_ready(channel: &Channel, queue: &str, n: u32) {
    let is = async || ready(channel, queue).await == n;
    wait_until(is, Duration::from_secs(5)).await;
}

/// Takes all that nobody holds out of `queue`: the ids, in order.
async fn drain(channel: &Channel, queue: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let options = BasicGetOptions { no_ack: true };
    while let Some(message) = channel.basic_get(queue, options).await.unwrap() {
        ids.push(message.properties.message_id().clone().unwrap().to_string());
    }
    ids.sort();
    ids
}

async fn raw_channel(url: &str) -> (Connection, Channel) {
    let connection = Connection::connect(url, ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    (connection, channel)
}

/// A delivery is of one queue: asked in the name of another one, it is neither
/// taken from the broker nor sent back.
#[tokio::test]
#[serial]
async fn a_delivery_of_another_queue_is_let_alone_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = connect(&container, Arc::new(NoopInvoker), Duration::ZERO).await;
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    let (queue, other) = (queue_with(&adapter, 1).await, queue_with(&adapter, 0).await);
    let names = |queue: &str| {
        ["", "::retry", "::dlq"].map(|kind| format!("iii.__fn_queue::{queue}{kind}.queue"))
    };
    let mut taken = adapter.consume_function_queue(&queue, 1).await.unwrap();
    let id = within(5, "the message", taken.recv())
        .await
        .unwrap()
        .delivery_id;

    let _ = adapter.ack_function_queue(&other, id).await;
    let _ = adapter.nack_function_queue(&other, id, 0, 0).await;
    let _ = adapter.nack_function_queue(&other, id, 0, 3).await;
    let _ = adapter.shared().unwrap().give_back(&other, id).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for name in names(&queue).iter().chain(&names(&other)) {
        assert_eq!(ready(&channel, name).await, 0, "{name}");
    }

    // It is still there, and its own queue ends it.
    adapter.nack_function_queue(&queue, id, 0, 0).await.unwrap();
    has_ready(&channel, &names(&queue)[2], 1).await;
    adapter.shutdown().await;
}

/// Jobs that end while the consumer of their queue stops: each message is
/// settled one time, by its job or by the stop, and none stays held.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn jobs_that_end_as_their_consumer_stops_end_once_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    const JOBS: usize = 200;
    let adapter = Arc::new(connect(&container, Arc::new(NoopInvoker), Duration::ZERO).await);
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    for _ in 0..10 {
        let queue = queue_with(&adapter, JOBS).await;
        let mut taken = adapter
            .consume_function_queue(&queue, JOBS as u32)
            .await
            .unwrap();
        let (mut jobs, mut failed) = (tokio::task::JoinSet::new(), Vec::new());
        let start = Arc::new(tokio::sync::Barrier::new(JOBS + 1));
        for i in 0..JOBS {
            let message = within(5, "a message", taken.recv()).await.unwrap();
            let fails = i % 2 == 1;
            if fails {
                failed.push(message.message_id.unwrap());
            }
            let (adapter, queue, start) = (adapter.clone(), queue.clone(), start.clone());
            jobs.spawn(async move {
                start.wait().await;
                tokio::time::sleep(Duration::from_millis(i as u64 % 4)).await;
                let id = message.delivery_id;
                match fails {
                    true => adapter.nack_function_queue(&queue, id, 0, 0).await,
                    false => adapter.ack_function_queue(&queue, id).await,
                }
            });
        }
        start.wait().await;
        adapter.stop_function_queue_consumer(&queue).await.unwrap();
        while let Some(job) = jobs.join_next().await {
            job.unwrap().unwrap();
        }
        // The broker closes the channel when a message is settled two times.
        queue_with(&adapter, 1).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut there = drain(&channel, &format!("iii.__fn_queue::{queue}.queue")).await;
        there.extend(drain(&channel, &format!("iii.__fn_queue::{queue}::dlq.queue")).await);
        for id in &failed {
            let times = there.iter().filter(|there| *there == id).count();
            assert_eq!(times, 1, "{id} is there {times} times");
        }
    }
    adapter.shutdown().await;
}

/// A receiver that goes away while a message waits for room in it: the message
/// goes back, with the one it did not take.
#[tokio::test]
#[serial]
async fn a_message_that_waits_for_a_receiver_that_goes_away_goes_back_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = connect(&container, Arc::new(NoopInvoker), Duration::ZERO).await;
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    let queue = queue_with(&adapter, 2).await;
    let main = format!("iii.__fn_queue::{queue}.queue");
    // No limit at the broker, and room for one.
    let taken = adapter.consume_function_queue(&queue, 0).await.unwrap();
    has_ready(&channel, &main, 0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    drop(taken);
    has_ready(&channel, &main, 2).await;
    adapter.shutdown().await;
}

/// Classic queues and quorum queues.
async fn of_each_type(container: &docker::RabbitMqContainer) -> [(RabbitMQAdapter, String); 2] {
    let of = async |url: String| {
        let config = json!({"amqp_url": url});
        let adapter = RabbitMQAdapter::from_config(Some(&config), Arc::new(NoopInvoker)).await;
        (adapter.expect("rabbitmq adapter should connect"), url)
    };
    [
        of(container.amqp_url()).await,
        of(container.quorum_url()).await,
    ]
}

/// The messages that the broker sent and that nobody took go back when the
/// receiver goes away: they do not stay held until the connection closes.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn messages_that_no_receiver_saw_go_back_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    for (adapter, url) in of_each_type(&container).await {
        let (_connection, channel) = raw_channel(&url).await;
        for _ in 0..20 {
            let queue = queue_with(&adapter, 6).await;
            let main = format!("iii.__fn_queue::{queue}.queue");
            let taken = adapter.consume_function_queue(&queue, 0).await.unwrap();
            has_ready(&channel, &main, 0).await;
            drop(taken);
            has_ready(&channel, &main, 6).await;
        }
        adapter.shutdown().await;
    }
}

/// Jobs go back while the consumer of their queue stops, and the broker sends
/// them to this consumer again: they are in the queue after the stop.
#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn messages_that_come_as_their_consumer_stops_go_back_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    const JOBS: u32 = 40;
    for (adapter, url) in of_each_type(&container).await {
        let (_connection, channel) = raw_channel(&url).await;
        let adapter = Arc::new(adapter);
        for _ in 0..20 {
            let queue = queue_with(&adapter, JOBS as usize).await;
            let mut taken = adapter.consume_function_queue(&queue, JOBS).await.unwrap();
            let mut ids = Vec::new();
            for _ in 0..JOBS {
                let message = within(5, "a message", taken.recv()).await;
                ids.push(message.unwrap().delivery_id);
            }
            let jobs = tokio::spawn({
                let (adapter, queue) = (adapter.clone(), queue.clone());
                async move {
                    for id in ids {
                        let shared = adapter.shared().unwrap();
                        shared.give_back(&queue, id).await.unwrap();
                    }
                }
            });
            // As the runtime does: nobody takes one more, then the stop.
            drop(taken);
            adapter.stop_function_queue_consumer(&queue).await.unwrap();
            jobs.await.unwrap();
            has_ready(&channel, &format!("iii.__fn_queue::{queue}.queue"), JOBS).await;
        }
        adapter.shutdown().await;
    }
}

/// A receiver that is there and takes nothing holds no stop up. With the
/// connection lost, the broker has the messages, and the stop does not wait.
#[tokio::test]
#[serial]
async fn a_stop_does_not_wait_for_a_receiver_that_takes_nothing_connect_or_skip() {
    // A stop that waits for something takes all of this, on any computer.
    const STOP_LIMIT: Duration = Duration::from_secs(5);
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = connect(&container, Arc::new(NoopInvoker), Duration::ZERO).await;
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    let (queue, other) = (queue_with(&adapter, 2).await, queue_with(&adapter, 2).await);
    let main = |queue: &str| format!("iii.__fn_queue::{queue}.queue");
    let _taken = adapter.consume_function_queue(&queue, 0).await.unwrap();
    let _more = adapter.consume_function_queue(&other, 0).await.unwrap();
    has_ready(&channel, &main(&queue), 0).await;
    has_ready(&channel, &main(&other), 0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let started = Instant::now();
    adapter.stop_function_queue_consumer(&queue).await.unwrap();
    assert!(started.elapsed() < STOP_LIMIT);
    has_ready(&channel, &main(&queue), 2).await;

    container.close_all_connections();
    let lost = adapter.connection_lost();
    within(5, "the loss", lost).await;
    let started = Instant::now();
    adapter.stop_function_queue_consumer(&other).await.unwrap();
    assert!(started.elapsed() < STOP_LIMIT);
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    has_ready(&channel, &main(&other), 2).await;
}

/// A broker that does not answer: one time limit for both consumers.
#[tokio::test]
#[serial]
async fn a_stop_waits_five_seconds_at_most_for_the_broker_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = connect(&container, Arc::new(NoopInvoker), Duration::ZERO).await;
    let queue = queue_with(&adapter, 2).await;
    let main = format!("iii.__fn_queue::{queue}.queue");
    let (_connection, channel) = raw_channel(&container.amqp_url()).await;
    let _one = adapter.consume_function_queue(&queue, 1).await.unwrap();
    let _more = adapter.consume_function_queue(&queue, 1).await.unwrap();
    has_ready(&channel, &main, 0).await;

    container.pause(true);
    let started = Instant::now();
    let stop = adapter.stop_function_queue_consumer(&queue);
    within(8, "the stop", stop).await.unwrap();
    assert!(started.elapsed() >= Duration::from_secs(5));
    container.pause(false);
    has_ready(&channel, &main, 2).await;
}

/// A named queue with `n` dead letters, `m-0` the first to give up.
async fn queue_with_dead_letters(adapter: &RabbitMQAdapter, n: usize) -> String {
    let queue_name = format!("e2e-rmq-dead-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue_name, &FunctionQueueConfig::default())
        .await
        .expect("setup_function_queue should succeed");
    let mut rx = adapter
        .consume_function_queue(&queue_name, 1)
        .await
        .expect("consume_function_queue should succeed");
    for i in 0..n {
        let id = format!("m-{i}");
        adapter
            .publish_to_function_queue(
                &queue_name,
                "target-fn",
                json!({"n": i}),
                &id,
                0,
                1,
                None,
                None,
                None,
                None,
            )
            .await
            .expect("publish should succeed");
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("delivery should arrive")
            .expect("channel should stay open");
        adapter
            .nack_function_queue(&queue_name, message.delivery_id, 0, 0)
            .await
            .expect("nack (exhausted) should succeed");
    }
    drop(rx);
    adapter
        .stop_function_queue_consumer(&queue_name)
        .await
        .expect("the consumer should stop");
    wait_until(
        || async { adapter.dlq_count(&queue_name).await.unwrap_or(0) == n as u64 },
        Duration::from_secs(5),
    )
    .await;
    queue_name
}

async fn dead_ids(adapter: &RabbitMQAdapter, queue_name: &str) -> Vec<String> {
    let dead = adapter.dlq_peek(queue_name, 0, 100).await.unwrap();
    dead.iter()
        .map(|message| message["id"].as_str().unwrap().to_string())
        .collect()
}

/// The broker gives a queue's messages from its head: one that is not the
/// one asked for must not come again and again.
#[tokio::test]
#[serial]
async fn any_dead_letter_is_found_by_its_id_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 12).await;

    assert!(
        adapter
            .redrive_dlq_message(&queue_name, "m-5")
            .await
            .unwrap()
    );
    assert!(
        adapter
            .discard_dlq_message(&queue_name, "m-11")
            .await
            .unwrap()
    );
    assert!(
        !adapter
            .discard_dlq_message(&queue_name, "m-5")
            .await
            .unwrap()
    );
    let left: Vec<_> = (0..11)
        .filter(|i| *i != 5)
        .map(|i| format!("m-{i}"))
        .collect();
    assert_eq!(dead_ids(&adapter, &queue_name).await, left);
    adapter.shutdown().await;
}

/// Ten of twelve in one call, while something else looks at them.
#[tokio::test]
#[serial]
async fn many_dead_letters_go_back_in_order_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 12).await;

    let mut asked: Vec<String> = (2..12).rev().map(|i| format!("m-{i}")).collect();
    asked.insert(3, "m-gone".to_string());
    let look = async {
        for _ in 0..20 {
            let seen = dead_ids(&adapter, &queue_name).await.len();
            assert!(
                seen == 12 || seen == 2,
                "a look in the middle of a pass: {seen}"
            );
            let counted = adapter.topic_stats(&queue_name).await.unwrap().dlq_depth;
            assert!(
                counted == 12 || counted == 2,
                "a count in the middle: {counted}"
            );
        }
    };
    let (went, ()) = tokio::join!(
        adapter.redrive_dlq_messages(&queue_name, &asked, LOOK),
        look
    );
    asked.remove(3);
    assert_eq!(went.unwrap(), Found::from(asked.clone()));
    assert_eq!(dead_ids(&adapter, &queue_name).await, ["m-0", "m-1"]);

    let mut rx = adapter
        .consume_function_queue(&queue_name, 20)
        .await
        .expect("consume_function_queue should succeed");
    for id in &asked {
        let message = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .expect("a redriven delivery should arrive")
            .expect("channel should stay open");
        assert_eq!(message.message_id.as_ref(), Some(id));
        assert_eq!(message.attempt, 0);
        adapter
            .ack_function_queue(&queue_name, message.delivery_id)
            .await
            .unwrap();
    }

    let away = ["m-1".to_string(), "m-9".to_string()];
    let gone = adapter
        .discard_dlq_messages(&queue_name, &away, LOOK)
        .await
        .unwrap();
    assert_eq!(gone, Found::from(vec!["m-1".to_string()]));
    assert_eq!(dead_ids(&adapter, &queue_name).await, ["m-0"]);
    adapter.shutdown().await;
}

/// `n` dead letters of a named queue, `m-0` the first, straight into its DLQ.
async fn queue_with_many_dead_letters(adapter: &RabbitMQAdapter, url: &str, n: usize) -> String {
    queue_with_many(adapter, url, n, |_| FieldTable::default()).await
}

/// The same, each with its headers.
async fn queue_with_many(
    adapter: &RabbitMQAdapter,
    url: &str,
    n: usize,
    headers: impl Fn(usize) -> FieldTable,
) -> String {
    let queue_name = format!("e2e-rmq-many-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue_name, &FunctionQueueConfig::default())
        .await
        .expect("setup_function_queue should succeed");
    let connection = Connection::connect(url, ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    channel
        .confirm_select(ConfirmSelectOptions::default())
        .await
        .unwrap();
    let dlq = format!("iii.__fn_queue::{queue_name}::dlq.queue");
    let mut confirms = Vec::new();
    for i in 0..n {
        let properties = BasicProperties::default()
            .with_delivery_mode(2)
            .with_message_id(format!("m-{i}").into())
            .with_headers(headers(i));
        let body = json!({"n": i}).to_string();
        let options = BasicPublishOptions::default();
        confirms.push(
            channel
                .basic_publish("", &dlq, options, body.as_bytes(), properties)
                .await
                .unwrap(),
        );
    }
    for confirm in confirms {
        confirm.await.unwrap();
    }
    connection.close(200, "done").await.unwrap();
    assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), n as u64);
    queue_name
}

async fn within<T>(seconds: u64, what: &str, work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(seconds), work)
        .await
        .unwrap_or_else(|_| panic!("{what}: no answer in {seconds} s"))
}

/// The broker is out of memory: it takes nothing, and confirms nothing until
/// it has some again. Whoever asks must know so in time, and be told what is
/// true: the one that was on its way may still go back.
#[tokio::test]
#[serial]
async fn a_redrive_in_an_alarm_answers_in_time_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 4).await;
    let other = queue_with_dead_letters(&adapter, 2).await;

    container.alarm(true);
    let asked = ["m-1".to_string(), "m-2".to_string()];
    let put_back = within(
        15,
        "put back",
        adapter.redrive_dlq_messages(&queue_name, &asked, LOOK),
    );
    // Whoever only looks does not wait for the pass.
    let look = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        for _ in 0..10 {
            let here = within(1, "its counts", adapter.topic_stats(&queue_name));
            let here = here.await.unwrap();
            assert_eq!(here.known_dlq_depth(), Some(4));
            assert!(here.dlq_counted_at().is_some(), "counted before the pass");
            let there = within(1, "the other's counts", adapter.topic_stats(&other));
            let there = there.await.unwrap();
            assert_eq!(
                (there.known_dlq_depth(), there.dlq_counted_at()),
                (Some(2), None)
            );
            assert_eq!(dead_ids(&adapter, &other).await, ["m-0", "m-1"]);
            within(1, "the queues", adapter.list_topics())
                .await
                .unwrap();
        }
    };
    let (went, ()) = tokio::join!(put_back, look);
    let said = format!("{:#}", went.unwrap_err());
    assert_eq!(said, "the broker didn't confirm; it may still go back");
    // The next one is not even sent: that is known, and said.
    for asked in ["m-2", "m-3"] {
        let redrive = adapter.redrive_dlq_message(&queue_name, asked);
        let error = within(2, "the next", redrive).await.unwrap_err();
        assert!(
            error.to_string().contains("takes no messages now"),
            "{error:#}"
        );
    }
    let error = within(2, "all of them", adapter.redrive_dlq(&queue_name));
    assert!(error.await.is_err());
    assert_eq!(dead_ids(&adapter, &queue_name).await, ["m-0", "m-2", "m-3"]);

    container.alarm(false);
    wait_until(
        || async { adapter.topic_stats(&queue_name).await.unwrap().depth == 1 },
        Duration::from_secs(20),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let stats = adapter.topic_stats(&queue_name).await.unwrap();
    assert_eq!(
        (stats.depth, stats.dlq_depth),
        (1, 3),
        "once, and only once"
    );
    let mut rx = adapter
        .consume_function_queue(&queue_name, 20)
        .await
        .expect("consume_function_queue should succeed");
    let message = within(5, "the one that went back", rx.recv())
        .await
        .unwrap();
    assert_eq!(message.message_id.as_deref(), Some("m-1"));
    adapter
        .ack_function_queue(&queue_name, message.delivery_id)
        .await
        .unwrap();
    assert_eq!(adapter.redrive_dlq(&queue_name).await.unwrap(), 3);
    adapter.shutdown().await;
}

/// What a pass hands back can take the broker a while, and until then it is
/// neither counted nor given to anybody. A short count is not said to be the
/// count now, and the next pass waits. Here another connection has one of them
/// for as long as the test wants, which looks the same.
#[tokio::test]
#[serial]
async fn a_slow_hand_back_is_waited_for_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_many_dead_letters(&adapter, &container.amqp_url(), 40).await;
    let dlq = format!("iii.__fn_queue::{queue_name}::dlq.queue");
    let connection = Connection::connect(&container.amqp_url(), ConnectionProperties::default())
        .await
        .unwrap();
    let elsewhere = connection.create_channel().await.unwrap();

    // The alarm keeps the pass open: it holds the first ones but m-1, which
    // waits for a confirm.
    container.alarm(true);
    let asked = ["m-1".to_string()];
    let take = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let got = elsewhere.basic_get(&dlq, BasicGetOptions { no_ack: false });
        got.await.unwrap().expect("it does not hold them all")
    };
    let (went, taken) = tokio::join!(
        adapter.redrive_dlq_messages(&queue_name, &asked, LOOK),
        take
    );
    assert!(went.is_err());

    let stats = within(1, "the counts", adapter.topic_stats(&queue_name));
    let stats = stats.await.unwrap();
    assert_eq!(stats.known_dlq_depth(), Some(39));
    assert!(stats.dlq_counted_at().is_some(), "a short count, as if now");
    let hand_back = async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let options = BasicNackOptions {
            requeue: true,
            ..Default::default()
        };
        taken.delivery.nack(options).await.unwrap();
    };
    let (seen, ()) = tokio::join!(dead_ids(&adapter, &queue_name), hand_back);
    assert_eq!(seen.len(), 39);
    assert!(!seen.contains(&asked[0]));
    let stats = adapter.topic_stats(&queue_name).await.unwrap();
    assert_eq!(
        (stats.known_dlq_depth(), stats.dlq_counted_at()),
        (Some(39), None)
    );

    // Whoever keeps one does not stop the rest for good.
    let kept = elsewhere.basic_get(&dlq, BasicGetOptions { no_ack: false });
    assert!(kept.await.unwrap().is_some());
    let seen = within(3, "the rest", dead_ids(&adapter, &queue_name)).await;
    assert_eq!(seen.len(), 38);
    container.alarm(false);
    connection.close(200, "done").await.unwrap();
    adapter.shutdown().await;
}

/// What a pass handed back is there for the next one, and counted, however
/// many they are and whatever kind of queue holds them. Only a classic queue
/// takes them back in their places (`in_order`).
async fn passes_one_after_another(url: &str, n: usize, in_order: bool) {
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), Arc::new(NoopInvoker))
            .await
            .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_many_dead_letters(&adapter, url, n).await;
    let ids = |dead: Vec<Value>| -> Vec<String> {
        let id = |message: &Value| message["id"].as_str().unwrap().to_string();
        dead.iter().map(id).collect()
    };
    for round in 1..=5 {
        let last = format!("m-{}", n - round);
        let found = adapter.discard_dlq_message(&queue_name, &last).await;
        assert!(found.unwrap(), "{last} of {n} is there");
        let left = (n - round) as u64;
        assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), left);
        let first = adapter.dlq_peek(&queue_name, 0, 2).await.unwrap();
        assert_eq!(first.len(), 2);
        if in_order {
            assert_eq!(ids(first), ["m-0", "m-1"]);
        }
        assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), left);
    }
    let mut all = ids(adapter.dlq_peek(&queue_name, 0, 10_000).await.unwrap());
    if !in_order {
        all.sort_by_key(|id| id[2..].parse::<usize>().unwrap());
    }
    let there: Vec<_> = (0..n - 5).map(|i| format!("m-{i}")).collect();
    assert_eq!(all, there);
    // More looks than a quorum queue gives a message back by itself.
    let few = n.min(10) as u64;
    for _ in 0..25 {
        let seen = adapter.dlq_peek(&queue_name, 0, few).await.unwrap();
        assert_eq!(seen.len() as u64, few.min(n as u64 - 5));
    }
    assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), n as u64 - 5);
    adapter.shutdown().await;
}

#[tokio::test]
#[serial]
async fn the_last_of_thousands_is_found_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    passes_one_after_another(&container.amqp_url(), 3_000, true).await;
}

#[tokio::test]
#[serial]
async fn passes_over_quorum_queues_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq_version("4").await else {
        return; // skip: docker not reachable
    };
    let url = container.quorum_url();
    passes_one_after_another(&url, 8, false).await;
    passes_one_after_another(&url, 1_000, false).await;
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// A search has so much time and no more. Then it says how far it came, and of
/// the ones it did not find not that they are gone. Everything is handed back.
#[tokio::test]
#[serial]
async fn a_search_that_runs_out_of_time_says_how_far_it_came_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let url = container.amqp_url();
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), Arc::new(NoopInvoker))
            .await
            .expect("rabbitmq adapter should connect");
    let n = 20_000;
    let queue_name = queue_with_many_dead_letters(&adapter, &url, n).await;
    let short = |short: Option<LookedAt>| {
        let LookedAt { looked_at, of } = short.expect("it did not get through");
        assert!(looked_at < of, "{looked_at} of {of}");
        assert_eq!(of, n as u64);
    };

    let brief = Duration::from_millis(60);
    let asked = ids(&["m-19999"]);
    let found = adapter.dlq_find(&queue_name, &asked, brief).await.unwrap();
    assert!(found.found.is_empty());
    short(found.short);
    for went in [
        adapter.redrive_dlq_messages(&queue_name, &asked, brief),
        adapter.discard_dlq_messages(&queue_name, &asked, brief),
    ] {
        let went = went.await.unwrap();
        assert!(went.found.is_empty());
        short(went.short);
    }
    // While somebody else has the turn, it did not even begin.
    let look = adapter.dlq_peek(&queue_name, 0, n as u64);
    let find = async {
        tokio::time::sleep(Duration::from_millis(5)).await;
        adapter.dlq_find(&queue_name, &asked, Duration::ZERO).await
    };
    let (seen, found) = tokio::join!(look, find);
    assert_eq!(seen.unwrap().len(), n);
    let none = LookedAt {
        looked_at: 0,
        of: n as u64,
    };
    assert_eq!(found.unwrap().short, Some(none));

    // With the time it takes, it is there, and one that is not is gone.
    let asked = ids(&["m-19999", "m-gone", "m-3"]);
    let found = adapter.dlq_find(&queue_name, &asked, LOOK).await.unwrap();
    let told: Vec<_> = found.found.iter().map(|dead| &dead["payload"]).collect();
    assert_eq!(told, [&json!({"n": 3}), &json!({"n": 19_999})]);
    assert_eq!(found.short, None);
    assert_eq!(adapter.dlq_count(&queue_name).await.unwrap(), n as u64);
    adapter.shutdown().await;
}

/// They come faster than anybody reads, and what is looked for is not there:
/// the search ends all the same, and the queue is whole after it.
#[tokio::test]
#[serial]
async fn a_search_ends_while_more_arrive_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq_version("4").await else {
        return; // skip: docker not reachable
    };
    let url = container.quorum_url();
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), Arc::new(NoopInvoker))
            .await
            .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_many_dead_letters(&adapter, &url, 500).await;
    let dlq = format!("iii.__fn_queue::{queue_name}::dlq.queue");
    let connection = Connection::connect(&url, ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    let arrive = tokio::spawn(async move {
        let mut came = 0;
        while stopped.try_recv().is_err() {
            for _ in 0..10 {
                let options = BasicPublishOptions::default();
                let properties = BasicProperties::default().with_delivery_mode(2);
                channel
                    .basic_publish("", &dlq, options, b"{}", properties)
                    .await
                    .unwrap();
                came += 1;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        came
    });

    let asked = ids(&["m-gone"]);
    let brief = Duration::from_secs(2);
    for _ in 0..3 {
        let search = adapter.dlq_find(&queue_name, &asked, brief);
        let found = within(6, "the search", search).await.unwrap();
        assert!(found.found.is_empty());
    }
    let went = adapter.redrive_dlq_messages(&queue_name, &asked, brief);
    assert!(within(6, "put back", went).await.unwrap().found.is_empty());
    stop.send(()).unwrap();
    let all = 500 + arrive.await.unwrap();
    let whole = || async { adapter.dlq_count(&queue_name).await.unwrap() == all };
    wait_until(whole, Duration::from_secs(10)).await;
    connection.close(200, "done").await.unwrap();
    adapter.shutdown().await;
}

/// The oldest is the one that gave up first, wherever the broker has it.
#[tokio::test]
#[serial]
async fn dead_letters_come_in_the_order_they_gave_up_in_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let url = container.amqp_url();
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), Arc::new(NoopInvoker))
            .await
            .expect("rabbitmq adapter should connect");
    // The first in the queue gave up last, as after a look at a quorum queue.
    let queue_name = queue_with_many(&adapter, &url, 5, |i| {
        // All that a broker writes of one: RabbitMQ 3 drops the header without it.
        let text = |text: &str| AMQPValue::LongString(text.into());
        let mut death = FieldTable::default();
        death.insert("time".into(), AMQPValue::Timestamp(1_000 - i as u64));
        death.insert("count".into(), AMQPValue::LongLongInt(1));
        for name in ["reason", "queue", "exchange"] {
            death.insert(name.into(), text("rejected"));
        }
        let keys = vec![text("key")];
        death.insert("routing-keys".into(), AMQPValue::FieldArray(keys.into()));
        let mut headers = FieldTable::default();
        let deaths = vec![AMQPValue::FieldTable(death)];
        headers.insert("x-death".into(), AMQPValue::FieldArray(deaths.into()));
        headers
    })
    .await;
    assert_eq!(
        dead_ids(&adapter, &queue_name).await,
        ["m-4", "m-3", "m-2", "m-1", "m-0"]
    );
    let asked = ids(&["m-0", "m-3", "m-1"]);
    let found = adapter.dlq_find(&queue_name, &asked, LOOK).await.unwrap();
    let told: Vec<_> = found.found.iter().map(|dead| &dead["id"]).collect();
    assert_eq!(told, ["m-3", "m-1", "m-0"]);
    adapter.shutdown().await;
}

/// Put back together, one that fails again at once has had its turn: it is
/// not put back over and over.
#[tokio::test]
#[serial]
async fn putting_all_back_ends_when_they_fail_again_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 30).await;
    let first = adapter.dlq_peek(&queue_name, 0, 1).await.unwrap()[0]["failed_at"]
        .as_u64()
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    assert!((now - 60..=now + 1).contains(&first), "gave up at {first}");
    tokio::time::sleep(Duration::from_millis(1100)).await;

    let mut rx = adapter
        .consume_function_queue(&queue_name, 30)
        .await
        .expect("consume_function_queue should succeed");
    let fail = async {
        let mut failed = 0;
        while failed < 30 {
            let message = rx.recv().await.unwrap();
            adapter
                .nack_function_queue(&queue_name, message.delivery_id, 0, 0)
                .await
                .unwrap();
            failed += 1;
        }
        // Past the thirty: only what was put back twice.
        while let Ok(Some(message)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await
        {
            failed += 1;
            adapter
                .nack_function_queue(&queue_name, message.delivery_id, 0, 0)
                .await
                .unwrap();
            assert!(failed < 60, "put back over and over");
        }
        failed
    };
    let (went, failed) = tokio::join!(
        within(20, "all of them", adapter.redrive_dlq(&queue_name)),
        fail
    );
    assert_eq!((went.unwrap(), failed), (30, 30));
    let again = adapter.dlq_peek(&queue_name, 0, 100).await.unwrap();
    assert_eq!(again.len(), 30);
    // When it gave up says that it did again.
    assert!(again[0]["failed_at"].as_u64().unwrap() > first);
    adapter.shutdown().await;
}

/// Without its broker the worker knows no count: an error, never zero.
#[tokio::test]
#[serial]
async fn counts_without_a_broker_are_an_error_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 1).await;
    let stats = adapter.topic_stats(&queue_name).await.unwrap();
    assert_eq!((stats.depth, stats.dlq_depth), (0, 1));
    // A topic without a queue of its own on the broker: nothing is in it.
    let none = adapter.topic_stats("e2e-rmq-nothing").await.unwrap();
    assert_eq!((none.depth, none.dlq_depth), (0, 0));

    drop(container);
    let error = adapter.topic_stats(&queue_name).await.unwrap_err();
    assert!(!error.to_string().contains("amqp://"), "{error}");
    assert!(adapter.dlq_peek(&queue_name, 0, 10).await.is_err());
    adapter.shutdown().await;
}

/// More calls at once than the connection has channels: they go on, each.
#[tokio::test]
#[serial]
async fn counts_at_once_do_not_run_out_of_channels_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let url = format!("{}?channel_max=4", container.amqp_url());
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), Arc::new(NoopInvoker))
            .await
            .expect("rabbitmq adapter should connect");
    let queue_name = queue_with_dead_letters(&adapter, 1).await;
    for _ in 0..5 {
        let counts = (0..20).map(|_| adapter.topic_stats(&queue_name));
        for stats in futures::future::join_all(counts).await {
            let stats = stats.unwrap();
            assert_eq!((stats.depth, stats.dlq_depth), (0, 1));
        }
    }
    adapter.shutdown().await;
}

/// A missing passive declaration is an AMQP channel-level error. DLQ
/// inspection must isolate that failure from the channel used by consumers.
#[tokio::test]
#[serial]
async fn missing_dlq_inspection_does_not_close_consumer_channel() {
    let container = docker::start_rabbitmq()
        .await
        .expect("Docker and a healthy RabbitMQ container are required for this E2E test");

    let invoker: Arc<dyn Invoker> = Arc::new(NoopInvoker);
    let adapter =
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": container.amqp_url()})), invoker)
            .await
            .expect("rabbitmq adapter should connect");

    let missing_topic = format!("e2e-rmq-missing-{}", Uuid::new_v4());
    assert!(
        adapter.dlq_count(&missing_topic).await.is_err(),
        "missing DLQ inspection should report the broker error"
    );

    let queue_name = format!("e2e-rmq-after-missing-{}", Uuid::new_v4());
    adapter
        .setup_function_queue(&queue_name, &FunctionQueueConfig::default())
        .await
        .expect("function queue topology should still be configurable");
    let receiver = adapter
        .consume_function_queue(&queue_name, 1)
        .await
        .expect("consumer channel should remain open after failed DLQ inspection");

    drop(receiver);
    adapter.shutdown().await;
}

/// (c) Priority ordering: 3 messages, published with `priority_field`
/// values 1, 9, 5 -- in that order -- onto a subscriber queue declared with
/// `max_priority: 10`, all BEFORE any consumer attaches (the topology is
/// pre-declared by hand via a raw `lapin` channel so the fanout-published
/// messages have somewhere to land). `subscribe()` is only called after all
/// three are confirmed-published, so the very first delivery already
/// reflects priority order: 9, 5, 1.
#[tokio::test]
#[serial]
async fn priority_ordering_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let Some(iii) = engine::connect_fresh().await else {
        return; // skip: engine not reachable
    };

    let invoker = Arc::new(FunctionInvoker::new(iii.clone()));
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url(), "priority_field": "priority"})),
        invoker,
    )
    .await
    .expect("rabbitmq adapter should connect");

    let function_id = format!("queue.e2e.rabbitmq.priority.{}", Uuid::new_v4());
    let order = Arc::new(Mutex::new(Vec::<u64>::new()));
    {
        let order = order.clone();
        iii.register_function(
            function_id.as_str(),
            RegisterFunction::new_async(move |payload: Value| {
                let order = order.clone();
                async move {
                    let marker = payload.get("marker").and_then(|v| v.as_u64()).unwrap_or(0);
                    order.lock().await.push(marker);
                    Ok::<Value, Error>(json!({"ok": true}))
                }
            }),
        );
    }

    let topic = format!("e2e-rmq-priority-{}", Uuid::new_v4());
    let sub_id = "sub-priority-1";

    let raw_connection =
        Connection::connect(&container.amqp_url(), ConnectionProperties::default())
            .await
            .expect("raw amqp connection");
    let raw_channel = raw_connection
        .create_channel()
        .await
        .expect("raw amqp channel");
    predeclare_priority_subscriber_queue(&raw_channel, &topic, sub_id, 10).await;

    for p in [1u64, 9, 5] {
        adapter
            .enqueue(&topic, json!({"marker": p, "priority": p}), None, None)
            .await
            .unwrap();
    }

    // No consumer exists yet at this point -- all three publishes above were
    // already broker-confirmed (`Publisher::publish` awaits the publish
    // confirm) before `subscribe` is called below.
    adapter
        .subscribe(
            &topic,
            sub_id,
            Subscriber::new(&function_id),
            Some(SubscriberQueueConfig {
                max_priority: Some(10),
                concurrency: Some(1),
                ..Default::default()
            }),
        )
        .await;

    wait_until(
        || {
            let order = order.clone();
            async move { order.lock().await.len() >= 3 }
        },
        Duration::from_secs(10),
    )
    .await;

    assert_eq!(
        *order.lock().await,
        vec![9, 5, 1],
        "priority queue should drain highest-priority-first"
    );

    adapter.unsubscribe(&topic, sub_id, Duration::ZERO).await;
    adapter.shutdown().await;
    let _ = raw_connection.close(200, "test done").await;
    iii.shutdown_async().await;
}

/// Unsubscribe detaches the consumer but keeps the durable queue bound to
/// the fanout exchange: messages published while detached buffer on the
/// broker, and a same-id resubscribe drains them. This is the contract that
/// makes routine subscriber disconnects lossless — deleting the queue on
/// unsubscribe destroyed exactly this backlog.
#[tokio::test]
#[serial]
async fn unsubscribe_keeps_backlog_for_same_id_resubscribe_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };

    let invoker = Arc::new(RecordingInvoker::default());
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        invoker.clone(),
    )
    .await
    .expect("rabbitmq adapter should connect");

    let topic = format!("e2e-rmq-rearm-{}", Uuid::new_v4());
    let sub_id = "sub-rearm-1";
    adapter
        .subscribe(&topic, sub_id, Subscriber::new("rearm-fn"), None)
        .await;
    // Give the consumer task a beat to attach before the first publish --
    // same as basic_delivery.
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();
    wait_until(
        || {
            let invoker = invoker.clone();
            async move { invoker.deliveries.lock().await.len() == 1 }
        },
        Duration::from_secs(10),
    )
    .await;

    adapter.unsubscribe(&topic, sub_id, Duration::ZERO).await;
    // Published while detached: both enqueues are broker-confirmed
    // (`Publisher::publish` awaits the confirm), so they are already in the
    // still-bound queue when we assert nothing got delivered.
    adapter
        .enqueue(&topic, json!({"n": 2}), None, None)
        .await
        .unwrap();
    adapter
        .enqueue(&topic, json!({"n": 3}), None, None)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        invoker.deliveries.lock().await.len(),
        1,
        "nothing may be delivered while detached"
    );

    adapter
        .subscribe(&topic, sub_id, Subscriber::new("rearm-fn"), None)
        .await;
    wait_until(
        || {
            let invoker = invoker.clone();
            async move { invoker.deliveries.lock().await.len() == 3 }
        },
        Duration::from_secs(10),
    )
    .await;
    let deliveries = invoker.deliveries.lock().await.clone();
    assert!(
        deliveries.contains(&json!({"n": 2})) && deliveries.contains(&json!({"n": 3})),
        "the detached-period backlog must drain on resubscribe, got: {deliveries:?}"
    );

    adapter.unsubscribe(&topic, sub_id, Duration::ZERO).await;
    adapter.shutdown().await;
}

/// (d) Fifo mode: 10 messages published in order are delivered in the same
/// order. Handler sleeps a small jittered delay so a broken fifo consumer
/// (e.g. one that spawns handlers concurrently instead of processing them
/// one at a time) would visibly scramble the order.
#[tokio::test]
#[serial]
async fn fifo_mode_preserves_order_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let Some(iii) = engine::connect_fresh().await else {
        return; // skip: engine not reachable
    };

    let invoker = Arc::new(FunctionInvoker::new(iii.clone()));
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url(), "queue_mode": "fifo"})),
        invoker,
    )
    .await
    .expect("rabbitmq adapter should connect");

    let function_id = format!("queue.e2e.rabbitmq.fifo.{}", Uuid::new_v4());
    let order = Arc::new(Mutex::new(Vec::<u64>::new()));
    {
        let order = order.clone();
        iii.register_function(
            function_id.as_str(),
            RegisterFunction::new_async(move |payload: Value| {
                let order = order.clone();
                async move {
                    let n = payload.get("n").and_then(|v| v.as_u64()).unwrap_or(0);
                    tokio::time::sleep(Duration::from_millis((n % 3) * 5)).await;
                    order.lock().await.push(n);
                    Ok::<Value, Error>(json!({"ok": true}))
                }
            }),
        );
    }

    let topic = format!("e2e-rmq-fifo-{}", Uuid::new_v4());
    adapter
        .subscribe(
            &topic,
            "sub-fifo-1",
            Subscriber::new(&function_id),
            Some(SubscriberQueueConfig {
                queue_mode: Some("fifo".to_string()),
                concurrency: Some(1),
                ..Default::default()
            }),
        )
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    for n in 0..10u64 {
        adapter
            .enqueue(&topic, json!({"n": n}), None, None)
            .await
            .unwrap();
    }

    wait_until(
        || {
            let order = order.clone();
            async move { order.lock().await.len() >= 10 }
        },
        Duration::from_secs(15),
    )
    .await;

    let expected: Vec<u64> = (0..10).collect();
    assert_eq!(
        *order.lock().await,
        expected,
        "fifo mode should preserve publish order"
    );

    adapter
        .unsubscribe(&topic, "sub-fifo-1", Duration::ZERO)
        .await;
    adapter.shutdown().await;
    iii.shutdown_async().await;
}

/// KAN-285: with both `ring` and `aws-lc-rs` compiled in, rustls cannot pick a
/// process-level CryptoProvider on its own and the lapin io-loop thread
/// panicked on the first `amqps://` connect. The adapter must install one.
#[tokio::test]
#[serial]
async fn amqps_connects_with_a_process_default_crypto_provider() {
    let Some(container) = docker::start_rabbitmq_tls().await else {
        return; // skip: docker or openssl not available
    };
    // Configure trust before the child starts its runtime: mutating this process's
    // environment while other test or native-library threads run is unsound.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "amqps_child_connect", "--ignored", "--nocapture"])
        .env("SSL_CERT_DIR", container.ca_dir())
        .env("QUEUE_TEST_AMQPS_URL", container.amqps_url())
        .output()
        .expect("start isolated AMQPS probe");
    assert!(
        output.status.success(),
        "AMQPS probe failed: {}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "AMQPS probe did not execute"
    );
}

#[tokio::test]
#[ignore = "launched by amqps_connects_with_a_process_default_crypto_provider"]
async fn amqps_child_connect() {
    let url = std::env::var("QUEUE_TEST_AMQPS_URL").expect("parent supplies AMQPS URL");
    let invoker: Arc<dyn Invoker> = Arc::new(NoopInvoker);
    let adapter = tokio::time::timeout(
        Duration::from_secs(30),
        RabbitMQAdapter::from_config(Some(&json!({"amqp_url": url})), invoker),
    )
    .await
    .expect("amqps connect must not hang")
    .expect("rabbitmq adapter should connect over amqps");
    adapter.shutdown().await;
}

/// A broker that drops the connection (a restart, say) is noticed by the
/// adapter, and publishing then fails with one clear error instead of a
/// channel error per call.
#[tokio::test]
#[serial]
async fn a_dropped_connection_is_noticed_and_publish_fails_clearly_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        Arc::new(NoopInvoker),
    )
    .await
    .expect("rabbitmq adapter should connect");

    assert!(
        tokio::time::timeout(Duration::from_millis(300), adapter.connection_lost())
            .await
            .is_err(),
        "a live connection is not reported lost"
    );

    container.close_all_connections();
    tokio::time::timeout(Duration::from_secs(20), adapter.connection_lost())
        .await
        .expect("the dropped connection should be noticed");

    let error = adapter
        .publish_to_function_queue(
            "e2e-lost",
            "app::fn",
            json!({}),
            "m-1",
            0,
            0,
            None,
            None,
            None,
            None,
        )
        .await
        .expect_err("publishing on a dropped connection must fail");
    assert!(
        error.to_string().contains("connection is down"),
        "unexpected error: {error}"
    );
    adapter.shutdown().await;
}

/// Fails every delivery and stamps when each one arrived.
#[derive(Default)]
struct FailingInvoker {
    arrivals: Mutex<Vec<Instant>>,
}

#[async_trait]
impl TestInvoker for FailingInvoker {
    async fn call(&self, _subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        self.arrivals.lock().await.push(Instant::now());
        Err("boom".to_string())
    }
}
test_invoker!(FailingInvoker);

/// A topic subscriber that fails every attempt, with a 300 ms base backoff:
/// the attempts are spaced 300 ms then 600 ms apart (exponential), and once
/// they are spent `topic_stats`, `dlq_count` and `dlq_messages` see the
/// dead-lettered job. Both defects were found on iii cloud, which runs the
/// queue on RabbitMQ: the retries ran back to back and the DLQ and stats
/// calls answered zeros.
#[tokio::test]
#[serial]
async fn failing_topic_job_backs_off_then_shows_in_stats_and_dlq() {
    let container = docker::start_rabbitmq()
        .await
        .expect("Docker and a healthy RabbitMQ container are required for this E2E test");

    let invoker = Arc::new(FailingInvoker::default());
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        invoker.clone(),
    )
    .await
    .expect("rabbitmq adapter should connect");

    let topic = format!("e2e-rmq-dlq-{}", Uuid::new_v4());
    let config: SubscriberQueueConfig =
        serde_json::from_value(json!({"max_retries": 3, "backoff_delay_ms": 300})).unwrap();
    adapter
        .subscribe(&topic, "sub-1", Subscriber::new("fail-fn"), Some(config))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();

    wait_until(
        || {
            let adapter = &adapter;
            let topic = topic.clone();
            async move { adapter.dlq_count(&topic).await.unwrap_or(0) == 1 }
        },
        Duration::from_secs(10),
    )
    .await;

    let arrivals = invoker.arrivals.lock().await.clone();
    assert_eq!(arrivals.len(), 3, "three attempts");
    let gaps: Vec<u128> = arrivals
        .windows(2)
        .map(|w| (w[1] - w[0]).as_millis())
        .collect();
    assert!(
        gaps[0] >= 280 && gaps[1] >= 580,
        "attempts must back off 300 ms then 600 ms, got {gaps:?}"
    );

    let stats = adapter.topic_stats(&topic).await.unwrap();
    assert_eq!((stats.depth, stats.dlq_depth), (0, 1));
    let dead = adapter.dlq_peek(&topic, 0, 10).await.unwrap();
    assert_eq!(dead.len(), 1);
    assert_eq!(dead[0]["payload"], json!({"n": 1}));

    adapter.unsubscribe(&topic, "sub-1", Duration::ZERO).await;
    adapter.shutdown().await;
}

#[derive(Default)]
struct SplitInvoker {
    ok_calls: Mutex<u32>,
}

#[async_trait]
impl TestInvoker for SplitInvoker {
    async fn call(&self, subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        if subscriber == "ok-fn" {
            *self.ok_calls.lock().await += 1;
            Ok(None)
        } else {
            Err("boom".to_string())
        }
    }
}
test_invoker!(SplitInvoker);

/// Redriving one subscription's DLQ puts the job back on that subscription
/// only: the healthy subscriber of the topic does not run it again.
#[tokio::test]
#[serial]
async fn redrive_goes_to_the_failing_subscription_only() {
    let container = docker::start_rabbitmq()
        .await
        .expect("Docker and a healthy RabbitMQ container are required for this E2E test");
    let invoker = Arc::new(SplitInvoker::default());
    let adapter = RabbitMQAdapter::from_config(
        Some(&json!({"amqp_url": container.amqp_url()})),
        invoker.clone(),
    )
    .await
    .expect("rabbitmq adapter should connect");

    let topic = format!("e2e-rmq-redrive-{}", Uuid::new_v4());
    let fast: SubscriberQueueConfig =
        serde_json::from_value(json!({"backoff_delay_ms": 10})).unwrap();
    adapter
        .subscribe(&topic, "good", Subscriber::new("ok-fn"), Some(fast.clone()))
        .await;
    adapter
        .subscribe(&topic, "bad", Subscriber::new("fail-fn"), Some(fast))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();
    wait_until(
        || {
            let adapter = &adapter;
            let topic = topic.clone();
            async move { adapter.dlq_count(&topic).await.unwrap_or(0) == 1 }
        },
        Duration::from_secs(10),
    )
    .await;

    assert_eq!(adapter.redrive_dlq(&topic).await.unwrap(), 1);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        *invoker.ok_calls.lock().await,
        1,
        "healthy subscriber ran the job once"
    );

    adapter.shutdown().await;
}

/// Takes `work` per call, records starts and finishes, and fails or succeeds
/// as told.
struct SlowInvoker {
    work: Duration,
    fail: bool,
    started: Mutex<u32>,
    finished: Mutex<u32>,
}

impl SlowInvoker {
    fn new(work: Duration, fail: bool) -> Arc<Self> {
        Arc::new(Self {
            work,
            fail,
            started: Mutex::new(0),
            finished: Mutex::new(0),
        })
    }
}

#[async_trait]
impl TestInvoker for SlowInvoker {
    async fn call(&self, _subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        *self.started.lock().await += 1;
        tokio::time::sleep(self.work).await;
        *self.finished.lock().await += 1;
        if self.fail {
            Err("boom".into())
        } else {
            Ok(None)
        }
    }
}
test_invoker!(SlowInvoker);

async fn connect(
    container: &docker::RabbitMqContainer,
    invoker: Arc<dyn Invoker>,
    drain: Duration,
) -> RabbitMQAdapter {
    RabbitMQAdapter::from_config(Some(&json!({"amqp_url": container.amqp_url()})), invoker)
        .await
        .expect("rabbitmq adapter should connect")
        .with_shutdown_drain(drain)
}

fn fast_retry(ms: u64) -> Option<SubscriberQueueConfig> {
    Some(serde_json::from_value(json!({"backoff_delay_ms": ms})).unwrap())
}

/// A stop while a job is running lets it finish and ack: it is not run a
/// second time by whoever starts next.
#[tokio::test]
#[serial]
async fn stop_lets_an_in_flight_job_finish() {
    let container = docker::start_rabbitmq().await.expect("docker rabbitmq");
    let invoker = SlowInvoker::new(Duration::from_millis(1500), false);
    let adapter = connect(&container, invoker.clone(), Duration::from_secs(10)).await;
    let topic = format!("e2e-rmq-stop-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub", Subscriber::new("slow"), None)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();
    wait_until(
        || {
            let invoker = invoker.clone();
            async move { *invoker.started.lock().await == 1 }
        },
        Duration::from_secs(10),
    )
    .await;

    adapter.shutdown().await;
    assert_eq!(
        *invoker.finished.lock().await,
        1,
        "the job finished before the stop returned"
    );

    let next = SlowInvoker::new(Duration::ZERO, false);
    let adapter = connect(&container, next.clone(), Duration::from_secs(1)).await;
    adapter
        .subscribe(&topic, "sub", Subscriber::new("slow"), None)
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        *next.started.lock().await,
        0,
        "an acked job is not run again"
    );
    adapter.shutdown().await;
}

/// A job still running when the drain ends goes back to the queue and runs on
/// the next worker, with the attempts it had made kept: it fails 3 times in
/// all, then reaches the DLQ with `retries` 3.
#[tokio::test]
#[serial]
async fn stop_past_the_drain_requeues_the_job_with_its_attempts() {
    let container = docker::start_rabbitmq().await.expect("docker rabbitmq");
    let stuck = SlowInvoker::new(Duration::from_secs(60), true);
    let adapter = connect(&container, stuck.clone(), Duration::from_millis(300)).await;
    let topic = format!("e2e-rmq-cut-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), fast_retry(50))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();
    wait_until(
        || {
            let stuck = stuck.clone();
            async move { *stuck.started.lock().await == 1 }
        },
        Duration::from_secs(10),
    )
    .await;
    adapter.shutdown().await;

    let next = SlowInvoker::new(Duration::ZERO, true);
    let adapter = connect(&container, next.clone(), Duration::from_secs(1)).await;
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), fast_retry(50))
        .await;
    wait_until(
        || {
            let adapter = &adapter;
            let topic = topic.clone();
            async move { adapter.dlq_count(&topic).await.unwrap_or(0) == 1 }
        },
        Duration::from_secs(10),
    )
    .await;
    assert_eq!(
        *next.started.lock().await,
        3,
        "the cut run did not count as an attempt"
    );
    let dead = adapter.dlq_peek(&topic, 0, 1).await.unwrap();
    assert_eq!(dead[0]["retries"], json!(3));
    adapter.shutdown().await;
}

/// A job waiting out its retry delay when the worker stops is retried by the
/// next one, and still reaches the DLQ after its attempts.
#[tokio::test]
#[serial]
async fn stop_while_a_job_waits_for_its_retry() {
    let container = docker::start_rabbitmq().await.expect("docker rabbitmq");
    let failing = SlowInvoker::new(Duration::ZERO, true);
    let adapter = connect(&container, failing.clone(), Duration::from_secs(5)).await;
    let topic = format!("e2e-rmq-wait-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), fast_retry(1500))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"n": 1}), None, None)
        .await
        .unwrap();
    wait_until(
        || {
            let failing = failing.clone();
            async move { *failing.finished.lock().await == 1 }
        },
        Duration::from_secs(10),
    )
    .await;
    adapter.shutdown().await;

    let next = SlowInvoker::new(Duration::ZERO, true);
    let adapter = connect(&container, next.clone(), Duration::from_secs(1)).await;
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), fast_retry(100))
        .await;
    wait_until(
        || {
            let adapter = &adapter;
            let topic = topic.clone();
            async move { adapter.dlq_count(&topic).await.unwrap_or(0) == 1 }
        },
        Duration::from_secs(15),
    )
    .await;
    assert_eq!(
        *next.started.lock().await,
        2,
        "attempts 2 and 3 ran on the next worker"
    );
    adapter.shutdown().await;
}

/// An idle queue adds no wait to a stop.
#[tokio::test]
#[serial]
async fn stop_of_an_idle_queue_is_quick() {
    let container = docker::start_rabbitmq().await.expect("docker rabbitmq");
    let adapter = connect(
        &container,
        SlowInvoker::new(Duration::ZERO, false),
        Duration::from_secs(8),
    )
    .await;
    let topic = format!("e2e-rmq-idle-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), None)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let t = Instant::now();
    adapter.shutdown().await;
    let took = t.elapsed();
    eprintln!("idle shutdown took {took:?}");
    assert!(took < Duration::from_millis(500), "idle stop took {took:?}");
}

/// A change of the adapter under a publisher that does not stop: the
/// subscriber gets each message one time. From a builtin store, what was
/// published before the broker took over may stay behind, and nothing comes twice.
#[tokio::test]
#[serial]
async fn an_adapter_change_delivers_each_message_once_connect_or_skip() {
    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let url = json!({"amqp_url": container.amqp_url()});
    for from_builtin in [false, true] {
        let invoker = Arc::new(RecordingInvoker::default());
        let rabbit = || async {
            let adapter = RabbitMQAdapter::from_config(Some(&url), invoker.clone())
                .await
                .expect("rabbitmq adapter should connect");
            Arc::new(adapter) as Arc<dyn QueueAdapter>
        };
        let old: Arc<dyn QueueAdapter> = if from_builtin {
            let store = Arc::new(InMemoryStore::new());
            Arc::new(BuiltinAdapter::new(store, invoker.clone()))
        } else {
            rabbit().await
        };
        let live = Arc::new(SwappableAdapter::new(old.clone(), "old"));
        let subscribers = Subscribers::new(live.clone());
        let topic = format!("e2e-rmq-change-{}", Uuid::new_v4());
        subscribers
            .register(RegisteredSubscriber {
                id: "obs-1".to_string(),
                spec: serde_json::from_value(json!({"topic": topic})).unwrap(),
                target: None,
            })
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;

        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let publisher = tokio::spawn({
            let (live, topic, stop) = (live.clone(), topic.clone(), stop.clone());
            async move {
                let mut n = 0u64;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    live.enqueue(&topic, json!(n), None, None).await.unwrap();
                    n += 1;
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                n
            }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        let next = rabbit().await;
        subscribers
            .take_over(&live, next.clone(), "new".to_string())
            .await;
        let taken_over = invoker.deliveries.lock().await.len();
        tokio::time::sleep(Duration::from_millis(200)).await;
        old.shutdown().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let published = publisher.await.unwrap();

        tokio::time::sleep(Duration::from_secs(3)).await;
        let mut got: Vec<u64> = invoker
            .deliveries
            .lock()
            .await
            .iter()
            .map(|data| data.as_u64().unwrap())
            .collect();
        let all = got.len();
        got.sort_unstable();
        got.dedup();
        let missing: Vec<u64> = (0..published).filter(|n| !got.contains(n)).collect();
        println!(
            "from builtin {from_builtin}: published {published}, delivered {all}, \
             before the change {taken_over}, missing {missing:?}"
        );
        assert_eq!(all, got.len(), "a message came twice");
        if from_builtin {
            // Only what the builtin store had not handed out stays behind.
            let last_missing = missing.last().copied().unwrap_or(0);
            assert!(last_missing < published / 2, "{missing:?}");
        } else {
            assert!(missing.is_empty(), "{missing:?}");
        }
        next.shutdown().await;
    }
}

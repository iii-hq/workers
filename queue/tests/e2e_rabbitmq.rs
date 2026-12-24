#![cfg(feature = "rabbitmq")]

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iii_queue::adapter::{FunctionQueueConfig, QueueAdapter};
use iii_queue::adapters::rabbitmq::RabbitMQAdapter;
use iii_queue::subscriber_config::SubscriberQueueConfig;
use iii_queue::subscribers::{Invoker, Subscriber};
use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use lapin::options::{ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions};
use lapin::types::{AMQPValue, FieldTable};
use lapin::{Channel, Connection, ConnectionProperties, ExchangeKind};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::Mutex;
use tokio::time::Instant;
use uuid::Uuid;

use common::docker;
use common::engine;
use common::invoker::FunctionInvoker;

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
impl Invoker for NoopInvoker {
    async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
        panic!("NoopInvoker::call should never be invoked in this test")
    }
}

/// Records every delivery's payload — for adapter-direct tests that need a
/// broker but no live engine.
#[derive(Default)]
struct RecordingInvoker {
    deliveries: Mutex<Vec<Value>>,
}

#[async_trait]
impl Invoker for RecordingInvoker {
    /// The default [`Invoker::deliver`] calls this with the subscriber id.
    async fn call(&self, _subscriber: &str, payload: Value) -> Result<Option<Value>, String> {
        self.deliveries.lock().await.push(payload);
        Ok(None)
    }
}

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

    let messages = adapter.dlq_messages(&queue_name, 10).await.unwrap();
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
impl Invoker for FailingInvoker {
    async fn call(&self, _subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        self.arrivals.lock().await.push(Instant::now());
        Err("boom".to_string())
    }
}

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
    let dead = adapter.dlq_messages(&topic, 10).await.unwrap();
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
impl Invoker for SplitInvoker {
    async fn call(&self, subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        if subscriber == "ok-fn" {
            *self.ok_calls.lock().await += 1;
            Ok(None)
        } else {
            Err("boom".to_string())
        }
    }
}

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
impl Invoker for SlowInvoker {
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
    let dead = adapter.dlq_messages(&topic, 1).await.unwrap();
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

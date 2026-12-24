//! A look at a dead-letter queue leaves every message there.
//!
//! RabbitMQ counts how often a message was returned to a quorum queue, and
//! deletes it past a limit when the queue has no dead-letter exchange, as a
//! DLQ has none. The limit is 20 by default from 4.0 on, and any number by
//! policy. Which returns count differs by version, so these run against the
//! ones in `III_QUEUE_RABBITMQ_VERSIONS` (`3.13,4.0,4.2,4.4`); 4.2 when unset,
//! the last one that counts them all.

#![cfg(feature = "rabbitmq")]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use iii_queue::adapter::{FunctionQueueConfig, QueueAdapter, QueueMessage};
use iii_queue::adapters::rabbitmq::RabbitMQAdapter;
use iii_queue::subscriber_config::SubscriberQueueConfig;
use iii_queue::subscribers::{Invoker, Subscriber};
use lapin::message::Delivery;
use lapin::options::{BasicConsumeOptions, BasicNackOptions, BasicQosOptions};
use lapin::types::FieldTable;
use lapin::{Channel, Connection, ConnectionProperties};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::mpsc;
use tokio::time::Instant;
use uuid::Uuid;

use common::docker::{self, RabbitMqContainer};

const DEAD: usize = 50;

fn versions() -> Vec<String> {
    std::env::var("III_QUEUE_RABBITMQ_VERSIONS")
        .unwrap_or_else(|_| "4.2".into())
        .split(',')
        .map(|version| version.trim().to_string())
        .collect()
}

/// A broker of `version` whose queues are quorum queues, with the limit it
/// has by default or with one set by policy.
async fn broker(version: &str, limit: Option<i32>) -> RabbitMqContainer {
    let container = docker::start_rabbitmq_version(version)
        .await
        .expect("Docker and a healthy RabbitMQ container are required for this E2E test");
    container.quorum_by_default();
    if let Some(limit) = limit {
        container.limit_deliveries(limit);
    }
    container
}

struct FailingInvoker;

#[async_trait]
impl Invoker for FailingInvoker {
    async fn call(&self, _subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        Err("boom".to_string())
    }
}

/// Fails every job until it is `well`, and then counts what each one ran.
#[derive(Default)]
struct Recovering {
    well: AtomicBool,
    ran: Mutex<BTreeMap<String, BTreeSet<u64>>>,
}

#[async_trait]
impl Invoker for Recovering {
    async fn call(&self, subscriber: &str, payload: Value) -> Result<Option<Value>, String> {
        if !self.well.load(Ordering::SeqCst) {
            return Err("boom".to_string());
        }
        let mut ran = self.ran.lock().unwrap();
        let jobs = ran.entry(subscriber.to_string()).or_default();
        jobs.insert(payload["n"].as_u64().unwrap());
        Ok(None)
    }
}

async fn adapter(container: &RabbitMqContainer) -> RabbitMQAdapter {
    adapter_with(container, Arc::new(FailingInvoker)).await
}

async fn adapter_with(container: &RabbitMqContainer, invoker: Arc<dyn Invoker>) -> RabbitMQAdapter {
    let config = json!({"amqp_url": container.amqp_url(), "max_attempts": 1});
    RabbitMQAdapter::from_config(Some(&config), invoker)
        .await
        .expect("rabbitmq adapter should connect")
}

async fn until_dead(adapter: &RabbitMQAdapter, topic: &str, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let now = adapter.dlq_count(topic).await.unwrap_or(0) as usize;
        if now == count {
            return;
        }
        assert!(Instant::now() < deadline, "{now} dead, not {count}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A function queue whose `DEAD` messages all gave up, and its consumer.
async fn dead_function_queue(adapter: &RabbitMQAdapter) -> (String, mpsc::Receiver<QueueMessage>) {
    let queue = format!("look-{}", Uuid::new_v4());
    let config = FunctionQueueConfig {
        max_retries: 0,
        ..FunctionQueueConfig::default()
    };
    adapter.setup_function_queue(&queue, &config).await.unwrap();
    for n in 0..DEAD {
        let id = format!("m-{n:02}");
        adapter
            .publish_to_function_queue(
                &queue,
                "f",
                json!({ "n": n }),
                &id,
                0,
                10,
                None,
                None,
                None,
                Some(3),
            )
            .await
            .unwrap();
    }
    let mut line = adapter.consume_function_queue(&queue, 1).await.unwrap();
    for _ in 0..DEAD {
        let message = line.recv().await.unwrap();
        adapter
            .nack_function_queue(&queue, message.delivery_id, message.attempt, 0)
            .await
            .unwrap();
    }
    until_dead(adapter, &queue, DEAD).await;
    (queue, line)
}

/// A topic whose five messages gave up at its one subscriber.
async fn dead_topic(adapter: &RabbitMQAdapter) -> String {
    let topic = format!("look-{}", Uuid::new_v4());
    let config: SubscriberQueueConfig = serde_json::from_value(json!({})).unwrap();
    adapter
        .subscribe(&topic, "sub", Subscriber::new("f"), Some(config))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for n in 0..5 {
        adapter
            .enqueue(&topic, json!({ "n": n }), None, None)
            .await
            .unwrap();
    }
    until_dead(adapter, &topic, 5).await;
    topic
}

fn dlq_of(queue: &str) -> String {
    format!("iii.__fn_queue::{queue}::dlq.queue")
}

fn expected_ids() -> Vec<String> {
    (0..DEAD).map(|n| format!("m-{n:02}")).collect()
}

/// The dead letters as a person sees them, in the order they come.
async fn seen(adapter: &RabbitMQAdapter, topic: &str) -> Vec<Value> {
    adapter.dlq_peek(topic, 0, 300).await.unwrap()
}

fn ids(seen: &[Value]) -> Vec<String> {
    let ids = seen.iter().map(|dead| dead["id"].as_str().unwrap().into());
    let mut ids: Vec<String> = ids.collect();
    ids.sort();
    ids
}

async fn look(adapter: &RabbitMQAdapter, topic: &str) -> Vec<String> {
    ids(&seen(adapter, topic).await)
}

/// Takes every message of a queue with a client of its own.
async fn hold(container: &RabbitMqContainer, queue: &str) -> (Connection, Channel, Vec<Delivery>) {
    let connection =
        Connection::connect(&container.amqp_url(), ConnectionProperties::default()).await;
    let connection = connection.unwrap();
    let channel = connection.create_channel().await.unwrap();
    let qos = BasicQosOptions::default();
    channel.basic_qos(1_000, qos).await.unwrap();
    let mut consumer = channel
        .basic_consume(
            queue,
            "",
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await
        .unwrap();
    let mut held = Vec::new();
    while let Ok(Some(delivery)) =
        tokio::time::timeout(Duration::from_millis(500), consumer.next()).await
    {
        held.push(delivery.unwrap());
    }
    (connection, channel, held)
}

/// What a dead letter is, without what the broker counts on it.
fn what_it_is(delivery: &Delivery) -> String {
    let mut headers: Vec<String> = delivery
        .properties
        .headers()
        .iter()
        .flat_map(|headers| headers.inner())
        .filter(|(name, _)| !["x-delivery-count", "x-acquired-count"].contains(&name.as_str()))
        .map(|(name, value)| format!("{name}={value:?}"))
        .collect();
    headers.sort();
    let properties = &delivery.properties;
    format!(
        "{:?} {:?} {:?} {:?} {headers:?} {}",
        properties.message_id(),
        properties.priority(),
        properties.delivery_mode(),
        properties.content_type(),
        String::from_utf8_lossy(&delivery.data)
    )
}

async fn what_is_there(container: &RabbitMqContainer, queue: &str) -> Vec<String> {
    let (connection, _channel, held) = hold(container, queue).await;
    let mut there: Vec<String> = held.iter().map(what_it_is).collect();
    there.sort();
    if let Some(last) = held.last() {
        let all = BasicNackOptions {
            requeue: true,
            multiple: true,
        };
        last.nack(all).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    connection.close(200, "done").await.unwrap();
    there
}

/// Up to 4.2 a nack counts as a return.
fn returns_count(version: &str) -> bool {
    ["3.13", "4.0", "4.1", "4.2"].contains(&version)
}

async fn looks_leave_every_message(version: &str, limit: Option<i32>) {
    let broker = broker(version, limit).await;
    let adapter = adapter(&broker).await;
    let (queue, mut line) = dead_function_queue(&adapter).await;
    // More than a message survives, were each look to count.
    let looks = limit.map_or(25, |limit| 2 * limit + 4);
    let before = what_is_there(&broker, &dlq_of(&queue)).await;
    assert!(before[0].contains("x-death"), "{}", before[0]);

    let mut last = Vec::new();
    for n in 1..=looks {
        eprintln!("{version}, limit {limit:?}, look {n}");
        until_dead(&adapter, &queue, DEAD).await;
        let now = seen(&adapter, &queue).await;
        assert_eq!(ids(&now), expected_ids());
        // Every look that finds them returned (by the client above, or by the
        // look before) writes them again, in the order it found them. After
        // one that returns them the order is the broker's.
        if returns_count(version) && n % 2 == 0 {
            assert_eq!(now, last, "written again in another order");
        }
        last = now;
    }
    until_dead(&adapter, &queue, DEAD).await;
    for n in 1..=5 {
        eprintln!("{version}, limit {limit:?}, search {n}");
        assert!(
            !adapter
                .redrive_dlq_message(&queue, "nowhere")
                .await
                .unwrap()
        );
        until_dead(&adapter, &queue, DEAD).await;
        assert!(
            !adapter
                .discard_dlq_message(&queue, "nowhere")
                .await
                .unwrap()
        );
        until_dead(&adapter, &queue, DEAD).await;
    }
    // The last one is found behind all the others, which stay. The next search
    // begins at once, and finds what this one held.
    assert!(adapter.redrive_dlq_message(&queue, "m-49").await.unwrap());
    let stay = DEAD - 10;
    for n in (stay..DEAD - 1).rev() {
        let id = format!("m-{n}");
        let discarded = adapter.discard_dlq_message(&queue, &id).await.unwrap();
        assert!(discarded, "{version}, limit {limit:?}, {id}");
    }
    let again = tokio::time::timeout(Duration::from_secs(5), line.recv()).await;
    assert_eq!(again.unwrap().unwrap().data, json!({"n": 49}));
    until_dead(&adapter, &queue, stay).await;
    assert_eq!(look(&adapter, &queue).await, expected_ids()[..stay]);
    until_dead(&adapter, &queue, stay).await;

    // Last, as this client returns what it takes.
    let after = what_is_there(&broker, &dlq_of(&queue)).await;
    let stayed = |dead: &String| after.contains(dead);
    let before: Vec<String> = before.into_iter().filter(stayed).collect();
    assert_eq!(after, before, "{version}, limit {limit:?}");
    assert_eq!(after.len(), stay);
    adapter.shutdown().await;
}

#[tokio::test]
#[serial]
async fn looks_leave_every_message_by_default() {
    for version in versions() {
        looks_leave_every_message(&version, None).await;
    }
}

#[tokio::test]
#[serial]
async fn looks_leave_every_message_with_a_limit_by_policy() {
    for version in versions() {
        looks_leave_every_message(&version, Some(3)).await;
        looks_leave_every_message(&version, Some(1)).await;
    }
}

#[tokio::test]
#[serial]
async fn looks_leave_every_message_of_a_topic() {
    for version in versions() {
        let broker = broker(&version, Some(3)).await;
        let adapter = adapter(&broker).await;
        let topic = dead_topic(&adapter).await;
        let by_id = |mut seen: Vec<Value>| {
            seen.sort_by_key(|dead| dead["id"].to_string());
            seen
        };
        let first = by_id(seen(&adapter, &topic).await);
        assert_eq!(first.len(), 5);
        for n in 1..=10 {
            until_dead(&adapter, &topic, 5).await;
            let now = by_id(seen(&adapter, &topic).await);
            assert_eq!(now, first, "{version}, look {n}");
        }
        until_dead(&adapter, &topic, 5).await;
        adapter.shutdown().await;
    }
}

/// The worker dies in the middle of a look, or loses its connection: that
/// counts on every version, and the next look starts the count again.
#[tokio::test]
#[serial]
async fn looks_that_were_cut_do_not_add_up() {
    for version in versions() {
        let broker = broker(&version, Some(3)).await;
        let adapter = adapter(&broker).await;
        let (queue, _line) = dead_function_queue(&adapter).await;
        for n in 1..=6 {
            for _ in 0..2 {
                let (connection, _channel, held) = hold(&broker, &dlq_of(&queue)).await;
                assert_eq!(held.len(), DEAD, "{version}, before cut look {n}");
                connection.close(200, "cut").await.unwrap();
                drop(held);
                until_dead(&adapter, &queue, DEAD).await;
            }
            assert_eq!(
                look(&adapter, &queue).await,
                expected_ids(),
                "{version}, {n}"
            );
            until_dead(&adapter, &queue, DEAD).await;
        }
        adapter.shutdown().await;
    }
}

/// It fails, is put back and fails again, all in one second. Nothing tells the
/// two dead letters apart then, and it still runs each time it is put back.
#[tokio::test]
#[serial]
async fn a_message_that_fails_again_at_once_is_put_back_again() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let (queue, mut line) = dead_function_queue(&adapter).await;
        for n in 1..=8 {
            assert!(adapter.redrive_dlq_message(&queue, "m-07").await.unwrap());
            let again = tokio::time::timeout(Duration::from_secs(5), line.recv()).await;
            let again = again.unwrap_or_else(|_| panic!("{version}: time {n} did not run"));
            let failed = adapter.nack_function_queue(&queue, again.unwrap().delivery_id, 0, 0);
            failed.await.unwrap();
            until_dead(&adapter, &queue, DEAD).await;
        }

        let topic = dead_topic(&adapter).await;
        for _ in 0..8 {
            assert_eq!(adapter.redrive_dlq(&topic).await.unwrap(), 5);
            until_dead(&adapter, &topic, 5).await;
        }
        adapter.shutdown().await;
    }
}

/// Two subscribers of a topic that fail in the same millisecond leave two dead
/// letters that say the same: each is put back for its own subscriber.
#[tokio::test]
#[serial]
async fn a_redrive_runs_every_job_at_every_subscriber() {
    const JOBS: usize = 200;
    for version in versions() {
        let broker = broker(&version, None).await;
        let invoker = Arc::new(Recovering::default());
        let adapter = adapter_with(&broker, invoker.clone()).await;
        let topic = format!("look-{}", Uuid::new_v4());
        let subscribers = ["a", "b", "c", "d"];
        for name in subscribers {
            let config: SubscriberQueueConfig = serde_json::from_value(json!({})).unwrap();
            adapter
                .subscribe(&topic, name, Subscriber::new(name), Some(config))
                .await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        for n in 0..JOBS {
            adapter
                .enqueue(&topic, json!({ "n": n }), None, None)
                .await
                .unwrap();
        }
        let dead = JOBS * subscribers.len();
        until_dead(&adapter, &topic, dead).await;

        invoker.well.store(true, Ordering::SeqCst);
        assert_eq!(adapter.redrive_dlq(&topic).await.unwrap(), dead as u64);
        until_dead(&adapter, &topic, 0).await;
        let ran = || -> Vec<usize> {
            let ran = invoker.ran.lock().unwrap();
            ran.values().map(BTreeSet::len).collect()
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while ran().iter().sum::<usize>() < dead && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(ran(), [JOBS; 4], "{version}");
        adapter.shutdown().await;
    }
}

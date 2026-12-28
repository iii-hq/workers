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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::StreamExt;
use iii_queue::adapter::{
    FunctionQueueConfig, FunctionQueues, LOOK, QueueAdapter, QueueMessage, SwappableAdapter,
};
use iii_queue::adapters::rabbitmq::RabbitMQAdapter;
use iii_queue::overview::{OverviewInput, Recorder, overview};
use iii_queue::subscriber_config::SubscriberQueueConfig;
use iii_queue::subscribers::{Invoker, Subscriber};
use lapin::BasicProperties;
use lapin::message::Delivery;
use lapin::options::{
    BasicAckOptions, BasicCancelOptions, BasicConsumeOptions, BasicGetOptions, BasicNackOptions,
    BasicPublishOptions, BasicQosOptions, ConfirmSelectOptions, ExchangeDeleteOptions,
    QueueDeleteOptions,
};
use lapin::types::FieldTable;
use lapin::{Channel, Connection, ConnectionProperties};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::mpsc;
use tokio::time::Instant;
use uuid::Uuid;

use common::docker::{self, RabbitMqContainer};
use common::test_invoker::{TestInvoker, test_invoker};

const DEAD: usize = 50;

fn versions() -> Vec<String> {
    std::env::var("III_QUEUE_RABBITMQ_VERSIONS")
        .unwrap_or_else(|_| "4.2".into())
        .split(',')
        .map(|version| version.trim().to_string())
        .collect()
}

/// Whether a nack is a return there, so that a look writes what it took again.
fn writes_again(version: &str) -> bool {
    ["3.13", "4.0", "4.1", "4.2"].contains(&version)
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
impl TestInvoker for FailingInvoker {
    async fn call(&self, _subscriber: &str, _payload: Value) -> Result<Option<Value>, String> {
        Err("boom".to_string())
    }
}
test_invoker!(FailingInvoker);

/// Fails every job until it is `well`, and then counts what each one ran.
#[derive(Default)]
struct Recovering {
    well: AtomicBool,
    ran: Mutex<BTreeMap<String, BTreeSet<u64>>>,
}

#[async_trait]
impl TestInvoker for Recovering {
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
test_invoker!(Recovering);

async fn adapter(container: &RabbitMqContainer) -> RabbitMQAdapter {
    adapter_with(container, Arc::new(FailingInvoker)).await
}

async fn adapter_with(container: &RabbitMqContainer, invoker: Arc<dyn Invoker>) -> RabbitMQAdapter {
    adapter_at(&container.amqp_url(), invoker).await
}

async fn adapter_at(url: &str, invoker: Arc<dyn Invoker>) -> RabbitMQAdapter {
    let config = json!({"amqp_url": url, "max_attempts": 1});
    RabbitMQAdapter::from_config(Some(&config), invoker)
        .await
        .expect("rabbitmq adapter should connect")
}

async fn until_dead(adapter: &RabbitMQAdapter, topic: &str, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let now = adapter.dlq_count(topic).await;
        if now.as_ref().is_ok_and(|now| *now == count as u64) {
            return;
        }
        assert!(Instant::now() < deadline, "{now:?} dead, not {count}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn function_queue(adapter: &RabbitMQAdapter) -> String {
    let queue = format!("look-{}", Uuid::new_v4());
    let config = FunctionQueueConfig {
        max_retries: 0,
        ..FunctionQueueConfig::default()
    };
    adapter.setup_function_queue(&queue, &config).await.unwrap();
    queue
}

/// A function queue with `n` dead letters, written to its DLQ by a client of
/// the broker's own.
async fn many_dead(broker: &RabbitMqContainer, adapter: &RabbitMQAdapter, n: usize) -> String {
    many_dead_with(broker, adapter, n, BasicProperties::default()).await
}

async fn many_dead_with(
    broker: &RabbitMqContainer,
    adapter: &RabbitMQAdapter,
    n: usize,
    properties: BasicProperties,
) -> String {
    let queue = function_queue(adapter).await;
    let connection = Connection::connect(&broker.amqp_url(), ConnectionProperties::default())
        .await
        .unwrap();
    let channel = connection.create_channel().await.unwrap();
    let confirm = ConfirmSelectOptions::default();
    channel.confirm_select(confirm).await.unwrap();
    let dlq = dlq_of(&queue);
    let mut confirms = Vec::new();
    for id in many_ids(n) {
        let properties = properties
            .clone()
            .with_message_id(id.into())
            .with_delivery_mode(2);
        let options = BasicPublishOptions::default();
        let sent = channel.basic_publish("", &dlq, options, b"{}", properties);
        confirms.push(sent.await.unwrap());
    }
    for confirm in confirms {
        assert!(confirm.await.unwrap().is_ack());
    }
    until_dead(adapter, &queue, n).await;
    queue
}

fn many_ids(n: usize) -> Vec<String> {
    (0..n).map(|n| format!("m-{n:05}")).collect()
}

/// As [`ids`], in the order they come.
fn ids_in_order(seen: &[Value]) -> Vec<&str> {
    let ids = seen.iter().map(|dead| dead["id"].as_str().unwrap());
    ids.collect()
}

/// A function queue whose `DEAD` messages all gave up, and its consumer.
async fn dead_function_queue(adapter: &RabbitMQAdapter) -> (String, mpsc::Receiver<QueueMessage>) {
    let queue = function_queue(adapter).await;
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
    listen(adapter, &topic).await;
    for n in 0..5 {
        adapter
            .enqueue(&topic, json!({ "n": n }), None, None)
            .await
            .unwrap();
    }
    until_dead(adapter, &topic, 5).await;
    topic
}

async fn listen(adapter: &RabbitMQAdapter, topic: &str) {
    let config: SubscriberQueueConfig = serde_json::from_value(json!({})).unwrap();
    adapter
        .subscribe(topic, "sub", Subscriber::new("f"), Some(config))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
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
    // It would be sent again what is handed back, and return it once more.
    let tag = consumer.tag();
    let cancelled = channel.basic_cancel(tag.as_str(), BasicCancelOptions::default());
    cancelled.await.unwrap();
    (connection, channel, held)
}

/// Takes `n` messages of a queue away with a client of its own, a page at a
/// time, and gives their ids. A look at so many can take longer than it may.
async fn take_away(container: &RabbitMqContainer, queue: &str, n: usize) -> Vec<String> {
    const PAGE: usize = 1_000;
    let connection =
        Connection::connect(&container.amqp_url(), ConnectionProperties::default()).await;
    let connection = connection.unwrap();
    let channel = connection.create_channel().await.unwrap();
    let qos = BasicQosOptions::default();
    channel.basic_qos(PAGE as u16, qos).await.unwrap();
    let options = BasicConsumeOptions::default();
    let consumer = channel.basic_consume(queue, "", options, FieldTable::default());
    let mut consumer = consumer.await.unwrap();
    let mut ids = Vec::new();
    while ids.len() < n {
        let next = tokio::time::timeout(Duration::from_secs(30), consumer.next()).await;
        let next = next.unwrap_or_else(|_| panic!("only {} came", ids.len()));
        let delivery = next.unwrap().unwrap();
        ids.push(
            delivery
                .properties
                .message_id()
                .clone()
                .unwrap()
                .to_string(),
        );
        if ids.len() % PAGE == 0 || ids.len() == n {
            let all = BasicAckOptions { multiple: true };
            delivery.ack(all).await.unwrap();
        }
    }
    connection.close(0, "").await.unwrap();
    ids.sort();
    ids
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
        if n > 1 {
            assert_eq!(now, last, "in another order");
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

/// One message gives up at two subscribers: that is two dead letters, and what
/// is done to one of them leaves the other.
#[tokio::test]
#[serial]
async fn each_subscriber_of_a_topic_has_its_own_dead_letters() {
    for version in versions() {
        let broker = broker(&version, Some(3)).await;
        let invoker = Arc::new(Recovering::default());
        let adapter = Arc::new(adapter_with(&broker, invoker.clone()).await);
        let topic = format!("look-{}", Uuid::new_v4());
        for name in ["a", "b"] {
            let config: SubscriberQueueConfig = serde_json::from_value(json!({})).unwrap();
            let subscriber = Subscriber::new(name);
            adapter
                .subscribe(&topic, name, subscriber, Some(config))
                .await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        for n in 0..3 {
            adapter
                .enqueue(&topic, json!({ "n": n }), None, None)
                .await
                .unwrap();
        }
        until_dead(&adapter, &topic, 6).await;

        let dead = seen(&adapter, &topic).await;
        // Counted while the look still ends, or before it began: all are there.
        let stats = adapter.topic_stats(&topic).await.unwrap();
        assert_eq!(stats.known_dlq_depth(), Some(6), "{version}");
        let id_of = |n: u64, subscriber: &str| -> String {
            let its = |dead: &&Value| {
                let id = dead["id"].as_str().unwrap();
                dead["payload"]["n"] == n && id.ends_with(&format!("@{subscriber}"))
            };
            let of_it: Vec<_> = dead.iter().filter(its).collect();
            assert_eq!(of_it.len(), 1, "{version}: {n} at {subscriber} in {dead:?}");
            of_it[0]["id"].as_str().unwrap().to_string()
        };
        let (gone, back) = ([id_of(0, "a"), id_of(1, "b")], [id_of(2, "b")]);
        assert_eq!(
            id_of(0, "a").split('@').next(),
            id_of(0, "b").split('@').next()
        );

        // The overview has the topic's numbers.
        let swappable = SwappableAdapter::new(adapter.clone(), "rabbitmq");
        let (rules, own) = (BTreeMap::new(), HashSet::new());
        let recorder = Recorder::default();
        let asked = overview(
            Arc::new(swappable),
            &rules,
            &recorder,
            &own,
            OverviewInput::default(),
        );
        let answer = asked.await.unwrap();
        let [row] = answer.queues.as_slice() else {
            panic!("{:?}", answer.queues);
        };
        assert_eq!((row.depth, row.dlq_depth), (Some(0), Some(6)), "{version}");
        assert_eq!((row.delivered, row.failed), (None, None));

        // No time for either: it says how many there are at both.
        let nowhere = ["nowhere".to_string()];
        let found = adapter.dlq_find(&topic, &nowhere, Duration::ZERO).await;
        let short = found.unwrap().short.unwrap();
        assert_eq!((short.looked_at, short.of), (0, 6), "{version}");

        let done = adapter.discard_dlq_messages(&topic, &gone, LOOK).await;
        assert_eq!(done.unwrap().found, gone, "{version}");
        until_dead(&adapter, &topic, 4).await;
        invoker.well.store(true, Ordering::SeqCst);
        let done = adapter.redrive_dlq_messages(&topic, &back, LOOK).await;
        assert_eq!(done.unwrap().found, back, "{version}");
        until_dead(&adapter, &topic, 3).await;
        // By the message's id alone: the first subscriber that has it, and of
        // this one only the second does.
        let alone = id_of(0, "b").split('@').next().unwrap().to_string();
        assert!(adapter.redrive_dlq_message(&topic, &alone).await.unwrap());
        until_dead(&adapter, &topic, 2).await;
        let stay = [id_of(1, "a"), id_of(2, "a")];
        assert_eq!(
            look(&adapter, &topic).await,
            BTreeSet::from(stay).into_iter().collect::<Vec<_>>()
        );

        let deadline = Instant::now() + Duration::from_secs(10);
        let expected = BTreeMap::from([("b".to_string(), BTreeSet::from([0, 2]))]);
        while *invoker.ran.lock().unwrap() != expected && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(*invoker.ran.lock().unwrap(), expected, "{version}");
        adapter.shutdown().await;
    }
}

/// A limit of 0 deletes a message the first time it is returned, where a nack
/// counts: there none is.
#[tokio::test]
#[serial]
async fn looks_leave_every_message_with_a_limit_of_none() {
    for version in versions() {
        let broker = broker(&version, Some(0)).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 100).await;
        for n in 1..=4 {
            assert_eq!(seen(&adapter, &queue).await.len(), 100, "{version}, {n}");
            let nowhere = ["nowhere".to_string()];
            let found = adapter.dlq_find(&queue, &nowhere, LOOK).await.unwrap();
            assert_eq!((found.found, found.short), (Vec::new(), None));
        }
        assert!(
            adapter
                .discard_dlq_message(&queue, "m-00099")
                .await
                .unwrap()
        );
        assert_eq!(seen(&adapter, &queue).await.len(), 99, "{version}");
        adapter.shutdown().await;
    }
}

/// A channel sends a quorum queue 32 commands before it answers, and what
/// waits is lost when the channel closes.
#[tokio::test]
#[serial]
async fn hundreds_that_are_discarded_stay_away() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 600).await;
        let all = many_ids(600);

        // One, and one not, of the first three hundred: no two go in one ack.
        let (gone, stay): (Vec<_>, Vec<_>) = (0..300).partition(|n| n % 2 == 0);
        let gone: Vec<String> = gone.into_iter().map(|n: usize| all[n].clone()).collect();
        let done = adapter.discard_dlq_messages(&queue, &gone, LOOK);
        assert_eq!(done.await.unwrap().found, gone, "{version}");
        let mut expected: Vec<&str> = stay.into_iter().map(|n| all[n].as_str()).collect();
        expected.extend(all[300..].iter().map(String::as_str));
        tokio::time::sleep(Duration::from_secs(2)).await;
        until_dead(&adapter, &queue, 450).await;
        let there = adapter.dlq_peek(&queue, 0, 600).await.unwrap();
        assert_eq!(ids_in_order(&there), expected, "{version}");

        // And three hundred neighbours.
        let done = adapter.discard_dlq_messages(&queue, &all[300..], LOOK);
        assert_eq!(done.await.unwrap().found, all[300..], "{version}");
        tokio::time::sleep(Duration::from_secs(2)).await;
        until_dead(&adapter, &queue, 150).await;
        adapter.shutdown().await;
    }
}

/// What was looked at doesn't go behind the others, however short the look.
#[tokio::test]
#[serial]
async fn the_first_ones_stay_the_first() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 1_000).await;
        let all = many_ids(1_000);
        for n in 1..=3 {
            for (offset, limit) in [(0, 300), (300, 20)] {
                let page = adapter.dlq_peek(&queue, offset, limit).await.unwrap();
                let (from, to) = (offset as usize, (offset + limit) as usize);
                assert_eq!(ids_in_order(&page), all[from..to], "{version}, {n}");
            }
            let two = [all[900].clone(), all[500].clone()];
            let found = adapter.dlq_find(&queue, &two, LOOK).await.unwrap();
            assert_eq!(ids_in_order(&found.found), [&all[500], &all[900]]);
        }
        let whole = adapter.dlq_peek(&queue, 0, 1_000).await.unwrap();
        assert_eq!(ids_in_order(&whole), all, "{version}");
        adapter.shutdown().await;
    }
}

/// Some were returned before and some were not: the ones that are written again
/// don't take the others with them.
#[tokio::test]
#[serial]
async fn a_look_at_some_that_were_returned_leaves_them_all() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 300).await;
        for n in 1..=5 {
            let url = broker.amqp_url();
            let connection = Connection::connect(&url, ConnectionProperties::default());
            let connection = connection.await.unwrap();
            let channel = connection.create_channel().await.unwrap();
            for place in 0..100 {
                let options = BasicGetOptions { no_ack: false };
                let got = channel.basic_get(&dlq_of(&queue), options).await.unwrap();
                // One of two goes back at once, and is the next to come.
                if place % 2 == 0 {
                    let back = BasicNackOptions {
                        requeue: true,
                        multiple: false,
                    };
                    got.unwrap().delivery.nack(back).await.unwrap();
                }
            }
            connection.close(200, "cut").await.unwrap();
            until_dead(&adapter, &queue, 300).await;

            let there = ids(&adapter.dlq_peek(&queue, 0, 300).await.unwrap());
            assert_eq!(there, many_ids(300), "{version}, {n}");
            until_dead(&adapter, &queue, 300).await;
            let some = [many_ids(300)[150].clone(), many_ids(300)[299].clone()];
            let found = adapter.dlq_find(&queue, &some, LOOK).await.unwrap();
            assert_eq!(ids(&found.found), some, "{version}, {n}");
            until_dead(&adapter, &queue, 300).await;
        }
        adapter.shutdown().await;
    }
}

/// Low on memory or disk the broker reads nothing more from a connection that
/// publishes, and a look may have to. It says so in time, holds nothing back
/// meanwhile, and nobody else waits for it.
#[tokio::test]
#[serial]
async fn a_look_during_an_alarm_says_so_in_time() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, DEAD).await;
        let other = many_dead(&broker, &adapter, 3).await;
        assert_eq!(look(&adapter, &queue).await, many_ids(DEAD), "{version}");
        // From 4.3 on only what a cut look returned is written again.
        let (connection, _channel, held) = hold(&broker, &dlq_of(&queue)).await;
        connection.close(200, "cut").await.unwrap();
        drop(held);
        until_dead(&adapter, &queue, DEAD).await;

        broker.alarm(true);
        let nowhere = ["nowhere".to_string()];
        let looks = async {
            let in_time = Duration::from_secs(15);
            let page = tokio::time::timeout(in_time, adapter.dlq_peek(&queue, 0, 300)).await;
            let page = page.expect("a page: no answer").map(|page| page.len());
            let found = adapter.dlq_find(&queue, &nowhere, LOOK);
            let found = tokio::time::timeout(in_time, found).await;
            (
                page,
                found.expect("a search: no answer").map(|found| found.short),
            )
        };
        let counts = async {
            for _ in 0..40 {
                for (queue, count) in [(&queue, DEAD), (&other, 3)] {
                    let stats = adapter.topic_stats(queue);
                    let stats = tokio::time::timeout(Duration::from_secs(2), stats).await;
                    let stats = stats.expect("a count waits for the look").unwrap();
                    assert_eq!(stats.known_dlq_depth(), Some(count as u64), "{version}");
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let ((page, found), ()) = tokio::join!(looks, counts);
        if writes_again(&version) {
            for error in [page.unwrap_err(), found.unwrap_err()] {
                assert!(
                    error.to_string().contains("takes no messages now"),
                    "{error:#}"
                );
            }
        } else {
            assert_eq!((page.unwrap(), found.unwrap()), (DEAD, None));
        }

        broker.alarm(false);
        let since = Instant::now();
        while adapter.dlq_peek(&queue, 0, 300).await.is_err() {
            assert!(
                since.elapsed() < Duration::from_secs(20),
                "{version}: it stays blocked"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(look(&adapter, &queue).await, many_ids(DEAD), "{version}");
        adapter.shutdown().await;
    }
}

/// The alarm comes while looks are under way: each answers in time, and once it
/// is over nothing is missing. Of what was just being written again the old one
/// can be there too.
#[tokio::test]
#[serial]
async fn an_alarm_in_the_middle_of_a_look_loses_nothing() {
    const MANY: usize = 5_000;
    for version in versions() {
        let broker = Arc::new(broker(&version, None).await);
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, MANY).await;
        for round in 1..=3 {
            let of_broker = broker.clone();
            let mut alarm = tokio::task::spawn_blocking(move || of_broker.alarm(true));
            let mut looks = 0;
            loop {
                let since = Instant::now();
                let look = adapter.dlq_peek(&queue, 0, 300).await;
                assert!(since.elapsed() < Duration::from_secs(29), "{version}");
                looks += 1;
                let on = tokio::time::timeout(Duration::ZERO, &mut alarm).await;
                if let Ok(on) = on {
                    on.unwrap();
                    let error = look.err().map(|error| error.to_string());
                    println!("{version}, {round}: {looks} looks, then {error:?}");
                    assert!(error.is_none_or(|e| e.contains("takes no messages now")));
                    break;
                }
            }
            // The ones of the last look may be on their way back into their
            // order, and that has no end now: nobody waits for it to hear why.
            let since = Instant::now();
            let next = adapter.dlq_peek(&queue, 0, 300).await;
            if writes_again(&version) {
                let error = next.unwrap_err();
                let waited = since.elapsed();
                assert!(
                    error.to_string().contains("takes no messages now"),
                    "{version}, {round}: {error:#}, after {waited:?}"
                );
                assert!(waited < Duration::from_secs(10), "{version}: {waited:?}");
            }
            broker.alarm(false);
            let since = Instant::now();
            while adapter.dlq_peek(&queue, 0, 300).await.is_err() {
                let waited = since.elapsed();
                assert!(waited < Duration::from_secs(90), "{version}: still blocked");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            let all = adapter.dlq_peek(&queue, 0, 2 * MANY as u64).await.unwrap();
            let mut there = ids(&all);
            let copies = there.len();
            there.dedup();
            assert_eq!(there, many_ids(MANY), "{version}, {round}");
            assert!(copies <= MANY + 100 * round, "{version}, {round}: {copies}");
        }
        adapter.shutdown().await;
    }
}

/// Looks at a classic DLQ write nothing: an alarm that the ones at a quorum
/// DLQ wait for the end of is not theirs.
#[tokio::test]
#[serial]
async fn a_look_at_a_classic_queue_waits_for_no_alarm() {
    const MANY: usize = 5_000;
    const LONG: usize = 12_000;
    for version in versions() {
        let broker = docker::start_rabbitmq_version(&version).await.unwrap();
        let adapter = adapter(&broker).await;
        let classic = many_dead(&broker, &adapter, LONG).await;
        broker.quorum_by_default();
        let broker = Arc::new(broker);
        let queue = many_dead(&broker, &adapter, MANY).await;
        let of_broker = broker.clone();
        let alarm = tokio::task::spawn_blocking(move || of_broker.alarm(true));
        while !alarm.is_finished() {
            let _ = adapter.dlq_peek(&queue, 0, 300).await;
        }
        let next = adapter.dlq_peek(&queue, 0, 300).await;
        assert_eq!(next.is_err(), writes_again(&version), "{version}");

        // The second waits for the first.
        let nowhere = ["nowhere".to_string()];
        let (one, other) = tokio::join!(
            adapter.dlq_find(&classic, &nowhere, LOOK),
            adapter.dlq_find(&classic, &nowhere, LOOK),
        );
        for found in [one, other] {
            let found = found.unwrap_or_else(|e| panic!("{version}: {e:#}"));
            assert_eq!((found.found, found.short), (Vec::new(), None));
        }
        broker.alarm(false);
        adapter.shutdown().await;
    }
}

/// Some DLQs refuse what a look writes to them again. Then what it took is
/// returned, which counts: whoever looks is told, and nobody looks again for a
/// while.
#[tokio::test]
#[serial]
async fn a_queue_that_takes_none_back_is_not_looked_at_again_and_again() {
    for version in versions() {
        let broker = broker(&version, None).await;
        // The policy of the second round would refuse what fills the first.
        for full in [false, true] {
            let adapter = adapter(&broker).await;
            let queue = many_dead(&broker, &adapter, DEAD).await;
            let dlq = dlq_of(&queue);
            let connection =
                Connection::connect(&broker.amqp_url(), ConnectionProperties::default())
                    .await
                    .unwrap();
            if full {
                broker.fill_dead_letters(5, 3);
            } else {
                broker.fill_dead_letters(1_000, 3);
                let channel = connection.create_channel().await.unwrap();
                let exchange = format!("iii.__fn_queue::{queue}::dlq");
                let unbound = channel.queue_unbind(&dlq, &exchange, &queue, FieldTable::default());
                unbound.await.unwrap();
            }
            // `rabbitmqctl` doesn't wait until the queue has its policy.
            tokio::time::sleep(Duration::from_secs(2)).await;
            let why = format!("{version}, full: {full}");
            let last = many_ids(DEAD)[DEAD - 1].clone();
            for _ in 0..5 {
                let page = adapter.dlq_peek(&queue, 0, 300).await;
                let found = adapter
                    .dlq_find(&queue, std::slice::from_ref(&last), LOOK)
                    .await;
                if !writes_again(&version) {
                    assert_eq!(ids(&page.unwrap()), many_ids(DEAD), "{why}");
                    assert_eq!(found.unwrap().found.len(), 1, "{why}");
                    continue;
                }
                let gone = adapter.discard_dlq_message(&queue, &last).await;
                for error in [page.unwrap_err(), found.unwrap_err(), gone.unwrap_err()] {
                    let error = error.to_string();
                    assert!(error.contains("takes no messages back into"), "{error}");
                    assert!(error.contains("nobody looks for 30 min"), "{error}");
                }
            }
            assert_eq!(adapter.dlq_count(&queue).await.unwrap(), DEAD as u64);
            if writes_again(&version) {
                // One look at the first of them, and no other.
                let (holder, _channel, held) = hold(&broker, &dlq).await;
                assert_eq!(held.len(), DEAD, "{why}");
                let counted = |of: &&Delivery| {
                    let headers = of.properties.headers().as_ref();
                    headers.is_some_and(|all| all.inner().contains_key("x-delivery-count"))
                };
                assert_eq!(held.iter().filter(counted).count(), 1, "{why}");
                holder.close(200, "seen").await.unwrap();
                until_dead(&adapter, &queue, DEAD).await;
            }
            // The way out: nothing has to stay there. Then it is looked at again.
            assert_eq!(
                adapter.redrive_dlq(&queue).await.unwrap(),
                DEAD as u64,
                "{why}"
            );
            assert_eq!(look(&adapter, &queue).await, many_ids(0), "{why}");
            connection.close(200, "done").await.unwrap();
            adapter.shutdown().await;
        }
    }
}

/// Nobody has to be allowed more than the queue worker's own names for a look
/// at a named queue, or more than that of its named queues, and who sent a
/// message doesn't matter: the broker takes none with another user's name on
/// it.
#[tokio::test]
#[serial]
async fn a_user_of_our_names_only_can_look() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let of_named = "^iii\\.__fn_queue::";
        let url = broker.user_url("named", of_named, of_named);
        let named = adapter_at(&url, Arc::new(FailingInvoker)).await;
        let ours = "^iii\\.";
        let url = broker.user_url("ours", ours, ours);
        let adapter = adapter_at(&url, Arc::new(FailingInvoker)).await;
        for adapter in [&named, &adapter] {
            let sent_by = BasicProperties::default().with_user_id("guest".into());
            let queue = many_dead_with(&broker, adapter, DEAD, sent_by).await;
            for n in 1..=25 {
                let there = look(adapter, &queue).await;
                assert_eq!(there, many_ids(DEAD), "{version}, look {n}");
            }
            let [last, before] = [DEAD - 1, DEAD - 2].map(|n| many_ids(DEAD)[n].clone());
            assert!(adapter.discard_dlq_message(&queue, &last).await.unwrap());
            assert!(adapter.redrive_dlq_message(&queue, &before).await.unwrap());
            until_dead(adapter, &queue, DEAD - 2).await;
        }

        // A topic's have only the broker's default exchange. From 4.3 on a
        // look doesn't need it, and before it is refused, with nothing lost.
        let whole = adapter_at(&broker.amqp_url(), Arc::new(FailingInvoker)).await;
        let topic = dead_topic(&whole).await;
        listen(&adapter, &topic).await;
        let there = look(&whole, &topic).await;
        for _ in 0..25 {
            let seen = adapter.dlq_peek(&topic, 0, 300).await;
            if writes_again(&version) {
                let error = seen.unwrap_err().to_string();
                assert!(error.contains("exchange 'amq.default'"), "{error}");
            } else {
                assert_eq!(ids(&seen.unwrap()), there, "{version}");
            }
        }
        assert_eq!(look(&whole, &topic).await, there, "{version}");

        // Who may write nowhere is told where they would have to.
        let queue = many_dead(&broker, &whole, 3).await;
        let url = broker.user_url("reads", ".*", "^$");
        let reads = adapter_at(&url, Arc::new(FailingInvoker)).await;
        let name = format!("__fn_queue::{queue}");
        let error = reads.dlq_peek(&name, 0, 300).await.unwrap_err();
        let exchange = format!("exchange 'iii.{name}::dlq'");
        assert!(error.to_string().contains(&exchange), "{error}");
        assert_eq!(look(&whole, &queue).await, many_ids(3), "{version}");
        for adapter in [named, adapter, whole, reads] {
            adapter.shutdown().await;
        }
    }
}

/// Whoever looks at the same time sees each message one time.
#[tokio::test]
#[serial]
async fn looks_at_the_same_time_take_turns() {
    for version in versions() {
        let broker = broker(&version, Some(3)).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 300).await;
        let mut expected = many_ids(300);
        for n in 1..=6 {
            let last = expected.last().unwrap().clone();
            let (one, other, third, gone) = tokio::join!(
                adapter.dlq_peek(&queue, 0, 300),
                adapter.dlq_peek(&queue, 0, 300),
                adapter.dlq_peek(&queue, 0, 300),
                adapter.discard_dlq_message(&queue, &last),
            );
            assert!(gone.unwrap(), "{version}, {n}");
            for seen in [one, other, third] {
                let mut seen = ids(&seen.unwrap());
                seen.retain(|id| *id != last);
                expected.retain(|id| *id != last);
                assert_eq!(seen, expected, "{version}, {n}");
            }
        }
        adapter.shutdown().await;
    }
}

/// The line is gone: nothing takes the message, so it stays a dead letter.
#[tokio::test]
#[serial]
async fn what_has_no_line_to_go_back_to_stays() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, DEAD).await;
        let topic = dead_topic(&adapter).await;
        let connection =
            Connection::connect(&broker.amqp_url(), ConnectionProperties::default()).await;
        let connection = connection.unwrap();
        let channel = connection.create_channel().await.unwrap();
        for line in [
            format!("iii.__fn_queue::{queue}.queue"),
            format!("iii.{topic}.sub.queue"),
        ] {
            let options = QueueDeleteOptions::default();
            channel.queue_delete(&line, options).await.unwrap();
        }
        for (name, count) in [(&queue, DEAD), (&topic, 5)] {
            let all = adapter.redrive_dlq(name).await;
            assert!(all.is_err(), "{version}: {all:?} went nowhere");
            until_dead(&adapter, name, count).await;
            let first = look(&adapter, name).await.remove(0);
            let one = adapter.redrive_dlq_message(name, &first).await;
            assert!(one.is_err(), "{version}: {one:?}");
            until_dead(&adapter, name, count).await;
        }
        adapter.shutdown().await;
    }
}

/// The line is gone, and the same worker sends a lot to others meanwhile: no
/// message is said to be back that isn't, and none of the others is told that
/// theirs went nowhere, which would hold a failed job for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[serial]
async fn what_has_no_line_is_not_taken_for_what_others_send() {
    const JOBS: usize = 300;
    const BACK: usize = 200;
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = Arc::new(adapter(&broker).await);
        let queue = many_dead(&broker, &adapter, BACK).await;
        let connection =
            Connection::connect(&broker.amqp_url(), ConnectionProperties::default()).await;
        let connection = connection.unwrap();
        let channel = connection.create_channel().await.unwrap();
        let line = format!("iii.__fn_queue::{queue}.queue");
        let options = QueueDeleteOptions::default();
        channel.queue_delete(&line, options).await.unwrap();

        let busy = function_queue(&adapter).await;
        let topic = format!("look-{}", Uuid::new_v4());
        listen(&adapter, &topic).await;
        let over = Arc::new(AtomicBool::new(false));
        let mut writers = tokio::task::JoinSet::new();
        for writer in 0..16 {
            let (adapter, busy, over) = (adapter.clone(), busy.clone(), over.clone());
            writers.spawn(async move {
                let (mut n, mut refused) = (0, 0);
                while !over.load(Ordering::SeqCst) {
                    n += 1;
                    let (id, data) = (format!("{writer}-{n}"), json!({ "n": n }));
                    let sent = adapter.publish_to_function_queue(
                        &busy, "f", data, &id, 0, 10, None, None, None, None,
                    );
                    refused += usize::from(sent.await.is_err());
                }
                refused
            });
        }
        let jobs = async {
            for n in 0..JOBS {
                adapter
                    .enqueue(&topic, json!({ "n": n }), None, None)
                    .await
                    .unwrap();
            }
        };
        let put_back = async {
            let mut said_back = 0;
            for id in many_ids(BACK) {
                let said = adapter.redrive_dlq_message(&queue, &id).await;
                said_back += usize::from(said.is_ok());
            }
            said_back
        };
        let ((), said_back) = tokio::join!(jobs, put_back);
        over.store(true, Ordering::SeqCst);
        let refused: usize = writers.join_all().await.into_iter().sum();
        let left = adapter.dlq_count(&queue).await.unwrap();
        println!("{version}: {said_back} said to be back, {left} left, {refused} others refused");
        assert_eq!((said_back, refused), (0, 0), "{version}");
        until_dead(&adapter, &queue, BACK).await;
        until_dead(&adapter, &topic, JOBS).await;
        adapter.shutdown().await;
    }
}

/// The way to the line is gone too, which closes the channel that asks for it.
/// The jobs that run have another connection, and go on.
#[tokio::test]
#[serial]
async fn what_has_no_way_to_its_line_disturbs_no_job() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, 3).await;
        let connection =
            Connection::connect(&broker.amqp_url(), ConnectionProperties::default()).await;
        let connection = connection.unwrap();
        let channel = connection.create_channel().await.unwrap();
        let exchange = format!("iii.__fn_queue::{queue}");
        let options = ExchangeDeleteOptions::default();
        channel.exchange_delete(&exchange, options).await.unwrap();
        for _ in 0..3 {
            assert!(adapter.redrive_dlq(&queue).await.is_err(), "{version}");
            until_dead(&adapter, &queue, 3).await;
        }
        // It would answer that the connection is down.
        assert_eq!(look(&adapter, &queue).await, many_ids(3), "{version}");
        dead_topic(&adapter).await;
        adapter.shutdown().await;
    }
}

/// Put back in line, an urgent message is still urgent.
#[tokio::test]
#[serial]
async fn a_message_goes_back_with_its_priority() {
    for version in versions() {
        let broker = broker(&version, None).await;
        let adapter = adapter(&broker).await;
        let urgent = BasicProperties::default().with_priority(7);
        let queue = many_dead_with(&broker, &adapter, 3, urgent).await;
        assert_eq!(adapter.redrive_dlq(&queue).await.unwrap(), 3);
        let line = format!("iii.__fn_queue::{queue}.queue");
        let (_connection, _channel, held) = hold(&broker, &line).await;
        let priorities: Vec<_> = held.iter().map(|one| *one.properties.priority()).collect();
        assert_eq!(priorities, [Some(7); 3], "{version}");
        adapter.shutdown().await;
    }
}

/// Too many to turn round after each look: another look shows others, and all
/// stay.
#[tokio::test]
#[serial]
async fn a_look_at_more_than_are_turned_round_leaves_them_all() {
    const MANY: usize = 12_000;
    for version in versions() {
        let broker = broker(&version, Some(3)).await;
        let adapter = adapter(&broker).await;
        let queue = many_dead(&broker, &adapter, MANY).await;
        for _ in 1..=8 {
            assert_eq!(seen(&adapter, &queue).await.len(), 300);
        }
        // One of them is not there, so it goes through all.
        let last = format!("m-{:05}", MANY - 1);
        let wanted = [last.clone(), "nobody".to_string()];
        let while_busy = Duration::from_secs(60);
        let found = adapter.dlq_find(&queue, &wanted, while_busy).await.unwrap();
        assert_eq!(ids_in_order(&found.found), [last]);
        assert!(found.short.is_none(), "{version}: it went through all");
        until_dead(&adapter, &queue, MANY).await;
        let there = take_away(&broker, &dlq_of(&queue), MANY).await;
        assert!(there == many_ids(MANY), "{version}: each is there once");
        adapter.shutdown().await;
    }
}

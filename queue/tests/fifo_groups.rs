//! Grouped FIFO function queues (`type: fifo` with `message_group_field`):
//! one message per group in flight, groups independent of each other.
//!
//! The builtin cases run everywhere. The RabbitMQ cases need Docker and skip
//! without it. None of them needs an engine: the runtime calls jobs through a
//! test invoker.

mod common;

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iii_queue::adapter::{FunctionQueueConfig, QueueAdapter, SwappableAdapter};
use iii_queue::adapters::builtin::BuiltinAdapter;
use iii_queue::config::QueueConfig;
use iii_queue::runtime::{EnqueueInput, FunctionQueueRuntime};
use iii_queue::store::InMemoryStore;
use iii_queue::subscribers::Invoker;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{Mutex, watch};
use tokio::time::Instant;

const QUEUE: &str = "dialer";
const FUNCTION: &str = "dialer::call";

/// Records when each job starts and ends. A job whose payload has
/// `"hold": true` stays in flight until [`Calls::release`].
struct Calls {
    log: Mutex<Vec<String>>,
    released: watch::Sender<bool>,
}

impl Calls {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            log: Mutex::new(Vec::new()),
            released: watch::channel(false).0,
        })
    }

    fn release(&self) {
        self.released.send_replace(true);
    }

    async fn log(&self) -> Vec<String> {
        self.log.lock().await.clone()
    }

    async fn wait_for(&self, entry: &str, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.log.lock().await.iter().any(|e| e == entry) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }
}

#[async_trait]
impl Invoker for Calls {
    async fn call(&self, _function_id: &str, payload: Value) -> Result<Option<Value>, String> {
        let id = payload["id"].as_str().unwrap_or_default().to_string();
        self.log.lock().await.push(format!("start {id}"));
        if payload["hold"] == json!(true) {
            let mut released = self.released.subscribe();
            let _ = released.wait_for(|released| *released).await;
        } else {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.log.lock().await.push(format!("end {id}"));
        Ok(Some(json!({ "ok": true })))
    }
}

fn fifo_config(concurrency: u32) -> FunctionQueueConfig {
    FunctionQueueConfig {
        r#type: "fifo".to_string(),
        message_group_field: Some("segment".to_string()),
        concurrency,
        max_retries: 0,
        backoff_ms: 50,
        ..FunctionQueueConfig::default()
    }
}

async fn runtime(
    adapter: Arc<dyn QueueAdapter>,
    name: &str,
    calls: Arc<Calls>,
) -> FunctionQueueRuntime {
    let mut config = QueueConfig::default();
    config
        .queue_configs
        .insert(QUEUE.to_string(), fifo_config(2));
    // Never connects: start() and enqueue() do not use the engine.
    let iii = Arc::new(register_worker("ws://127.0.0.1:9", InitOptions::default()));
    let runtime = FunctionQueueRuntime::new(
        iii,
        Arc::new(SwappableAdapter::new(adapter, name)),
        calls,
        iii_queue::configuration::new_cell(config),
        Arc::new(tokio::sync::RwLock::new(())),
    );
    runtime.start().await.expect("runtime should start");
    runtime
}

async fn enqueue(runtime: &FunctionQueueRuntime, id: &str, hold: bool) {
    let segment = &id[..1];
    let input: EnqueueInput = serde_json::from_value(json!({
        "queue": QUEUE,
        "function_id": FUNCTION,
        "data": { "id": id, "segment": segment, "hold": hold },
        "messageReceiptId": id,
    }))
    .expect("valid enqueue input");
    runtime
        .enqueue(input)
        .await
        .expect("enqueue should succeed");
}

/// Segment A's first call is still in flight and A has more calls waiting
/// than the queue's concurrency. Segment B must still get its call.
async fn a_busy_segment_does_not_hold_up_another(adapter: Arc<dyn QueueAdapter>, name: &str) {
    let calls = Calls::new();
    let runtime = runtime(adapter, name, calls.clone()).await;

    enqueue(&runtime, "A1", true).await;
    assert!(calls.wait_for("start A1", Duration::from_secs(5)).await);
    for id in ["A2", "A3", "A4"] {
        enqueue(&runtime, id, false).await;
    }
    enqueue(&runtime, "B1", false).await;

    let b_ran = calls.wait_for("end B1", Duration::from_secs(5)).await;
    let log_while_a_busy = calls.log().await;
    calls.release();
    assert!(calls.wait_for("end A4", Duration::from_secs(10)).await);
    let log = calls.log().await;
    runtime.shutdown().await;

    assert!(
        b_ran,
        "segment B waited behind segment A's backlog: {log_while_a_busy:?}"
    );
    let a_order: Vec<_> = log.iter().filter(|e| e.starts_with("start A")).collect();
    assert_eq!(a_order, ["start A1", "start A2", "start A3", "start A4"]);
}

#[tokio::test]
async fn builtin_a_busy_segment_does_not_hold_up_another() {
    let adapter = Arc::new(BuiltinAdapter::new(
        Arc::new(InMemoryStore::new()),
        Calls::new(),
    ));
    a_busy_segment_does_not_hold_up_another(adapter, "builtin").await;
}

#[cfg(feature = "rabbitmq")]
mod rabbitmq {
    use super::*;
    use common::docker;
    use iii_queue::adapters::rabbitmq::RabbitMQAdapter;
    use serial_test::serial;

    async fn adapter(amqp_url: &str) -> Arc<dyn QueueAdapter> {
        Arc::new(
            RabbitMQAdapter::from_config(Some(&json!({ "amqp_url": amqp_url })), Calls::new())
                .await
                .expect("rabbitmq adapter should connect"),
        )
    }

    #[tokio::test]
    #[serial]
    #[ignore = "known gap MOT-6249: RabbitMQ cannot skip a busy group's messages"]
    async fn rabbitmq_a_busy_segment_does_not_hold_up_another() {
        let Some(broker) = docker::start_rabbitmq().await else {
            return;
        };
        a_busy_segment_does_not_hold_up_another(adapter(&broker.amqp_url()).await, "rabbitmq")
            .await;
    }

    /// Two queue workers consume one queue. A segment's second call must not
    /// start while its first is still in flight in the other worker.
    #[tokio::test]
    #[serial]
    #[ignore = "known gap MOT-6249: two queue workers split a group"]
    async fn rabbitmq_two_workers_keep_one_call_in_flight_per_segment() {
        let Some(broker) = docker::start_rabbitmq().await else {
            return;
        };
        let calls = Calls::new();
        let first = runtime(adapter(&broker.amqp_url()).await, "rabbitmq", calls.clone()).await;
        let second = runtime(adapter(&broker.amqp_url()).await, "rabbitmq", calls.clone()).await;

        enqueue(&first, "A1", true).await;
        assert!(calls.wait_for("start A1", Duration::from_secs(5)).await);
        enqueue(&first, "A2", false).await;

        let overlapped = calls.wait_for("start A2", Duration::from_secs(3)).await;
        let log_while_a1_runs = calls.log().await;
        calls.release();
        assert!(calls.wait_for("end A2", Duration::from_secs(10)).await);
        first.shutdown().await;
        second.shutdown().await;

        assert!(
            !overlapped,
            "A2 started while A1 was still in flight: {log_while_a1_runs:?}"
        );
    }
}

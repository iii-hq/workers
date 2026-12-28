mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use iii_queue::adapter::{QueueAdapter, SwappableAdapter};
use iii_queue::adapters::redis::RedisAdapter;
use iii_queue::functions;
use iii_queue::subscribers::Subscriber;
use iii_sdk::RegisterFunction;
use iii_sdk::errors::Error;
use serde_json::{Value, json};
use serial_test::serial;
use tokio::time::Instant;
use uuid::Uuid;

use common::docker;
use common::engine;
use common::invoker::FunctionInvoker;
use common::test_invoker::{TestInvoker, test_invoker};

async fn wait_for_fires(fires: &AtomicUsize, expected: usize) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if fires.load(Ordering::SeqCst) >= expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        fires.load(Ordering::SeqCst) >= expected,
        "expected at least {expected} fires"
    );
}

/// Records `(subscriber, payload)` per delivery: the `deliver` of a test
/// invoker calls [`TestInvoker::call`] with the subscriber id.
#[derive(Default)]
struct RecordingInvoker {
    fires: AtomicUsize,
    deliveries: tokio::sync::Mutex<Vec<(String, Value)>>,
}

#[async_trait]
impl TestInvoker for RecordingInvoker {
    async fn call(&self, subscriber: &str, payload: Value) -> Result<Option<Value>, String> {
        self.deliveries
            .lock()
            .await
            .push((subscriber.to_string(), payload));
        self.fires.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}
test_invoker!(RecordingInvoker);

/// Boots a `RedisAdapter` directly against a live engine connection and a
/// docker-backed Redis, bypassing `boot::start`/`QueueConfig` — the redis
/// adapter isn't wired into the config factory yet (a later task), so this
/// exercises the adapter the way that factory will: `from_config` + a
/// direct `subscribe`/`enqueue` against the trait, with each delivery
/// calling the subscribed function directly ([`FunctionInvoker`]) rather
/// than through `queue::on-message`.
#[tokio::test]
#[serial]
async fn publish_delivers_unwrapped_payload_to_subscriber_connect_or_skip() {
    let Some(container) = docker::start_redis() else {
        return; // skip: docker not reachable
    };
    let Some(iii) = engine::connect_fresh().await else {
        return; // skip: engine not reachable
    };

    let invoker = Arc::new(FunctionInvoker::new(iii.clone()));
    let adapter =
        RedisAdapter::from_config(Some(&json!({"redis_url": container.redis_url()})), invoker)
            .await
            .expect("redis adapter should connect");

    let fires = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(tokio::sync::Mutex::new(Vec::<Value>::new()));
    let function_id = format!("queue.e2e.redis.{}", Uuid::new_v4());
    {
        let fires = fires.clone();
        let seen = seen.clone();
        iii.register_function(
            function_id.as_str(),
            RegisterFunction::new_async(move |payload: Value| {
                let fires = fires.clone();
                let seen = seen.clone();
                async move {
                    fires.fetch_add(1, Ordering::SeqCst);
                    seen.lock().await.push(payload);
                    Ok::<Value, Error>(json!({"ok": true}))
                }
            }),
        );
    }

    let topic = format!("e2e-redis-{}", Uuid::new_v4());
    adapter
        .subscribe(&topic, "sub-1", Subscriber::new(&function_id), None)
        .await;
    // Give the subscription task a beat to actually SUBSCRIBE on the Redis
    // connection before the first publish — pub/sub has no buffering for a
    // not-yet-subscribed consumer.
    tokio::time::sleep(Duration::from_millis(300)).await;

    adapter
        .enqueue(&topic, json!({"hello": "world"}), None, None)
        .await
        .unwrap();
    wait_for_fires(&fires, 1).await;

    let seen = seen.lock().await;
    // Parity with the builtin (and the pubsub worker's own e2e test): the
    // SDK stamps cross-worker invocation payloads with caller metadata
    // (e.g. `_caller_worker_id`), so assert the published field is present
    // rather than exact-equal on the whole object. The key assertion is
    // that this is the RAW data, not the `__trace` envelope
    // (`{"__trace": ..., "data": ...}`) — no `__trace`/`data` keys leak
    // through.
    assert_eq!(seen[0].get("hello"), Some(&json!("world")));
    assert!(seen[0].get("__trace").is_none());
    assert!(seen[0].get("data").is_none());
    drop(seen);

    adapter.unsubscribe(&topic, "sub-1", Duration::ZERO).await;
    adapter.shutdown().await;
    iii.shutdown_async().await;
}

#[tokio::test]
#[serial]
async fn each_subscription_receives_one_copy_connect_or_skip() {
    let Some(container) = docker::start_redis() else {
        return; // skip: docker not reachable
    };

    let invoker = Arc::new(RecordingInvoker::default());
    let adapter = RedisAdapter::from_config(
        Some(&json!({"redis_url": container.redis_url()})),
        invoker.clone(),
    )
    .await
    .expect("redis adapter should connect");
    let topic = format!("e2e-redis-fanout-{}", Uuid::new_v4());

    adapter
        .subscribe(&topic, "sub-a", Subscriber::new("subscriber-a"), None)
        .await;
    adapter
        .subscribe(&topic, "sub-b", Subscriber::new("subscriber-b"), None)
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    adapter
        .enqueue(&topic, json!({"event": 1}), None, None)
        .await
        .unwrap();

    wait_for_fires(&invoker.fires, 2).await;

    let deliveries = invoker.deliveries.lock().await;
    assert_eq!(
        deliveries.len(),
        2,
        "exactly one delivery per subscription — a duplicate subscription would add more"
    );
    assert!(
        deliveries
            .iter()
            .all(|(_, payload)| payload == &json!({"event": 1}))
    );
    for subscriber in ["subscriber-a", "subscriber-b"] {
        assert!(
            deliveries.iter().any(|(id, _)| id == subscriber),
            "{subscriber} receives its copy"
        );
    }
    drop(deliveries);

    adapter.shutdown().await;
}

/// The redis adapter is pub/sub only: every DLQ-family method must fail
/// with the exact engine error string, never silently succeed.
#[tokio::test]
#[serial]
async fn dlq_operations_return_not_supported_connect_or_skip() {
    let Some(container) = docker::start_redis() else {
        return; // skip: docker not reachable
    };
    let Some(iii) = engine::connect_fresh().await else {
        return; // skip: engine not reachable
    };

    let invoker = Arc::new(FunctionInvoker::new(iii.clone()));
    let adapter =
        RedisAdapter::from_config(Some(&json!({"redis_url": container.redis_url()})), invoker)
            .await
            .expect("redis adapter should connect");

    // Redis has no function queues.
    assert!(
        Arc::new(
            RedisAdapter::from_config(
                Some(&json!({"redis_url": container.redis_url()})),
                Arc::new(FunctionInvoker::new(iii.clone()))
            )
            .await
            .expect("redis adapter should connect")
        )
        .function_queues()
        .is_none()
    );

    const NOT_SUPPORTED: &str = "RedisAdapter does not support DLQ operations (pub/sub only)";

    let topic = format!("e2e-redis-dlq-{}", Uuid::new_v4());

    let err = adapter.redrive_dlq(&topic).await.unwrap_err();
    assert_eq!(err.to_string(), NOT_SUPPORTED);

    let err = adapter
        .redrive_dlq_message(&topic, "some-id")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), NOT_SUPPORTED);

    let err = adapter
        .discard_dlq_message(&topic, "some-id")
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), NOT_SUPPORTED);

    let err = adapter.dlq_count(&topic).await.unwrap_err();
    assert_eq!(err.to_string(), NOT_SUPPORTED);

    adapter.shutdown().await;
    iii.shutdown_async().await;
}

/// The same for many dead letters: an error for the first one that is asked
/// for. There are none to find.
#[tokio::test]
#[serial]
async fn many_dead_letters_are_not_supported_connect_or_skip() {
    let Some(container) = docker::start_redis() else {
        return; // skip: docker not reachable
    };
    const NOT_SUPPORTED: &str = "RedisAdapter does not support DLQ operations (pub/sub only)";
    const LOOK: Duration = Duration::from_secs(5);
    let adapter = RedisAdapter::from_config(
        Some(&json!({"redis_url": container.redis_url()})),
        Arc::new(RecordingInvoker::default()),
    )
    .await
    .expect("redis adapter should connect");
    let adapter: Arc<dyn QueueAdapter> = Arc::new(adapter);
    let of_the_worker = Arc::new(SwappableAdapter::new(adapter.clone(), "redis"));

    for asked in [vec![], vec!["a"], vec!["a", "a"]] {
        let ids: Vec<String> = asked.iter().map(|id| id.to_string()).collect();
        for many in [
            adapter.redrive_dlq_messages("t", &ids, LOOK).await,
            adapter.discard_dlq_messages("t", &ids, LOOK).await,
        ] {
            assert_eq!(many.unwrap_err().to_string(), NOT_SUPPORTED);
        }
        let found = adapter.dlq_find("t", &ids, LOOK).await.unwrap();
        assert_eq!(found, Vec::new().into());

        // What a caller of the functions gets.
        let input = || serde_json::from_value(json!({ "queue": "t", "message_ids": ids })).unwrap();
        let back = functions::redrive_messages(of_the_worker.clone(), input()).await;
        let away = functions::discard_messages(of_the_worker.clone(), input()).await;
        let find = serde_json::from_value(json!({ "topic": "t", "message_ids": ids })).unwrap();
        let found = functions::find(of_the_worker.clone(), find).await;
        let (refused, found_none) = match ids.is_empty() {
            true => {
                let none_asked = "handler error: message_ids takes 1 to 300 ids";
                (none_asked, Err(none_asked.to_string()))
            }
            false => (
                "handler error: RedisAdapter does not support DLQ operations (pub/sub only)",
                Ok(json!({ "messages": [], "gone": ["a"] })),
            ),
        };
        assert_eq!(back.unwrap_err().to_string(), refused);
        assert_eq!(away.unwrap_err().to_string(), refused);
        let found = found.map(|found| serde_json::to_value(found).unwrap());
        assert_eq!(found.map_err(|error| error.to_string()), found_none);
    }
    adapter.shutdown().await;
}

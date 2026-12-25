mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use iii_queue::adapter::QueueAdapter;
use iii_queue::adapter::SwappableAdapter;
use iii_queue::adapters::builtin::BuiltinAdapter;
use iii_queue::config::{AdapterEntry, QueueConfig};
use iii_queue::functions::{
    DLQ_MESSAGES_FN_ID, ENQUEUE_FUNCTION_FN_ID, LIST_TOPICS_FN_ID, PUBLISH_FN_ID, REDRIVE_FN_ID,
};
use iii_queue::on_message::ON_MESSAGE_FN;
use iii_queue::store::FileStore;
use iii_queue::subscribers::Subscriber;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallAction, CallRequest, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    WorkerIdentityMode, register_worker,
};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::Notify;
use tokio::time::Instant;
use uuid::Uuid;

use common::engine;
use common::test_invoker::{TestInvoker, test_invoker};

fn temp_store_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("queue_e2e_{}", Uuid::new_v4()))
}

fn file_config(dir: &std::path::Path) -> QueueConfig {
    QueueConfig {
        adapter: Some(AdapterEntry {
            name: "builtin".to_string(),
            config: Some(json!({
                "store_method": "file_based",
                "file_path": dir.to_string_lossy(),
                "save_interval_ms": 5
            })),
        }),
        ..QueueConfig::default()
    }
}

fn register_counting_function(
    iii: &Arc<IIIClient>,
    function_id: &str,
    fires: Arc<AtomicUsize>,
    fail: Arc<AtomicBool>,
) {
    iii.register_function(
        function_id,
        RegisterFunction::new_async(move |_payload: Value| {
            let fires = fires.clone();
            let fail = fail.clone();
            async move {
                fires.fetch_add(1, Ordering::SeqCst);
                if fail.load(Ordering::SeqCst) {
                    Err(Error::Handler("e2e forced failure".to_string()))
                } else {
                    Ok::<Value, Error>(json!({"ok": true}))
                }
            }
        }),
    );
}

/// Subscribe `function_id` to `queue`: observe `queue::on-message` with the
/// topic as args.
fn observe_queue(iii: &Arc<IIIClient>, function_id: &str, queue: &str) -> ObserverHandle {
    iii.observe(
        Source::function(ON_MESSAGE_FN).args(json!({
            "topic": queue,
            "max_retries": 1,
            "backoff_ms": 5
        })),
        function_id,
    )
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    })
    .await
    .expect("call should succeed")
}

async fn call_in_namespace(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    namespace: &str,
) -> Value {
    iii.call(
        CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(5_000),
        }
        .namespace(namespace),
    )
    .await
    .expect("namespaced call should succeed")
}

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

async fn wait_for_function(iii: &IIIClient, function_id: &str, namespace: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let found = iii
            .call(CallRequest {
                function_id: "engine::functions::info".to_string(),
                payload: json!({
                    "function_id": function_id,
                    "namespace": namespace,
                }),
                action: None,
                timeout_ms: Some(800),
            })
            .await;
        if found.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("function '{function_id}' was not registered");
}

async fn wait_for_subscription(adapter: &SwappableAdapter, queue: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if adapter
            .list_topics()
            .await
            .is_ok_and(|topics| topics.iter().any(|topic| topic.name == queue))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("queue '{queue}' was not subscribed");
}

async fn wait_for_dlq(iii: &IIIClient, queue: &str, namespace: &str) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        let value = call_in_namespace(
            iii,
            DLQ_MESSAGES_FN_ID,
            json!({
                "queue": queue,
                "limit": 50
            }),
            namespace,
        )
        .await;
        let messages = serde_json::from_value::<Vec<Value>>(value).unwrap_or_default();
        if !messages.is_empty() {
            return messages;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("message did not reach DLQ");
}

async fn wait_for_adapter_dlq(adapter: &SwappableAdapter, queue: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if adapter.dlq_count(queue).await.unwrap_or(0) > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("message did not reach adapter DLQ");
}

#[tokio::test]
#[serial]
async fn delivery_dlq_and_redrive_connect_or_skip() {
    let suffix = Uuid::new_v4();
    let namespace = format!("queue-e2e-{suffix}");
    let Some(iii) = engine::connect_fresh_with_options(InitOptions {
        metadata: Some(WorkerMetadata {
            name: format!("queue-e2e-{suffix}"),
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace.clone()),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    })
    .await
    else {
        return;
    };

    let dir = temp_store_dir();
    let boot = iii_queue::boot::start(iii.clone(), file_config(&dir))
        .await
        .expect("queue worker should boot");
    wait_for_function(&iii, ON_MESSAGE_FN, &namespace).await;

    let fires = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let function_id = format!("queue.e2e.{}", Uuid::new_v4());
    // Unique queue name: a fixed name races against durable queues and
    // consumers left over from earlier local runs.
    let queue_name = format!("e2e-demo-{}", Uuid::new_v4());
    register_counting_function(&iii, &function_id, fires.clone(), fail.clone());
    wait_for_function(&iii, &function_id, &namespace).await;
    call(&iii, &function_id, json!({"probe": true})).await;
    wait_for_fires(&fires, 1).await;
    fires.store(0, Ordering::SeqCst);
    let observer = observe_queue(&iii, &function_id, &queue_name);
    tokio::time::timeout(Duration::from_secs(5), observer.ready())
        .await
        .expect("observer ready in time")
        .expect("observer active");
    wait_for_subscription(&boot.adapter, &queue_name).await;
    // The engine observes `queue::on-message` in every namespace the queue
    // worker runs in (its telemetry topics), so the worker has subscribers of
    // other topics; this topic has one, this observer.
    let registrations = boot.subscribers.registrations().await;
    let on_queue: Vec<_> = registrations
        .iter()
        .filter(|registration| registration.spec.queue == queue_name)
        .collect();
    assert_eq!(on_queue.len(), 1);
    assert_eq!(on_queue[0].id, observer.id());

    call(
        &iii,
        PUBLISH_FN_ID,
        json!({"queue": queue_name, "data": {"hello": "world"}}),
    )
    .await;
    wait_for_fires(&fires, 1).await;

    fail.store(true, Ordering::SeqCst);
    call(
        &iii,
        PUBLISH_FN_ID,
        json!({"queue": queue_name, "data": {"should": "dlq"}}),
    )
    .await;
    wait_for_adapter_dlq(&boot.adapter, &queue_name).await;
    let messages = wait_for_dlq(&iii, &queue_name, &namespace).await;
    assert_eq!(messages.len(), 1);

    fail.store(false, Ordering::SeqCst);
    call(&iii, REDRIVE_FN_ID, json!({"queue": queue_name})).await;
    wait_for_fires(&fires, 3).await;

    observer.dispose().await.expect("dispose");
    boot.shutdown().await;
    iii.shutdown_async().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
#[serial]
async fn provider_functions_and_enqueue_use_the_worker_namespace() {
    let suffix = Uuid::new_v4();
    let namespace = format!("queue-e2e-{suffix}");
    let Some(iii) = engine::connect_fresh_with_options(InitOptions {
        metadata: Some(WorkerMetadata {
            name: format!("queue-e2e-{suffix}"),
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace.clone()),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    })
    .await
    else {
        return;
    };

    let queue_name = format!("function-queue-{suffix}");
    let mut config = QueueConfig::packaged_default();
    config
        .queue_configs
        .insert(queue_name.clone(), Default::default());
    let boot = iii_queue::boot::start(iii.clone(), config)
        .await
        .expect("queue worker should boot in its configured namespace");

    wait_for_function(&iii, LIST_TOPICS_FN_ID, &namespace).await;
    let topics = call_in_namespace(&iii, LIST_TOPICS_FN_ID, json!({}), &namespace).await;
    assert!(
        topics
            .as_array()
            .is_some_and(|topics| topics.iter().any(|topic| topic["name"] == queue_name))
    );

    wait_for_function(&iii, ENQUEUE_FUNCTION_FN_ID, &namespace).await;
    let fires = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let function_id = format!("queue::e2e::{}", suffix.simple());
    register_counting_function(&iii, &function_id, fires.clone(), fail);
    wait_for_function(&iii, &function_id, &namespace).await;

    let receipt = iii
        .call(
            CallRequest {
                function_id,
                payload: json!({"from": "enqueue-action"}),
                action: Some(CallAction::Enqueue {
                    queue: queue_name.clone(),
                }),
                timeout_ms: Some(5_000),
            }
            .namespace(&namespace),
        )
        .await
        .expect("namespaced enqueue action should use the queue provider");
    assert!(receipt["messageReceiptId"].is_string());
    wait_for_fires(&fires, 1).await;

    boot.shutdown().await;
    iii.shutdown_async().await;
}

/// Who may publish or change a dead letter names no function to run, and a
/// step of `fp::pipe` can't use this worker's own names, whatever fp knows.
#[tokio::test]
#[serial]
async fn a_named_queue_runs_only_the_calls_sent_to_it_connect_or_skip() {
    let suffix = Uuid::new_v4();
    let namespace = format!("queue-e2e-{suffix}");
    let options = |name: &str| InitOptions {
        metadata: Some(WorkerMetadata {
            name: name.to_string(),
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace.clone()),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    };
    let name = format!("queue-e2e-{suffix}");
    let Some(iii) = engine::connect_fresh_with_options(options(&name)).await else {
        return;
    };
    let queue = format!("jobs-{suffix}");
    let later = format!("later-{suffix}");
    let dir = temp_store_dir();
    let mut config = file_config(&dir);
    config
        .queue_configs
        .insert(queue.clone(), Default::default());
    let boot = iii_queue::boot::start(iii.clone(), config)
        .await
        .expect("queue worker should boot");

    let fires = Arc::new(AtomicUsize::new(0));
    let target = format!("queue::e2e::{}", suffix.simple());
    register_counting_function(&iii, &target, fires.clone(), Arc::default());
    wait_for_function(&iii, &target, &namespace).await;
    wait_for_function(&iii, "queue::waiting", &namespace).await;
    let outside = engine::connect_fresh_with_options(options("outside"))
        .await
        .expect("a second connection");
    let steps = engine::connect_fresh_with_options(options("fp"))
        .await
        .expect("a third connection");
    let ask = |iii: &Arc<IIIClient>, function_id: &str, payload: Value| {
        let (iii, function_id) = (iii.clone(), function_id.to_string());
        async move {
            let answer = iii.call(CallRequest {
                function_id,
                payload,
                action: None,
                timeout_ms: Some(5_000),
            });
            answer.await.map_err(|error| error.to_string())
        }
    };
    let forged = json!({
        "function_id": target, "data": {}, "message_id": "m1", "max_retries": 1, "backoff_ms": 1,
    });

    for id in [PUBLISH_FN_ID, "queue::publish"] {
        for data in [&forged, &json!({"to": "x"})] {
            let refused = ask(&outside, id, json!({"topic": queue, "data": data})).await;
            assert!(refused.unwrap_err().contains("not a topic"), "{id}");
        }
    }
    // Before it is a queue it is a topic, that nobody listens to.
    ask(
        &outside,
        PUBLISH_FN_ID,
        json!({"topic": later, "data": forged}),
    )
    .await
    .unwrap();
    let queues = boot.adapter.current().await.function_queues().unwrap();
    queues
        .setup_function_queue(&later, &Default::default())
        .await
        .unwrap();
    let mut receiver = queues.consume_function_queue(&later, 1).await.unwrap();
    wait_for_adapter_dlq(&boot.adapter, &later).await;
    assert!(receiver.try_recv().is_err());

    // Called fp, then something else: it still has what runs the steps. The
    // same names from `outside`, which has not, do what they say.
    register_counting_function(&steps, "fp::batch", Arc::default(), Arc::default());
    wait_for_function(&steps, "fp::batch", &namespace).await;
    let own = [
        ("queue::publish", json!({"topic": "t", "data": {}})),
        ("queue::waiting", json!({"queue": queue})),
        ("queue::redrive", json!({"queue": queue})),
        (
            "queue::redrive-message",
            json!({"queue": queue, "message_id": "m"}),
        ),
        (
            "queue::redrive-messages",
            json!({"queue": queue, "message_ids": ["m"]}),
        ),
        ("queue::discard", json!({"queue": queue, "message_id": "m"})),
        (
            "queue::discard-messages",
            json!({"queue": queue, "message_ids": ["m"]}),
        ),
        (
            "queue::replace",
            json!({"queue": queue, "message_id": "m", "changes": [{"path": [], "value": 1}]}),
        ),
    ];
    for name in ["fp", "helper", "outside-2"] {
        let renamed = json!({"name": name, "namespace": namespace});
        ask(&steps, "engine::workers::register", renamed)
            .await
            .unwrap();
        for (id, payload) in &own {
            let refused = ask(&steps, id, payload.clone()).await.unwrap_err();
            assert!(refused.contains("not supported as a step"), "{refused}");
        }
    }
    for (id, payload) in own {
        assert_eq!(ask(&outside, id, payload).await.err(), None, "{id}");
    }

    // What is sent to it runs, and nothing else did.
    assert_eq!(fires.load(Ordering::SeqCst), 0);
    let sent = json!({
        "queue": queue, "function_id": target, "data": {}, "messageReceiptId": "r1",
        "namespace": namespace,
    });
    call_in_namespace(&iii, ENQUEUE_FUNCTION_FN_ID, sent, &namespace).await;
    wait_for_fires(&fires, 1).await;

    steps.shutdown_async().await;
    outside.shutdown_async().await;
    boot.shutdown().await;
    iii.shutdown_async().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// The first call of whoever has just connected is answered. A step's is not,
/// whenever its connection comes or goes. Many of each, as what the engine knows
/// of a connection changes from one moment to the next.
#[tokio::test]
#[serial]
async fn who_calls_is_told_from_the_first_call_to_the_last_connect_or_skip() {
    let suffix = Uuid::new_v4();
    let namespace = format!("queue-e2e-{suffix}");
    let options = |name: String, namespace: String| InitOptions {
        metadata: Some(WorkerMetadata {
            name,
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    };
    let own = options(format!("queue-e2e-{suffix}"), namespace.clone());
    let Some(iii) = engine::connect_fresh_with_options(own).await else {
        return;
    };
    let url = engine::ws_url().expect("an engine that answers has a url");
    let dir = temp_store_dir();
    let boot = iii_queue::boot::start(iii.clone(), file_config(&dir))
        .await
        .expect("queue worker should boot");
    wait_for_function(&iii, "queue::publish", &namespace).await;
    let publish = |topic: &str| {
        CallRequest::new("queue::publish", json!({"topic": topic, "data": {}}))
            .namespace(namespace.as_str())
            .timeout(Duration::from_secs(5))
    };
    let (people, steps) = (format!("people-{suffix}"), format!("steps-{suffix}"));

    let mut calls = tokio::task::JoinSet::new();
    for n in 0..60 {
        let phone = register_worker(&url, options(format!("phone-{n}"), namespace.clone()));
        let request = publish(&people);
        calls.spawn(async move {
            let answer = phone.call(request).await.map_err(|error| error.to_string());
            phone.shutdown_async().await;
            answer.err()
        });
    }
    while let Some(refused) = calls.join_next().await {
        assert_eq!(refused.unwrap(), None);
    }
    for n in 0..60 {
        let own = options(format!("helper-{n}"), format!("{namespace}-{n}"));
        let step = Arc::new(register_worker(&url, own));
        register_counting_function(&step, "fp::batch", Arc::default(), Arc::default());
        let (request, last) = (publish(&steps), publish(&steps).action(CallAction::Void));
        calls.spawn(async move {
            let answer = step.call(request).await.map_err(|error| error.to_string());
            for _ in 0..3 {
                let _ = step.call(last.clone()).await;
            }
            step.shutdown_async().await;
            answer.err()
        });
    }
    while let Some(refused) = calls.join_next().await {
        let refused = refused.unwrap().expect("a step is not answered");
        assert!(refused.contains("not supported as a step"), "{refused}");
    }
    let frame = |function_id: &str, namespace: &str, data: Value| {
        json!({
            "type": "invokefunction", "invocation_id": Uuid::new_v4(), "namespace": namespace,
            "function_id": function_id, "data": data,
        })
    };
    let sent = |topic: &str| {
        let message = json!({"topic": topic, "data": {}});
        frame("queue::publish", &namespace, message)
    };
    // Without a process, as a page says it.
    let named = |name: String, namespace: &str| {
        let who = json!({"name": name, "namespace": namespace, "runtime": "browser"});
        frame("engine::workers::register", "default", who)
    };
    // Sends the frames, and gives what `awaited` is answered.
    let connect = |frames: Vec<Value>, awaited: Option<Value>| {
        let url = url.clone();
        async move {
            let (mut socket, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
            for frame in frames {
                socket.send(frame.to_string().into()).await.unwrap();
            }
            while let Some(id) = &awaited {
                let said = socket.next().await.expect("an answer").unwrap();
                let said: Value = serde_json::from_slice(&said.into_data()).unwrap_or_default();
                if said["invocation_id"] == *id {
                    return said.get("error").map(|error| error.to_string());
                }
            }
            socket
                .close(None)
                .await
                .err()
                .map(|error| error.to_string())
        }
    };
    // A page that calls as it opens, before it says its name.
    for n in 0..20 {
        let call = sent(&people);
        let id = call["invocation_id"].clone();
        let frames = vec![call, named(format!("page-{n}"), &namespace)];
        calls.spawn(connect(frames, Some(id)));
    }
    while let Some(refused) = calls.join_next().await {
        assert_eq!(refused.unwrap(), None);
    }
    // Back, with the calls that waited, and gone again: before it says its name,
    // or once a step gave it one.
    for n in 0..60 {
        let mut frames = vec![json!({"type": "registerfunction", "id": "fp::batch"})];
        frames.extend((0..3).map(|_| sent(&steps)));
        let name = (n % 2 == 0).then(|| named(format!("gone-{n}"), &format!("gone-{n}")));
        let id = name.as_ref().map(|name| name["invocation_id"].clone());
        frames.extend(name);
        calls.spawn(connect(frames, id));
    }
    while let Some(failed) = calls.join_next().await {
        assert_eq!(failed.unwrap(), None);
    }
    // As long as it takes to give up on a caller that is gone.
    tokio::time::sleep(Duration::from_secs(1)).await;
    for (topic, depth) in [(&people, 80), (&steps, 0)] {
        assert_eq!(boot.adapter.topic_stats(topic).await.unwrap().depth, depth);
    }

    boot.shutdown().await;
    iii.shutdown_async().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// A function-queue delivery whose target is not registered yet is held —
/// without spending retry budget — and released by the engine's registry
/// change events (`engine::on-workers-changed` / `engine::on-functions-changed`,
/// observed by `boot::start`), not by re-checking on a timer. The target's
/// worker connects only after the enqueue.
#[tokio::test]
#[serial]
async fn held_delivery_runs_once_its_target_worker_registers() {
    // A private namespace keeps this worker's provider functions from
    // colliding with any queue worker already attached to the engine.
    let suffix = Uuid::new_v4();
    let namespace = format!("queue-e2e-held-{suffix}");
    let worker_options = |role: &str| InitOptions {
        metadata: Some(WorkerMetadata {
            name: format!("queue-e2e-held-{role}-{suffix}"),
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace.clone()),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    };
    let Some(iii) = engine::connect_fresh_with_options(worker_options("queue")).await else {
        return;
    };
    let dir = temp_store_dir();
    let queue_name = format!("e2e-held-{suffix}");
    let mut config = file_config(&dir);
    config
        .queue_configs
        .insert(queue_name.clone(), Default::default());
    let boot = iii_queue::boot::start(iii.clone(), config)
        .await
        .expect("queue worker should boot");
    wait_for_function(&iii, ENQUEUE_FUNCTION_FN_ID, &namespace).await;

    let function_id = format!("queue::e2e::held::{}", suffix.simple());
    call_in_namespace(
        &iii,
        ENQUEUE_FUNCTION_FN_ID,
        json!({
            "queue": queue_name,
            "function_id": function_id,
            "data": {"held": true},
            "messageReceiptId": format!("receipt-{suffix}"),
            "namespace": namespace,
        }),
        &namespace,
    )
    .await;
    // Let the consumer find the target missing and park on the change feed.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let held_since = Instant::now();

    // The target's worker registers its function before announcing itself,
    // so the engine's worker announcement already sees it.
    let target = Arc::new(iii_sdk::register_worker(
        &engine::ws_url().expect("this test has an engine"),
        worker_options("target"),
    ));
    let fires = Arc::new(AtomicUsize::new(0));
    register_counting_function(
        &target,
        &function_id,
        fires.clone(),
        Arc::new(AtomicBool::new(false)),
    );

    let deadline = Instant::now() + Duration::from_secs(10);
    while fires.load(Ordering::SeqCst) == 0 {
        assert!(
            Instant::now() < deadline,
            "the held delivery was never released after its target registered"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    eprintln!(
        "held delivery released {:?} after the target worker started connecting",
        held_since.elapsed()
    );
    assert_eq!(fires.load(Ordering::SeqCst), 1, "held, not retried");

    target.shutdown_async().await;
    boot.shutdown().await;
    iii.shutdown_async().await;
    let _ = std::fs::remove_dir_all(dir);
}

struct RestartInvoker {
    started: Notify,
    resume: AtomicBool,
    fires: AtomicUsize,
}

#[async_trait]
impl TestInvoker for RestartInvoker {
    async fn call(&self, _function_id: &str, _payload: Value) -> Result<Option<Value>, String> {
        if self.resume.load(Ordering::SeqCst) {
            self.fires.fetch_add(1, Ordering::SeqCst);
            return Ok(None);
        }
        self.started.notify_one();
        std::future::pending().await
    }
}
test_invoker!(RestartInvoker);

#[tokio::test]
#[serial]
async fn file_based_pending_message_survives_subscriber_restart() {
    let dir = temp_store_dir();
    let queue_name = format!("e2e-restart-{}", Uuid::new_v4());
    let function_id = format!("queue.restart.{queue_name}");
    let subscription_id = "observer:stable-subscriber";
    let invoker = Arc::new(RestartInvoker {
        started: Notify::new(),
        resume: AtomicBool::new(false),
        fires: AtomicUsize::new(0),
    });

    let store = Arc::new(FileStore::open_dir(&dir, 5).await.unwrap());
    let adapter = BuiltinAdapter::new(store, invoker.clone());
    adapter
        .subscribe(
            &queue_name,
            subscription_id,
            Subscriber::new(&function_id),
            None,
        )
        .await;
    adapter
        .enqueue(&queue_name, json!({"survives": true}), None, None)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), invoker.started.notified())
        .await
        .expect("subscriber should start the blocked delivery");
    adapter.shutdown().await;
    drop(adapter);

    invoker.resume.store(true, Ordering::SeqCst);
    let store = Arc::new(FileStore::open_dir(&dir, 5).await.unwrap());
    let adapter = BuiltinAdapter::new(store, invoker.clone());
    adapter
        .subscribe(
            &queue_name,
            subscription_id,
            Subscriber::new(&function_id),
            None,
        )
        .await;
    wait_for_fires(&invoker.fires, 1).await;

    adapter.shutdown().await;
    let _ = std::fs::remove_dir_all(dir);
}

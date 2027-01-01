//! A message keeps the stamp of the conversation that queued it, and the call
//! it becomes has it, on every adapter.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use iii_helpers::observability::get_baggage_entry;
use iii_queue::adapter::{FunctionQueueConfig, QueueAdapter, SwappableAdapter};
use iii_queue::adapters::builtin::BuiltinAdapter;
use iii_queue::adapters::redis::RedisAdapter;
use iii_queue::config::{AdapterEntry, QueueConfig};
use iii_queue::functions::{self, ENQUEUE_FUNCTION_FN_ID, PUBLISH_FN_ID, Scope};
use iii_queue::on_message::ON_MESSAGE_FN;
use iii_queue::runtime::FunctionQueueRuntime;
use iii_queue::stamp::Stamp;
use iii_queue::store::FileStore;
use iii_queue::subscribers::{Invoker, Subscriber};
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, InvocationCtx, ObserverOptions, RegisterFunction, Source,
    WorkerIdentityMode,
};
use serde_json::{Value, json};
use serial_test::serial;
use tokio::sync::RwLock;
use tracing_subscriber::prelude::*;
use uuid::Uuid;

use common::docker;
use common::engine;

/// One call of a function, or one delivery to a topic's subscriber.
#[derive(Debug, Clone, PartialEq)]
struct Called {
    who: String,
    data: Value,
    metadata: Option<Value>,
    /// The conversation in the baggage.
    session: Option<String>,
    /// Another entry of the baggage.
    shop: Option<String>,
}

/// The functions behind the queue. They fail while `refuse`.
#[derive(Default)]
struct Functions {
    calls: Mutex<Vec<Called>>,
    refuse: AtomicBool,
}

impl Functions {
    fn answer(&self, called: Called) -> Result<Option<Value>, String> {
        self.calls.lock().unwrap().push(called);
        match self.refuse.load(Ordering::SeqCst) {
            true => Err("not now".to_string()),
            false => Ok(None),
        }
    }

    /// The first `count` calls, once they were made.
    async fn calls(&self, count: usize) -> Vec<Called> {
        for _ in 0..1_000 {
            if self.calls.lock().unwrap().len() >= count {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let calls = self.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), count, "{calls:?}");
        calls
    }
}

#[async_trait]
impl Invoker for Functions {
    async fn call(&self, subscriber: &str, data: Value) -> Result<Option<Value>, String> {
        self.answer(Called {
            who: subscriber.to_string(),
            data,
            metadata: None,
            session: get_baggage_entry("iii.session.id"),
            shop: get_baggage_entry("shop"),
        })
    }

    async fn call_with_timeout(
        &self,
        function_id: &str,
        data: Value,
        _timeout_ms: u64,
        _namespace: &str,
        stamp: Option<&Stamp>,
    ) -> Result<Option<Value>, String> {
        self.answer(Called {
            who: function_id.to_string(),
            data,
            metadata: stamp.map(Stamp::metadata),
            session: get_baggage_entry("iii.session.id"),
            shop: get_baggage_entry("shop"),
        })
    }
}

/// The queue `later` and what is published to topics, over one adapter.
struct Queue {
    adapter: Arc<SwappableAdapter>,
    runtime: FunctionQueueRuntime,
    functions: Arc<Functions>,
}

/// As in the worker.
fn spans_carry_the_baggage() {
    let _ = tracing_subscriber::registry()
        .with(iii_queue::observability::otel_layer())
        .try_init();
}

fn later() -> FunctionQueueConfig {
    FunctionQueueConfig {
        max_retries: 1,
        backoff_ms: 5,
        ..FunctionQueueConfig::default()
    }
}

impl Queue {
    async fn over(adapter: Arc<dyn QueueAdapter>, functions: Arc<Functions>, name: &str) -> Self {
        spans_carry_the_baggage();
        let mut config = QueueConfig::default();
        if name == "builtin" || name == "rabbitmq" {
            config.queue_configs.insert("later".to_string(), later());
        }
        let adapter = Arc::new(SwappableAdapter::new(adapter, name));
        let runtime = FunctionQueueRuntime::new(
            Arc::new(IIIClient::new("ws://127.0.0.1:9")),
            adapter.clone(),
            functions.clone(),
            Arc::new(RwLock::new(Arc::new(config))),
            Arc::new(RwLock::new(())),
        );
        runtime.start().await.unwrap();
        Self {
            adapter,
            runtime,
            functions,
        }
    }

    async fn on_disk(dir: &Path, functions: &Arc<Functions>) -> Self {
        let store = Arc::new(FileStore::open(dir, 5).await.unwrap());
        let adapter = Arc::new(BuiltinAdapter::new(store, functions.clone()));
        Self::over(adapter, functions.clone(), "builtin").await
    }

    async fn stop(self) {
        self.runtime.shutdown().await;
        self.adapter.shutdown().await;
    }

    /// `engine::queue::enqueue` as `who` calls it, with more fields in the
    /// request.
    async fn enqueue(&self, who: Option<InvocationCtx>, data: Value, more: Value) {
        let mut request = json!({
            "queue": "later",
            "function_id": "shop::pay",
            "messageReceiptId": Uuid::new_v4().to_string(),
            "data": data,
        });
        let more = more.as_object().unwrap().clone();
        request.as_object_mut().unwrap().extend(more);
        let input = serde_json::from_value(request).unwrap();
        iii_sdk::scope(who, self.runtime.enqueue(input))
            .await
            .unwrap();
    }

    /// Both ways to publish.
    async fn publish(&self, who: Option<InvocationCtx>, data: Value) {
        let input = || serde_json::from_value(json!({"topic": "orders", "data": data})).unwrap();
        let older = functions::publish(self.adapter.clone(), input());
        iii_sdk::scope(who.clone(), older).await.unwrap();
        let newer = self.runtime.publish(input());
        iii_sdk::scope(who, newer).await.unwrap();
    }

    /// The one message that gave up in `queue`.
    async fn dead(&self, queue: &str) -> Value {
        for _ in 0..1_000 {
            let mut dead = self.adapter.dlq_peek(queue, 0, 9).await.unwrap();
            if dead.len() == 1 {
                return dead.remove(0);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("nothing gave up in {queue}");
    }

    async fn replace(&self, who: Option<InvocationCtx>, id: &str, data: Value) {
        let input = json!({
            "queue": "later",
            "message_id": id,
            "changes": [{"path": [], "value": data}],
        });
        let input = serde_json::from_value(input).unwrap();
        let replace = functions::replace(self.adapter.clone(), Some(&LATER), input);
        assert!(iii_sdk::scope(who, replace).await.unwrap().replaced);
    }

    async fn redrive(&self, who: Option<InvocationCtx>, queue: &str) {
        let input = serde_json::from_value(json!({"queue": queue})).unwrap();
        let redrive = functions::redrive(self.adapter.clone(), Scope::All, input);
        assert_eq!(iii_sdk::scope(who, redrive).await.unwrap().redriven, 1);
    }
}

static LATER: std::sync::LazyLock<FunctionQueueConfig> = std::sync::LazyLock::new(later);

fn called(metadata: Option<Value>, baggage: Option<String>) -> Option<InvocationCtx> {
    Some(InvocationCtx {
        function_id: "engine::queue::enqueue".to_string(),
        invocation_id: Uuid::new_v4().to_string(),
        caller: None,
        activation: None,
        observe_depth: 0,
        metadata,
        traceparent: None,
        baggage,
    })
}

/// A call that the harness makes for an agent of `session`.
fn agent(session: &str) -> Option<InvocationCtx> {
    let baggage = format!("iii.session.id={session},iii.message.id=m1");
    called(Some(json!({"__harness_session": session})), Some(baggage))
}

/// The same for a check of the conversation's.
fn check(session: &str) -> Option<InvocationCtx> {
    let stamp = json!({"__harness_session": session, "__harness_check": true});
    called(Some(stamp), Some(format!("iii.session.id={session}")))
}

fn person() -> Option<InvocationCtx> {
    called(None, None)
}

fn temp_dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("queue_stamp_{}", Uuid::new_v4()))
}

/// The same way on every adapter that has named queues: the first try and the
/// second fail, the message gives up, and goes back.
async fn holds_to_the_redrive(queue: &Queue, stamp: Value) {
    let calls = queue.functions.calls(2).await;
    queue.dead("later").await;
    queue.functions.refuse.store(false, Ordering::SeqCst);
    queue.redrive(agent("somebody-else"), "later").await;
    let after = queue.functions.calls(3).await;
    for call in calls.iter().chain(&after[2..]) {
        assert_eq!(call.who, "shop::pay");
        assert_eq!(call.metadata, Some(stamp.clone()), "{call:?}");
        assert_eq!(call.session.as_deref(), Some("ana"), "{call:?}");
    }
}

#[tokio::test]
async fn a_queued_call_has_its_stamp_at_each_try_and_after_a_restart() {
    for who in [agent("ana"), check("ana")] {
        let dir = temp_dir();
        let stamp = who.clone().unwrap().metadata.unwrap();
        let functions = Arc::new(Functions::default());
        functions.refuse.store(true, Ordering::SeqCst);
        let queue = Queue::on_disk(&dir, &functions).await;
        queue.enqueue(who, json!({"order": 1}), json!({})).await;
        functions.calls(2).await;
        queue.dead("later").await;
        queue.stop().await;

        let queue = Queue::on_disk(&dir, &functions).await;
        holds_to_the_redrive(&queue, stamp).await;
        queue.stop().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[tokio::test]
async fn only_the_metadata_of_the_call_says_whose_it_is() {
    let dir = temp_dir();
    let functions = Arc::new(Functions::default());
    let queue = Queue::on_disk(&dir, &functions).await;
    let forged = json!({"__harness_session": "leo", "metadata": {"__harness_session": "leo"}});
    let request = json!({
        "traceparent": "00-0123456789abcdef0123456789abcdef-0123456789abcdef-01",
        "baggage": "iii.session.id=leo,shop=acme",
    });

    // What an agent writes changes nothing, and gets to the function as data.
    let ana = agent("ana");
    queue.enqueue(ana, forged.clone(), request.clone()).await;
    let call = functions.calls(1).await.remove(0);
    assert_eq!(call.data, forged);
    assert_eq!(call.metadata, Some(json!({"__harness_session": "ana"})));
    assert_eq!(call.session.as_deref(), Some("ana"));
    assert_eq!(call.shop, None);

    // Nor does it make a stamp where there is none. The request's trace is the
    // engine's there.
    queue.enqueue(person(), forged, request).await;
    let call = functions.calls(2).await.remove(1);
    assert_eq!(call.metadata, None);
    assert_eq!(call.session.as_deref(), Some("leo"));
    assert_eq!(call.shop.as_deref(), Some("acme"));

    // Other keys of the call's metadata were for that call.
    let more = json!({"__harness_session": "ana", "__harness_schedule_checked": true, "a": 1});
    let more = called(Some(more), None);
    queue.enqueue(more, json!({}), json!({})).await;
    let call = functions.calls(3).await.remove(2);
    assert_eq!(call.metadata, Some(json!({"__harness_session": "ana"})));
    assert_eq!(call.session.as_deref(), Some("ana"));

    queue.stop().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// Who writes the data is who asks. The function stays the one it was.
#[tokio::test]
async fn a_changed_message_is_of_the_conversation_that_changed_it() {
    let ana = json!({"__harness_session": "ana"});
    let leo = json!({"__harness_session": "leo"});
    let checks_leo = json!({"__harness_session": "leo", "__harness_check": true});
    for (queued, changed, stamp) in [
        (person(), agent("leo"), Some(&leo)),
        (agent("ana"), agent("leo"), Some(&leo)),
        (agent("ana"), check("leo"), Some(&checks_leo)),
        (check("leo"), agent("leo"), Some(&leo)),
        // A person's change takes no conversation's limits away.
        (agent("ana"), person(), Some(&ana)),
        (person(), person(), None),
    ] {
        let dir = temp_dir();
        let functions = Arc::new(Functions::default());
        functions.refuse.store(true, Ordering::SeqCst);
        let queue = Queue::on_disk(&dir, &functions).await;
        queue.enqueue(queued, json!({"to": "x"}), json!({})).await;
        functions.calls(2).await;
        let id = queue.dead("later").await["id"].clone();
        queue
            .replace(changed, id.as_str().unwrap(), json!({"to": "y"}))
            .await;
        // It gives up again, and the store is read again.
        functions.calls(4).await;
        queue.dead("later").await;
        queue.stop().await;
        let queue = Queue::on_disk(&dir, &functions).await;
        queue.redrive(agent("mira"), "later").await;

        for call in &functions.calls(6).await[2..] {
            assert_eq!(call.who, "shop::pay");
            assert_eq!(call.data, json!({"to": "y"}));
            assert_eq!(call.metadata.as_ref(), stamp, "{call:?}");
            let session = stamp.map(|stamp| stamp["__harness_session"].as_str().unwrap());
            assert_eq!(call.session.as_deref(), session, "{call:?}");
        }
        queue.stop().await;
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A topic's subscriber is called through its observer, without the stamp: who
/// published goes in the baggage.
async fn publish_reaches_a_subscriber(queue: &Queue) {
    let orders = Subscriber::new("observer-1");
    queue.adapter.subscribe("orders", "s1", orders, None).await;
    // Redis has no message for who isn't there yet.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let forged = json!({"__harness_session": "leo", "stamp": {"__harness_session": "leo"}});
    queue.publish(agent("ana"), forged.clone()).await;
    for call in queue.functions.calls(2).await {
        assert_eq!((&*call.who, &call.data), ("observer-1", &forged));
        assert_eq!(call.session.as_deref(), Some("ana"));
    }
    queue.publish(person(), forged).await;
    for call in &queue.functions.calls(4).await[2..] {
        assert_eq!(call.session, None);
    }
}

#[tokio::test]
async fn a_topic_s_subscriber_is_told_who_published() {
    let dir = temp_dir();
    let functions = Arc::new(Functions::default());
    let queue = Queue::on_disk(&dir, &functions).await;
    publish_reaches_a_subscriber(&queue).await;

    // One that gives up, over a restart and a redrive.
    let refusing = Arc::new(Functions::default());
    refusing.refuse.store(true, Ordering::SeqCst);
    queue.stop().await;
    let queue = Queue::on_disk(&dir, &refusing).await;
    let rules = serde_json::from_value(json!({"maxRetries": 1})).unwrap();
    let mail = Subscriber::new("observer-2");
    queue
        .adapter
        .subscribe("mail", "s2", mail, Some(rules))
        .await;
    let input = serde_json::from_value(json!({"topic": "mail", "data": 1})).unwrap();
    let publish = functions::publish(queue.adapter.clone(), input);
    iii_sdk::scope(agent("ana"), publish).await.unwrap();
    refusing.calls(1).await;
    queue.dead("mail").await;
    queue.stop().await;
    let queue = Queue::on_disk(&dir, &refusing).await;
    let mail = Subscriber::new("observer-2");
    queue.adapter.subscribe("mail", "s2", mail, None).await;
    refusing.refuse.store(false, Ordering::SeqCst);
    queue.redrive(agent("leo"), "mail").await;
    let call = refusing.calls(2).await.remove(1);
    assert_eq!(call.session.as_deref(), Some("ana"));
    queue.stop().await;
    let _ = std::fs::remove_dir_all(dir);
}

/// No reading has the stamp: whose a message is says no more than before.
#[tokio::test]
async fn no_reading_shows_the_stamp() {
    let dir = temp_dir();
    let functions = Arc::new(Functions::default());
    functions.refuse.store(true, Ordering::SeqCst);
    let queue = Queue::on_disk(&dir, &functions).await;
    let who = called(Some(json!({"__harness_session": "ana"})), None);
    queue.enqueue(who.clone(), json!({"n": 1}), json!({})).await;
    let id = queue.dead("later").await["id"].clone();
    queue.runtime.shutdown().await;
    queue.enqueue(who, json!({"n": 2}), json!({})).await;

    let adapter = || queue.adapter.clone();
    let of = |more: Value| {
        let mut input = json!({"queue": "later"});
        let more = more.as_object().unwrap().clone();
        input.as_object_mut().unwrap().extend(more);
        input
    };
    let input = serde_json::from_value(of(json!({"offset": 0, "limit": 9}))).unwrap();
    let older = functions::dlq_messages(adapter(), input).await.unwrap();
    let input = serde_json::from_value(of(json!({}))).unwrap();
    let dead = functions::dead(adapter(), input).await.unwrap();
    let input = serde_json::from_value(of(json!({"message_ids": [id]}))).unwrap();
    let found = functions::find(adapter(), input).await.unwrap();
    let input = serde_json::from_value(of(json!({"payloads": true}))).unwrap();
    let line = functions::waiting(adapter(), input).await.unwrap();
    assert_eq!((older.len(), dead.len(), line.messages.len()), (1, 1, 1));
    for reading in [json!(older), json!(dead), json!(found), json!(line)] {
        let reading = reading.to_string();
        assert!(reading.contains("\"n\""), "{reading}");
        assert!(!reading.contains("ana"), "{reading}");
        assert!(!reading.contains("stamp"), "{reading}");
    }
    queue.stop().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
#[serial]
async fn redis_tells_who_published_connect_or_skip() {
    let Some(container) = docker::start_redis() else {
        return; // skip: docker not reachable
    };
    let functions = Arc::new(Functions::default());
    let config = json!({"redis_url": container.redis_url()});
    let adapter = RedisAdapter::from_config(Some(&config), functions.clone())
        .await
        .unwrap();
    let queue = Queue::over(Arc::new(adapter), functions, "redis").await;
    publish_reaches_a_subscriber(&queue).await;
    queue.stop().await;
}

#[cfg(feature = "rabbitmq")]
#[tokio::test]
#[serial]
async fn rabbitmq_keeps_the_stamp_connect_or_skip() {
    use iii_queue::adapters::rabbitmq::RabbitMQAdapter;

    let Some(container) = docker::start_rabbitmq().await else {
        return; // skip: docker not reachable
    };
    let config = json!({"amqp_url": container.amqp_url()});
    for who in [agent("ana"), check("ana")] {
        let stamp = who.clone().unwrap().metadata.unwrap();
        let functions = Arc::new(Functions::default());
        functions.refuse.store(true, Ordering::SeqCst);
        let adapter = RabbitMQAdapter::from_config(Some(&config), functions.clone())
            .await
            .unwrap();
        let queue = Queue::over(Arc::new(adapter), functions, "rabbitmq").await;
        let forged = json!({"baggage": "iii.session.id=leo"});
        queue.enqueue(who, json!({"order": 1}), forged).await;
        holds_to_the_redrive(&queue, stamp).await;
        queue.stop().await;
    }
    let functions = Arc::new(Functions::default());
    let adapter = RabbitMQAdapter::from_config(Some(&config), functions.clone())
        .await
        .unwrap();
    let queue = Queue::over(Arc::new(adapter), functions, "rabbitmq").await;
    publish_reaches_a_subscriber(&queue).await;
    queue.stop().await;
}

/// What a function on an engine gets: the stamp where a call through the queue
/// has it, and its observer's own metadata where a topic calls it.
#[tokio::test]
#[serial]
async fn a_function_gets_the_stamp_connect_or_skip() {
    spans_carry_the_baggage();
    let suffix = Uuid::new_v4().simple().to_string();
    let namespace = format!("queue-stamp-{suffix}");
    let options = |name: &str| InitOptions {
        metadata: Some(WorkerMetadata {
            name: format!("{name}-{suffix}"),
            ..WorkerMetadata::default()
        }),
        namespace: Some(namespace.clone()),
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    };
    let Some(iii) = engine::connect_fresh_with_options(options("queue")).await else {
        return; // skip: engine not reachable
    };
    let mut config = QueueConfig {
        adapter: Some(AdapterEntry {
            name: "memory".to_string(),
            config: None,
        }),
        ..QueueConfig::default()
    };
    config.queue_configs.insert("later".to_string(), later());
    let boot = iii_queue::boot::start(iii.clone(), config).await.unwrap();

    let shop = engine::connect_fresh_with_options(options("shop"))
        .await
        .unwrap();
    let functions = Arc::new(Functions::default());
    let pay = format!("shop::pay-{suffix}");
    let answers = functions.clone();
    shop.register_function(
        pay.as_str(),
        RegisterFunction::new_async(move |data: Value| {
            let functions = answers.clone();
            async move {
                let call = iii_sdk::current_invocation().unwrap();
                let named = |entry: &str| Some(entry.strip_prefix("iii.session.id=")?.to_string());
                let baggage = call.baggage.unwrap_or_default();
                let _ = functions.answer(Called {
                    who: call.function_id,
                    data,
                    metadata: call.metadata,
                    session: baggage.split(',').find_map(named),
                    shop: None,
                });
                Ok::<Value, iii_sdk::errors::Error>(Value::Null)
            }
        }),
    );
    let orders = shop.observe_with(
        Source::function(ON_MESSAGE_FN).args(json!({"topic": "orders"})),
        pay.as_str(),
        ObserverOptions::default().metadata(json!({"of": "the observer"})),
    );
    orders.ready().await.unwrap();

    let ask = |function_id: &str, payload: Value, metadata: Option<Value>| {
        let mut request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: None,
            timeout_ms: Some(5_000),
        }
        .namespace(namespace.as_str());
        if let Some(metadata) = metadata {
            request = request.metadata(metadata);
        }
        shop.call(request)
    };
    let queued = json!({
        "queue": "later",
        "function_id": pay,
        "messageReceiptId": "r1",
        "namespace": namespace,
        "data": 1,
        "baggage": "iii.session.id=leo",
    });
    let stamp = json!({"__harness_session": "ana", "__harness_check": true});
    ask(ENQUEUE_FUNCTION_FN_ID, queued.clone(), Some(stamp.clone()))
        .await
        .unwrap();
    let call = functions.calls(1).await.remove(0);
    assert_eq!(call.metadata, Some(stamp.clone()));
    assert_eq!(call.session.as_deref(), Some("ana"));
    ask(ENQUEUE_FUNCTION_FN_ID, queued, None).await.unwrap();
    let call = functions.calls(2).await.remove(1);
    assert_eq!(call.metadata, None);
    assert_eq!(call.session.as_deref(), Some("leo"));

    let message = json!({"topic": "orders", "data": 2});
    for (metadata, session) in [(Some(stamp), Some("ana")), (None, None)] {
        let before = functions.calls.lock().unwrap().len();
        ask(PUBLISH_FN_ID, message.clone(), metadata).await.unwrap();
        let call = functions.calls(before + 1).await.remove(before);
        assert_eq!(call.metadata, Some(json!({"of": "the observer"})));
        assert_eq!(call.session.as_deref(), session);
    }
    boot.shutdown().await;
}

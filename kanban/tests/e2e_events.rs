//! `kanban::on-change` and `kanban::on-comment` against a live engine: the
//! added hook's rejection, what the deliver hook hands each observer (the
//! event itself, with the observer's metadata as the sidecar), and what a
//! caller gets back.
//!
//! Each test boots the worker's event functions and catalog in-process on one
//! connection (the owner, with its board in a temp folder) and observes them
//! from another (the consumer). They run only against the engine
//! `III_ENGINE_WS_URL` names, which must be a throwaway one: the tests create
//! tickets and register kanban and harness function ids there, so an engine
//! that runs a real kanban gets them. There is no default URL. Unset, or with
//! nothing listening there, the tests skip; `III_E2E_REQUIRE=1` makes them
//! fail instead.

mod world;

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use iii_kanban::config::KanbanConfig;
use iii_kanban::events::{self, ON_CHANGE_FN, ON_COMMENT_FN, TICKET_OR_PARENT_REQUIRED, Which};
use iii_kanban::functions::{self, Ctx};
use iii_kanban::{session_links, session_project};
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, ObserverHandle, ObserverOptions, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};

/// Both tests register the same function ids; one runs at a time.
static ENGINE_SLOT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The engine the tests run against: `III_ENGINE_WS_URL`, set explicitly.
fn ws_url() -> Option<String> {
    std::env::var("III_ENGINE_WS_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
}

/// Whether anything accepts connections at the engine URL's host and port.
fn listening(url: &str) -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let address = url
        .trim_start_matches("ws://")
        .trim_start_matches("wss://")
        .split('/')
        .next()
        .unwrap_or_default();
    address
        .to_socket_addrs()
        .into_iter()
        .flatten()
        .any(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_ok())
}

fn skip_or_fail(why: &str) -> Option<Connection> {
    if std::env::var("III_E2E_REQUIRE").is_ok() {
        panic!("e2e requires a throwaway iii engine: {why}");
    }
    eprintln!("[skip] {why}; set III_E2E_REQUIRE=1 to fail instead");
    None
}

/// A connection that ends with its test, a failed one too: left behind, its
/// worker would answer the tests after it with a board of its own.
struct Connection(Arc<IIIClient>);

impl std::ops::Deref for Connection {
    type Target = Arc<IIIClient>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

/// A connection under its own worker name, or `None` (skip) when no engine
/// answers and `III_E2E_REQUIRE` is unset.
async fn connect(name: &str) -> Option<Connection> {
    let Some(url) = ws_url() else {
        return skip_or_fail("III_ENGINE_WS_URL is not set (there is no default engine)");
    };
    if !listening(&url) {
        return skip_or_fail(&format!("no iii engine reachable at {url}"));
    }
    let iii = Connection(Arc::new(register_worker(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    )));
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let probe = iii
            .call(CallRequest {
                function_id: "engine::workers::list".to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(800),
            })
            .await;
        if probe.is_ok() {
            return Some(iii);
        }
    }
    iii.shutdown_async().await;
    skip_or_fail(&format!("the iii engine at {url} did not answer"))
}

/// The kanban worker as `main` boots it, minus the configuration worker and
/// the UIs: the event functions with their hooks, then the catalog, with the
/// board in `folder`.
fn boot_owner(iii: &Arc<IIIClient>, folder: &std::path::Path) -> Arc<Ctx> {
    let config = KanbanConfig {
        data_path: folder.join("data").to_string_lossy().into_owned(),
        agents_path: folder.join("agents").to_string_lossy().into_owned(),
        ..KanbanConfig::default()
    };
    let config = Arc::new(RwLock::new(config));
    events::register(iii);
    session_project::register_event(iii);
    let ctx = Arc::new(Ctx::new(iii.clone(), config));
    functions::register_functions(&ctx);
    session_project::follow(&ctx);
    ctx
}

/// Registers `id` on `iii`; every payload it receives lands in the result.
fn recorder(iii: &IIIClient, id: &str) -> Arc<Mutex<Vec<Value>>> {
    let received = Arc::new(Mutex::new(Vec::new()));
    let sink = received.clone();
    iii.register_function(
        id,
        RegisterFunction::new(move |payload: Value| {
            sink.lock().unwrap().push(payload);
            Ok::<_, Error>(json!({ "ok": true }))
        }),
    );
    received
}

/// One delivery: the payload and the metadata sidecar it came with.
type Delivery = (Value, Option<Value>);

/// Registers `id` on `iii`; every payload it receives lands in the result
/// with its metadata sidecar.
fn sidecar_recorder(iii: &IIIClient, id: &str) -> Arc<Mutex<Vec<Delivery>>> {
    let received = Arc::new(Mutex::new(Vec::new()));
    let sink = received.clone();
    iii.register_function(
        id,
        RegisterFunction::new(move |payload: Value, metadata: Option<Value>| {
            sink.lock().unwrap().push((payload, metadata));
            Ok::<_, Error>(json!({ "ok": true }))
        }),
    );
    received
}

fn taken<T: Clone>(received: &Mutex<Vec<T>>) -> Vec<T> {
    received.lock().unwrap().clone()
}

async fn settled(handle: &ObserverHandle) -> Result<(), Error> {
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer neither became active nor failed within 10 s")
}

/// Waits until every recorder in `wanted` holds one payload.
async fn arrived<T>(wanted: &[(&str, &Arc<Mutex<Vec<T>>>)]) {
    for _ in 0..100 {
        if wanted
            .iter()
            .all(|(_, got)| !got.lock().unwrap().is_empty())
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let missing: Vec<&str> = wanted
        .iter()
        .filter(|(_, got)| got.lock().unwrap().is_empty())
        .map(|(name, _)| *name)
        .collect();
    panic!("no delivery reached {missing:?} within 5 s");
}

/// It waits for long: a busy machine may stop the engine for some seconds.
async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(30_000),
    })
    .await
    .unwrap_or_else(|e| panic!("{function_id}: {e}"))
}

/// The owner registers on its own connection, so a call right after
/// [`boot_owner`] can reach the engine first: wait until it answers.
async fn booted(iii: &IIIClient) {
    for _ in 0..100 {
        let request = CallRequest {
            function_id: "kanban::overview::get".to_string(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(5_000),
        };
        if iii.call(request).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the kanban worker did not answer within 5 s");
}

async fn create_ticket(iii: &IIIClient, title: &str) -> String {
    let ticket = call(iii, "kanban::ticket::create", json!({ "title": title })).await;
    ticket["key"]
        .as_str()
        .unwrap_or_else(|| panic!("no key in {ticket}"))
        .to_string()
}

/// The whole ticket carries its comments, activity and progress; the summary
/// carries only the board-card fields.
fn assert_full(ticket: &Value) {
    for field in ["comments", "activity", "progress", "children"] {
        assert!(
            ticket.get(field).is_some(),
            "full ticket lacks {field}: {ticket}"
        );
    }
}

fn assert_summary(ticket: &Value) {
    assert!(
        ticket["comment_count"].is_u64(),
        "summary lacks comment_count: {ticket}"
    );
    for field in ["comments", "activity", "progress", "children"] {
        assert!(
            ticket.get(field).is_none(),
            "summary carries {field}: {ticket}"
        );
    }
}

#[tokio::test]
async fn on_comment_rejects_an_observer_without_ticket_or_parent_and_delivers_per_observer() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-comment-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-comment-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let key = create_ticket(&consumer, "commented").await;
    let other = create_ticket(&consumer, "untouched").await;

    let summary = recorder(&consumer, "e2e::comment-summary");
    let full = recorder(&consumer, "e2e::comment-full");
    let filtered = recorder(&consumer, "e2e::comment-filtered");
    let elsewhere = recorder(&consumer, "e2e::comment-elsewhere");
    let unscoped = recorder(&consumer, "e2e::comment-unscoped");

    // Neither ticket_id nor parent_id: the added hook rejects it.
    let rejected = consumer.observe(
        Source::function(ON_COMMENT_FN).args(json!({})),
        "e2e::comment-unscoped",
    );
    match settled(&rejected).await {
        Err(Error::Remote { code, .. }) => assert_eq!(code, TICKET_OR_PARENT_REQUIRED),
        other => panic!("expected {TICKET_OR_PARENT_REQUIRED}, got {other:?}"),
    }

    let handles = [
        consumer.observe(
            Source::function(ON_COMMENT_FN).args(json!({ "ticket_id": key, "ticket": "summary" })),
            "e2e::comment-summary",
        ),
        consumer.observe(
            Source::function(ON_COMMENT_FN).args(json!({ "ticket_id": key })),
            "e2e::comment-full",
        ),
        // Its args select the comment; its filters do not.
        consumer.observe(
            Source::function(ON_COMMENT_FN)
                .args(json!({ "ticket_id": key }))
                .filters(json!({ "input.author": { "$eq": "someone-else" } })),
            "e2e::comment-filtered",
        ),
        // Its args select another ticket.
        consumer.observe(
            Source::function(ON_COMMENT_FN).args(json!({ "ticket_id": other })),
            "e2e::comment-elsewhere",
        ),
    ];
    for handle in &handles {
        settled(handle).await.expect("a scoped on-comment observer");
    }

    call(
        &consumer,
        "kanban::comment::create",
        json!({ "ticket_id": key, "body": "looks good", "author": "reviewer" }),
    )
    .await;
    arrived(&[("summary", &summary), ("full", &full)]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The target receives the event itself, its ticket cut to the summary
    // when the observer asked for it.
    let summary = taken(&summary);
    assert_eq!(summary.len(), 1, "{summary:?}");
    let event = &summary[0];
    assert_eq!(event["event"], "comment.created");
    assert_eq!(event["ticket_key"], key.as_str());
    assert_eq!(event["author"], "reviewer");
    assert_eq!(event["comment"]["body"], "looks good");
    assert_summary(&event["ticket"]);
    assert_eq!(event["ticket"]["comment_count"], 1);

    let full = taken(&full);
    assert_eq!(full.len(), 1, "{full:?}");
    let event = &full[0];
    assert_eq!(event["event"], "comment.created");
    assert_full(&event["ticket"]);
    assert_eq!(event["ticket"]["comments"][0]["body"], "looks good");

    assert!(
        taken(&filtered).is_empty(),
        "a filter miss got {:?}",
        taken(&filtered)
    );
    assert!(
        taken(&elsewhere).is_empty(),
        "another ticket's observer got {:?}",
        taken(&elsewhere)
    );
    assert!(
        taken(&unscoped).is_empty(),
        "the rejected observer got {:?}",
        taken(&unscoped)
    );

    for handle in &handles {
        let _ = handle.dispose().await;
    }
    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

/// A ticket that comes after another: refused in words, told on its own write
/// and on no other, and right again in every read after the other changed.
#[tokio::test]
async fn a_ticket_that_waits_is_told_by_the_one_it_waits_for() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-after-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-after-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    booted(&consumer).await;
    let first = create_ticket(&consumer, "first").await;
    let made = json!({ "title": "second", "after": [first] });
    let second = call(&consumer, "kanban::ticket::create", made).await;
    assert_eq!(second["after"][0]["stage"], "todo");
    let id = second["after"][0]["id"].clone();
    let second = second["key"].as_str().unwrap().to_string();

    let refused = consumer
        .call(CallRequest {
            function_id: "kanban::ticket::update".to_string(),
            payload: json!({ "id": first, "after": [second] }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap_err()
        .to_string();
    let why = format!("{first} can't come after {second}: {second} already comes after {first}");
    assert!(refused.ends_with(&why), "{refused}");

    let heard = recorder(&consumer, "e2e::after-heard");
    let handle = consumer.observe(
        Source::function(ON_CHANGE_FN).args(json!({ "ticket": "summary" })),
        "e2e::after-heard",
    );
    settled(&handle).await.expect("an on-change observer");
    let writes = [
        (
            "move",
            json!({ "id": first, "status": "done" }),
            json!([true]),
        ),
        (
            "move",
            json!({ "id": first, "status": "todo" }),
            json!([false]),
        ),
        ("delete", json!({ "id": first }), json!([])),
        ("restore", json!({ "id": first }), json!([false])),
        (
            "update",
            json!({ "id": second, "remove_after": [first] }),
            json!([]),
        ),
        (
            "update",
            json!({ "id": second, "add_after": [first] }),
            json!([false]),
        ),
        ("update", json!({ "id": second, "after": [] }), json!([])),
    ];
    let mut told = Vec::new();
    for (write, input, done) in writes {
        told.push(input["id"].clone());
        call(&consumer, &format!("kanban::ticket::{write}"), input).await;
        let read = call(&consumer, "kanban::ticket::get", json!({ "id": second })).await;
        let entries = read["after"].as_array().unwrap().iter();
        let entries: Vec<&Value> = entries.map(|entry| &entry["done"]).collect();
        assert_eq!(json!(entries), done, "{write}");
        let other = call(&consumer, "kanban::ticket::get", json!({ "id": first })).await;
        assert!(other["waited_by"].is_array(), "{other}");
    }
    for _ in 0..100 {
        if taken(&heard).len() >= told.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut heard = taken(&heard);
    heard.sort_by_key(|event| event["at"].as_str().unwrap().to_string());
    let keys: Vec<Value> = heard.iter().map(|e| e["ticket_key"].clone()).collect();
    assert_eq!(
        keys, told,
        "one event for each write, of the ticket written"
    );
    assert_eq!(heard[0]["ticket"]["id"], id);

    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
async fn on_change_delivers_the_summary_or_the_whole_ticket_and_skips_filter_misses() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-change-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-change-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let key = create_ticket(&consumer, "moving").await;
    let other = create_ticket(&consumer, "parked").await;

    let summary = recorder(&consumer, "e2e::change-summary");
    let full = recorder(&consumer, "e2e::change-full");
    let filtered = recorder(&consumer, "e2e::change-filtered");
    let elsewhere = recorder(&consumer, "e2e::change-elsewhere");

    let handles = [
        consumer.observe(
            Source::function(ON_CHANGE_FN).args(json!({ "ticket_id": key, "ticket": "summary" })),
            "e2e::change-summary",
        ),
        consumer.observe(
            Source::function(ON_CHANGE_FN).args(json!({ "ticket_id": key })),
            "e2e::change-full",
        ),
        consumer.observe(
            Source::function(ON_CHANGE_FN)
                .args(json!({ "ticket_id": key }))
                .filters(json!({ "input.event": { "$eq": "ticket.deleted" } })),
            "e2e::change-filtered",
        ),
        consumer.observe(
            Source::function(ON_CHANGE_FN).args(json!({ "ticket_id": other })),
            "e2e::change-elsewhere",
        ),
    ];
    for handle in &handles {
        settled(handle).await.expect("an on-change observer");
    }

    call(
        &consumer,
        "kanban::ticket::move",
        json!({ "id": key, "status": "in_progress" }),
    )
    .await;
    arrived(&[("summary", &summary), ("full", &full)]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let summary = taken(&summary);
    assert_eq!(summary.len(), 1, "{summary:?}");
    let event = &summary[0];
    assert_eq!(event["event"], "ticket.moved");
    assert_eq!(event["ticket_key"], key.as_str());
    assert_summary(&event["ticket"]);
    assert_eq!(event["ticket"]["status"], "in_progress");

    let full = taken(&full);
    assert_eq!(full.len(), 1, "{full:?}");
    let event = &full[0];
    assert_eq!(event["event"], "ticket.moved");
    assert_full(&event["ticket"]);
    assert_eq!(event["ticket"]["status"], "in_progress");

    assert!(
        taken(&filtered).is_empty(),
        "a filter miss got {:?}",
        taken(&filtered)
    );
    assert!(
        taken(&elsewhere).is_empty(),
        "another ticket's observer got {:?}",
        taken(&elsewhere)
    );

    for handle in &handles {
        let _ = handle.dispose().await;
    }
    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

/// The raw event a target receives: no `Observed` envelope around it.
fn assert_raw_event(payload: &Value, event: &str) {
    assert_eq!(payload["event"], event, "{payload}");
    for envelope_field in ["observer_id", "activation_id", "function_id"] {
        assert!(
            payload.get(envelope_field).is_none(),
            "an envelope field {envelope_field} reached the target: {payload}"
        );
    }
}

/// The harness binds an agent to an event function with an observer whose
/// metadata is `{ __binding: <id> }` and reads that pointer from the
/// delivery's sidecar. The deliver hooks call targets through the observer,
/// so a target gets the event itself (summary-cut when its args ask) with the
/// observer's metadata as the sidecar; and a caller of either function gets
/// the event back.
#[tokio::test]
async fn targets_get_the_event_with_the_observer_metadata_and_callers_get_the_event() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-binding-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-binding-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let key = create_ticket(&consumer, "bound").await;

    let change = sidecar_recorder(&consumer, "e2e::binding-change");
    let summary = sidecar_recorder(&consumer, "e2e::binding-summary");
    let comment = sidecar_recorder(&consumer, "e2e::binding-comment");
    let config = sidecar_recorder(&consumer, "e2e::binding-config");
    let bound =
        |binding: &str| ObserverOptions::default().metadata(json!({ "__binding": binding }));
    let handles = [
        consumer.observe_with(
            Source::function(ON_CHANGE_FN)
                .args(json!({ "ticket_id": key, "events": ["ticket.moved"] })),
            "e2e::binding-change",
            bound("binding-change"),
        ),
        consumer.observe_with(
            Source::function(ON_CHANGE_FN).args(json!({
                "ticket_id": key,
                "ticket": "summary",
                "events": ["ticket.moved"],
            })),
            "e2e::binding-summary",
            bound("binding-summary"),
        ),
        consumer.observe_with(
            Source::function(ON_COMMENT_FN).args(json!({ "ticket_id": key })),
            "e2e::binding-comment",
            bound("binding-comment"),
        ),
        consumer.observe_with(
            Source::function(ON_CHANGE_FN).args(json!({ "events": ["config.updated"] })),
            "e2e::binding-config",
            bound("binding-config"),
        ),
    ];
    for handle in &handles {
        settled(handle).await.expect("a bound observer");
    }

    call(
        &consumer,
        "kanban::ticket::move",
        json!({ "id": key, "status": "in_progress" }),
    )
    .await;
    call(
        &consumer,
        "kanban::comment::create",
        json!({ "ticket_id": key, "body": "on it", "author": "agent" }),
    )
    .await;
    arrived(&[
        ("change", &change),
        ("summary", &summary),
        ("comment", &comment),
    ])
    .await;

    // The host calls its private event function itself; the deliver hook
    // hands the caller the event it was called with.
    let event = json!({ "event": "config.updated", "at": "2026-10-30T00:00:00Z" });
    let answer = owner
        .call(CallRequest {
            function_id: ON_CHANGE_FN.to_string(),
            payload: event.clone(),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("the host calls kanban::on-change");
    assert_eq!(answer, event);
    arrived(&[("config", &config)]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    let change = taken(&change);
    assert_eq!(change.len(), 1, "{change:?}");
    let (payload, metadata) = &change[0];
    assert_raw_event(payload, "ticket.moved");
    assert_full(&payload["ticket"]);
    assert_eq!(metadata, &Some(json!({ "__binding": "binding-change" })));

    let summary = taken(&summary);
    assert_eq!(summary.len(), 1, "{summary:?}");
    let (payload, metadata) = &summary[0];
    assert_raw_event(payload, "ticket.moved");
    assert_summary(&payload["ticket"]);
    assert_eq!(metadata, &Some(json!({ "__binding": "binding-summary" })));

    let comment = taken(&comment);
    assert_eq!(comment.len(), 1, "{comment:?}");
    let (payload, metadata) = &comment[0];
    assert_raw_event(payload, "comment.created");
    assert_eq!(payload["comment"]["body"], "on it");
    assert_eq!(metadata, &Some(json!({ "__binding": "binding-comment" })));

    let config = taken(&config);
    assert_eq!(config.len(), 1, "{config:?}");
    let (payload, metadata) = &config[0];
    // The event as called, with the engine's caller stamp of every call a
    // worker makes.
    let mut delivered = payload.clone();
    delivered
        .as_object_mut()
        .expect("an event object")
        .remove("_caller_worker_id");
    assert_eq!(delivered, event);
    assert_eq!(metadata, &Some(json!({ "__binding": "binding-config" })));

    for handle in &handles {
        let _ = handle.dispose().await;
    }
    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
async fn question_observers_and_boot_reconciliation_use_the_harness_contract() {
    use iii_kanban::questions;
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-questions").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    questions::register(&ctx);
    let Some(harness) = connect("kanban-e2e-harness").await else {
        owner.shutdown_async().await;
        return;
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let key = create_ticket(&owner, "linked by session metadata").await;
    let other = create_ticket(&owner, "settled before ask").await;

    let comment_events = recorder(&owner, "e2e::question-comments");
    let comments_handle = owner.observe(
        Source::function(ON_COMMENT_FN).args(json!({"ticket_id":other})),
        "e2e::question-comments",
    );
    settled(&comments_handle).await.unwrap();
    // Before the harness comes up, the observers remain pending and replay retries.
    assert!(questions::reconcile(&ctx, Which::Local).await.is_err());
    questions::spawn_reconcile(ctx.clone());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let pending = json!({
        "session_id":"session-1","question_id":"call-1","turn_id":"turn-1",
        "asked_at":1795262400000_i64,"about":{},"state":"open","on_expiry":"block",
        "questions":[{"header":"Builds","question":"Isolate?","multi_select":false,
            "options":[{"label":"Yes","recommended":true},{"label":"No"}]}]
    });
    let mut settled = pending.clone();
    settled["question_id"] = json!("call-2");
    settled["about"] = json!({"ticket":other});
    settled["state"] = json!("answered");
    settled["outcome"] = json!("answered");
    settled["by"] = json!({"channel":"chat","user":"Pat"});
    settled["answer_text"] = json!("Yes");
    settled["settled_at"] = json!(1795262460000_i64);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let repeated = Arc::new(Mutex::new(false));
    let requests = calls.clone();
    let repeat = repeated.clone();
    let first = pending.clone();
    let second = settled.clone();
    harness.register_function(
        "harness::ask::list",
        RegisterFunction::new(move |request: Value| {
            requests.lock().unwrap().push(request.clone());
            Ok::<_, Error>(if *repeat.lock().unwrap() {
                json!({"entries":[],"cursor":"loop"})
            } else if request["cursor"].is_null() {
                json!({"entries":[first],"cursor":"page-2"})
            } else {
                assert_eq!(request["cursor"], "page-2");
                json!({"entries":[second]})
            })
        }),
    );
    let session_calls = Arc::new(Mutex::new(Vec::new()));
    let sessions = session_calls.clone();
    let fallback_key = key.clone();
    harness.register_function(
        "session::get",
        RegisterFunction::new(move |request: Value| {
            sessions.lock().unwrap().push(request);
            Ok::<_, Error>(json!({"meta":{"metadata":{"kanban_ticket":fallback_key}}}))
        }),
    );
    for source in ["harness::on-ask", "harness::on-ask-settled"] {
        harness.register_function(
            source,
            RegisterFunction::new(|entry: Value| Ok::<_, Error>(entry)),
        );
    }
    let answers = recorder(&harness, "harness::ask::answer");
    // Retry is five seconds; wait for the complete two-page boot replay.
    let mut complete = false;
    for _ in 0..100 {
        let board = ctx.store.read().await.unwrap();
        if board
            .tickets
            .values()
            .map(|ticket| ticket.comments.len())
            .sum::<usize>()
            == 3
            && taken(&comment_events).len() == 2
        {
            complete = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(complete, "boot retry did not replay both pages");
    arrived(&[("question pair", &comment_events)]).await;
    // Each event is delivered on its own, so the answer's may arrive first.
    let mut pair = taken(&comment_events);
    if !pair[0]["comment"]["question"].is_object() {
        eprintln!("the answer arrived first");
        pair.reverse();
    }
    assert_eq!(pair.len(), 2);
    assert!(pair[0]["comment"]["question"].is_object());
    assert_eq!(pair[1]["comment"]["parent_id"], pair[0]["comment"]["id"]);
    assert_eq!(pair[0]["ticket"]["open_questions"], 1);
    assert_eq!(pair[1]["ticket"]["open_questions"], 0);
    assert_eq!(taken(&calls).len(), 2);
    let mut sessions = taken(&session_calls);
    sessions[0]
        .as_object_mut()
        .unwrap()
        .remove("_caller_worker_id");
    assert_eq!(sessions, vec![json!({"session_id":"session-1"})]);
    let ticket = call(&owner, "kanban::ticket::get", json!({"id":key})).await;
    assert_eq!(ticket["open_questions"], 1);
    let comment_id = ticket["comments"][0]["id"].clone();
    let other_ticket = call(&owner, "kanban::ticket::get", json!({"id":other})).await;
    assert_eq!(other_ticket["open_questions"], 0);
    assert_eq!(
        other_ticket["comments"][0]["created_at"],
        "2026-11-21T12:00:00.000Z"
    );
    assert_eq!(
        other_ticket["comments"][1]["created_at"],
        "2026-11-21T12:01:00.000Z"
    );
    // A second replay is idempotent, including the fallback-linked entry.
    questions::reconcile(&ctx, Which::Local).await.unwrap();
    assert_eq!(taken(&session_calls).len(), 1);
    call(&owner,"kanban::question::answer",json!({"ticket_id":key,"comment_id":comment_id,"answers":[{"header":"Builds","choice":"Yes"}],"user":"Pat"})).await;
    let mut forwarded = taken(&answers);
    forwarded[0]
        .as_object_mut()
        .unwrap()
        .remove("_caller_worker_id");
    assert_eq!(
        forwarded,
        vec![
            json!({"session_id":"session-1","question_id":"call-1","answers":[{"header":"Builds","choice":"Yes"}],"by":{"channel":"kanban","user":"Pat"}})
        ]
    );
    assert_eq!(
        call(&owner, "kanban::ticket::get", json!({"id":key})).await["open_questions"],
        1
    );
    let mut event = settled.clone();
    event["question_id"] = json!("call-1");
    event["about"] = json!({});
    call(&harness, "harness::on-ask-settled", event).await;
    let mut closed = false;
    for _ in 0..50 {
        if call(&owner, "kanban::ticket::get", json!({"id":key})).await["open_questions"] == 0 {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(closed, "settled observer did not deliver its input entry");
    call(&harness, "harness::on-ask", pending).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        call(&owner, "kanban::ticket::get", json!({"id":key})).await["comments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let recorded = call(&owner,"kanban::question::record",json!({"ticket_id":key,"questions":[{"header":"Storage","question":"Where?"}],"answer_text":"Existing store","recorded_by":"backend-engineer"})).await;
    assert_eq!(recorded["state"], "recorded");
    assert_eq!(recorded["comment"]["recorded_by"], "backend-engineer");
    let assumptions = call(
        &owner,
        "kanban::question::list",
        json!({"state":"recorded"}),
    )
    .await;
    assert_eq!(assumptions["count"], 1);
    assert_eq!(
        assumptions["questions"][0]["answer"]["answer"]["answer_text"],
        "Existing store"
    );
    comments_handle.dispose().await.unwrap();
    *repeated.lock().unwrap() = true;
    assert!(
        questions::reconcile(&ctx, Which::Local)
            .await
            .unwrap_err()
            .to_string()
            .contains("repeated its cursor")
    );
    harness.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
async fn a_missing_harness_ask_keeps_the_answer_on_the_card_as_not_delivered() {
    use iii_kanban::questions::{self, AskEntry};
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-missing-ask").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    let Some(harness) = connect("kanban-e2e-missing-ask-harness").await else {
        owner.shutdown_async().await;
        return;
    };
    harness.register_function(
        "harness::ask::answer",
        RegisterFunction::new(|_: Value| {
            Err::<Value, _>(Error::Handler(
                "harness/invalid_request: ask entry not found".into(),
            ))
        }),
    );
    let key = create_ticket(&owner, "session was deleted").await;
    let entry: AskEntry = serde_json::from_value(json!({
        "session_id":"deleted-session","question_id":"call-1",
        "asked_at":1795262400000_i64,"state":"open",
        "about":{"ticket":key},
        "questions":[{"header":"Builds","question":"Isolate?","multi_select":false,
            "options":[{"label":"Yes"},{"label":"No"}]}]
    }))
    .unwrap();
    ctx.store
        .update(|board, _| {
            Ok(questions::mirror(
                board,
                &entry,
                None,
                "2026-11-21T12:00:00Z",
            )?)
        })
        .await
        .unwrap();
    let ticket = call(&owner, "kanban::ticket::get", json!({"id":key})).await;
    let result = call(
        &owner,
        "kanban::question::answer",
        json!({"ticket_id":key,"comment_id":ticket["comments"][0]["id"],
            "answers":[{"header":"Builds","choice":"Yes"}],"user":"Pat"}),
    )
    .await;
    assert_eq!(result, json!({"outcome":"not_delivered"}));
    let ticket = call(&owner, "kanban::ticket::get", json!({"id":key})).await;
    assert_eq!(ticket["open_questions"], 0);
    assert_eq!(ticket["comments"][1]["answer"]["outcome"], "not_delivered");
    assert_eq!(
        ticket["comments"][1]["answer"]["answer_text"],
        "Builds: Yes"
    );
    assert_eq!(
        ticket["comments"][1]["answer"]["by"],
        json!({
            "channel":"kanban","user":"Pat"
        })
    );

    let race_key = create_ticket(&owner, "withdrawal won the race").await;
    let mut race = entry.clone();
    race.question.question_id = "call-2".into();
    race.question.about.as_mut().unwrap().ticket = Some(race_key.clone());
    ctx.store
        .update(|board, _| {
            questions::mirror(board, &race, None, "2026-11-21T12:01:00Z")?;
            race.state = questions::AskState::Withdrawn;
            race.outcome = Some(questions::AnswerOutcome::Withdrawn);
            race.settled_at = Some(1795262460000_i64);
            Ok(questions::mirror(
                board,
                &race,
                None,
                "2026-11-21T12:02:00Z",
            )?)
        })
        .await
        .unwrap();
    let before = call(&owner, "kanban::ticket::get", json!({"id":race_key})).await;
    let result = call(
        &owner,
        "kanban::question::answer",
        json!({"ticket_id":race_key,"comment_id":before["comments"][0]["id"],
            "answers":[{"header":"Builds","choice":"No"}],"user":"Pat"}),
    )
    .await;
    assert_eq!(result, json!({"outcome":"withdrawn"}));
    let after = call(&owner, "kanban::ticket::get", json!({"id":race_key})).await;
    assert_eq!(after["comments"], before["comments"]);
    harness.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test]
async fn dispatch_keeps_questions_in_progress_and_parks_stops_on_events_and_at_boot() {
    use iii_kanban::dispatch;
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-dispatch").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    let statuses = Arc::new(Mutex::new(serde_json::Map::new()));
    let replies = statuses.clone();
    owner.register_function(
        "harness::status",
        RegisterFunction::new(move |request: Value| {
            Ok::<_, Error>(replies.lock().unwrap()[request["session_id"].as_str().unwrap()].clone())
        }),
    );
    let mut claims = Vec::new();
    for title in ["event question", "boot question", "boot stop"] {
        let key = create_ticket(&owner, title).await;
        call(
            &owner,
            "kanban::ticket::update",
            json!({"id":key,"status":"in_progress","actor":dispatch::ACTOR,
                "pills":[{"icon":"loader","text":"starting"}]}),
        )
        .await;
        let board = ctx.store.read().await.unwrap();
        let seq =
            dispatch::claim_seq(iii_kanban::board::find_ticket(&board, &key).unwrap()).unwrap();
        let session = dispatch::session_id(&key, seq);
        statuses.lock().unwrap().insert(
            session.clone(),
            json!({"status":"completed","observing":false,"expects_wake":false,
                "open_asks":if title == "boot stop" { 0 } else { 1 }}),
        );
        claims.push((key, session));
    }
    dispatch::register(&ctx);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (event_key, event_session) = &claims[0];
    call(
        &owner,
        dispatch::ON_TURN_COMPLETED_FN,
        json!({"input":{"session_id":event_session,"terminal":true,
            "status":"completed","open_asks":1}}),
    )
    .await;
    assert_eq!(
        call(&owner, "kanban::ticket::get", json!({"id":event_key})).await["status"],
        "in_progress"
    );

    ctx.config.write().unwrap().dispatch = dispatch::normalize(Some(&json!([
        {"assignee":"deepwork","model":"test/model",
            "projects":[{"project":"Tests","root":"/repo"}]}
    ])));
    dispatch::spawn_sweep(ctx.clone());
    let (boot_key, _) = &claims[1];
    let (stopped_key, _) = &claims[2];
    let mut swept = false;
    for _ in 0..100 {
        let board = ctx.store.read().await.unwrap();
        let waiting = iii_kanban::board::find_ticket(&board, boot_key).unwrap();
        let stopped = iii_kanban::board::find_ticket(&board, stopped_key).unwrap();
        if waiting.pills.is_empty() && stopped.status == "backlog" {
            assert_eq!(waiting.status, "in_progress");
            assert_eq!(stopped.pills, vec![dispatch::unfinished_pill()]);
            assert!(stopped.labels.iter().any(|label| label == "unfinished"));
            swept = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        swept,
        "boot sweep did not preserve the question and park the stop"
    );
    call(
        &owner,
        dispatch::ON_TURN_COMPLETED_FN,
        json!({"input":{"session_id":event_session,"terminal":true,
            "status":"failed","open_asks":0}}),
    )
    .await;
    let stopped = call(&owner, "kanban::ticket::get", json!({"id":event_key})).await;
    assert_eq!(stopped["status"], "backlog");
    assert_eq!(stopped["pills"], json!([dispatch::unfinished_pill()]));
    assert!(
        stopped["comments"][0]["body"]
            .as_str()
            .unwrap()
            .contains("Unfinished")
    );
    owner.shutdown_async().await;
}

/// chat-ux #17 over the engine: `kanban::ticket::lookup` confirms keys in any
/// case and refuses more than 100 as `invalid_request`; `kanban::sessions::links`
/// declares `session_ids` in its request schema (the apps' probe) and refuses
/// more than 50.
#[tokio::test]
async fn lookup_and_session_ids_over_the_engine() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-lookup-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-lookup-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let key = create_ticket(&consumer, "Warehouse retry policy").await;

    let found = call(
        &consumer,
        "kanban::ticket::lookup",
        json!({ "keys": [key.to_lowercase(), "KAN-999"] }),
    )
    .await;
    assert_eq!(found["tickets"][0]["key"], key.as_str());
    assert_eq!(found["tickets"][0]["status_label"], "Backlog");
    assert_eq!(found["missing"], json!(["KAN-999"]));

    let keys: Vec<String> = (1..=101).map(|n| format!("KAN-{n}")).collect();
    let refused = consumer
        .call(CallRequest {
            function_id: "kanban::ticket::lookup".to_string(),
            payload: json!({ "keys": keys }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap_err();
    match refused {
        Error::Remote { code, .. } => assert_eq!(code, "invalid_request"),
        other => panic!("expected a remote error, got {other}"),
    }

    let info = call(
        &consumer,
        "engine::functions::info",
        json!({ "function_ids": ["kanban::sessions::links"] }),
    )
    .await;
    assert!(
        info.to_string().contains("\"session_ids\""),
        "session_ids is declared: {info}"
    );
    let links = call(
        &consumer,
        "kanban::sessions::links",
        json!({ "session_ids": ["chat-1", "chat-1-sub"] }),
    )
    .await;
    assert_eq!(links, json!({ "links": [], "count": 0 }));
    let sessions: Vec<String> = (0..51).map(|n| format!("s{n}")).collect();
    let refused = consumer
        .call(CallRequest {
            function_id: "kanban::sessions::links".to_string(),
            payload: json!({ "session_ids": sessions }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap_err();
    match refused {
        Error::Remote { code, .. } => assert_eq!(code, "invalid_request"),
        other => panic!("expected a remote error, got {other}"),
    }

    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

/// Claude Code and Codex call with the `iii` command: nothing of their turn
/// comes with the call, so they say their conversation in it.
#[tokio::test]
async fn an_agent_outside_iii_says_its_conversation() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(consumer) = connect("kanban-e2e-outside-consumer").await else {
        return;
    };
    for event in ["session::on-status-changed", "harness::on-turn-completed"] {
        recorder(&consumer, event);
    }
    let Some(owner) = connect("kanban-e2e-outside-owner").await else {
        consumer.shutdown_async().await;
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    iii_kanban::working::register(&ctx);
    booted(&consumer).await;
    let refused = |function_id: &'static str, payload: Value| {
        let consumer = consumer.clone();
        async move {
            let request = CallRequest {
                function_id: function_id.to_string(),
                payload,
                action: None,
                timeout_ms: Some(5_000),
            };
            match consumer.call(request).await {
                Err(Error::Remote { code, message, .. }) => format!("{code} {message}"),
                other => panic!("{function_id} was not refused: {other:?}"),
            }
        }
    };

    call(
        &consumer,
        "kanban::project::create",
        json!({ "name": "Webhooks v2" }),
    )
    .await;
    // Every function of the ticket loop takes it.
    let at_work = |mut payload: Value| {
        payload["session_id"] = json!("claude-1");
        payload
    };
    let agent = "backend-engineer";
    call(
        &consumer,
        "kanban::milestone::create",
        at_work(json!({ "project": "Webhooks v2", "name": "Signed payloads" })),
    )
    .await;
    let ticket = at_work(
        json!({ "title": "Sign", "criteria": ["Refuses a wrong signature"], "milestones": ["Signed payloads"], "actor": agent }),
    );
    let key = call(&consumer, "kanban::ticket::create", ticket).await["key"].clone();
    for (function_id, payload) in [
        (
            "kanban::ticket::update",
            json!({ "id": key, "priority": "high", "actor": agent }),
        ),
        (
            "kanban::ticket::move",
            json!({ "id": key, "status": "in_progress", "actor": agent }),
        ),
        (
            "kanban::ticket::criterion",
            json!({ "id": key, "criterion": "Refuses a wrong signature", "met": true, "proof": "9 tests", "actor": agent }),
        ),
        (
            "kanban::comment::create",
            json!({ "ticket_id": key, "body": "Signed.", "author": agent }),
        ),
        (
            "kanban::ticket::plan",
            json!({ "id": key, "doing": "Running the tests", "actor": agent }),
        ),
        (
            "kanban::question::record",
            json!({ "ticket_id": key, "questions": [{ "header": "Hash", "question": "Which?" }], "answer_text": "SHA-256", "recorded_by": agent }),
        ),
        (
            "kanban::milestone::update",
            json!({ "milestone": "Signed payloads", "project": "Webhooks v2", "target_at": "2027-01-20" }),
        ),
    ] {
        call(&consumer, function_id, at_work(payload)).await;
    }
    let ticket = call(&consumer, "kanban::ticket::get", json!({ "id": key })).await;
    let activity = ticket["activity"].as_array().unwrap();
    assert!(activity.len() >= 6, "{activity:?}");
    for entry in activity {
        assert_eq!(entry["session_id"], "claude-1", "{entry}");
    }
    let asked = ticket["comments"].as_array().unwrap();
    assert!(
        asked
            .iter()
            .any(|comment| comment["question"]["session_id"] == "claude-1")
    );
    let links = call(
        &consumer,
        "kanban::sessions::links",
        json!({ "session_id": "claude-1" }),
    )
    .await;
    assert_eq!(
        (&links["count"], &links["links"][0]["ticket_key"]),
        (&json!(1), &key)
    );

    // Linked, and not at work: nobody said that it runs. Then the harness does.
    assert_eq!(ticket["working"], Value::Null);
    let ms = chrono::Utc::now().timestamp_millis();
    let begins = json!({ "session_id": "claude-1", "previous_status": "idle", "status": "working", "timestamp": ms });
    call(&consumer, "session::on-status-changed", begins).await;
    let mut working = Value::Null;
    for _ in 0..50 {
        working =
            call(&consumer, "kanban::ticket::get", json!({ "id": key })).await["working"].clone();
        if !working.is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(
        (
            &working["session_id"],
            &working["who"],
            &working["doing"],
            &working["since"]
        ),
        (
            &json!("claude-1"),
            &json!(agent),
            &json!("Running the tests"),
            &json!(ms)
        )
    );

    // What is a person's is refused to whoever says a conversation, and not to who says none.
    let step =
        json!({ "milestone": "Signed payloads", "project": "Webhooks v2", "move_open_to": null });
    for function_id in [
        "kanban::milestone::complete",
        "kanban::milestone::reopen",
        "kanban::milestone::delete",
    ] {
        let error = refused(function_id, at_work(step.clone())).await;
        assert!(error.contains("MILESTONE_PERSON_ONLY"), "{error}");
    }
    let agents = at_work(json!({ "project": "Webhooks v2", "agents": 3, "dry_run": true }));
    let error = refused("kanban::project::agents", agents).await;
    assert!(error.contains("PROJECT_PERSON_ONLY"), "{error}");
    let quoted = json!({ "id": key, "doing": "x", "session_id": "$III_SESSION_ID" });
    let error = refused("kanban::ticket::plan", quoted).await;
    assert!(
        error.starts_with("invalid_request") && error.contains("printenv"),
        "{error}"
    );
    let done = call(&consumer, "kanban::milestone::complete", step).await;
    assert_eq!(done["milestone"]["state"], "completed");

    owner.shutdown_async().await;
    consumer.shutdown_async().await;
}

/// The sessions come from the session-manager and the harness, which the
/// consumer stands in for: the ones that run when the worker boots, then one
/// that begins, one that goes on, one that ends.
#[tokio::test]
async fn who_works_follows_the_sessions() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(consumer) = connect("kanban-e2e-working-consumer").await else {
        return;
    };
    let now = chrono::Utc::now();
    let ms = now.timestamp_millis();
    consumer.register_function(
        "session::list",
        RegisterFunction::new(move |_: Value| {
            let session = |id: &str| json!({ "session_id": id, "status": "working", "updated_at": ms - 60_000 });
            Ok::<_, Error>(json!({ "sessions": [session("demo-node-sdk"), session("demo-time-zone"), session("elsewhere")], "next_cursor": null }))
        }),
    );
    // The harness knows better: this one stopped, and nobody wrote it down.
    consumer.register_function(
        "harness::status",
        RegisterFunction::new(|input: Value| {
            let status = match input["session_id"].as_str() {
                Some("demo-time-zone") => "completed",
                _ => "running",
            };
            Ok::<_, Error>(json!({ "status": status }))
        }),
    );
    for event in ["session::on-status-changed", "harness::on-turn-completed"] {
        recorder(&consumer, event);
    }
    let Some(owner) = connect("kanban-e2e-working-owner").await else {
        consumer.shutdown_async().await;
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let board = world::boards::board(now);
    world::boards::write(&board, &folder.path().join("data"));
    let ctx = boot_owner(&owner, folder.path());
    iii_kanban::working::register(&ctx);
    iii_kanban::working::spawn_reads(ctx.clone());
    booted(&consumer).await;

    let working = |wanted: &'static [&'static str]| {
        let consumer = consumer.clone();
        async move {
            let mut keys = Vec::new();
            for _ in 0..50 {
                let answer = call(&consumer, "kanban::overview::get", json!({})).await;
                keys = answer["working"].as_array().unwrap().clone();
                keys = keys.iter().map(|w| w["ticket"]["key"].clone()).collect();
                if keys == wanted {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            panic!("expected {wanted:?} at work, got {keys:?}");
        }
    };
    working(&["KAN-64"]).await;

    let told = recorder(&consumer, "e2e::working");
    let elsewhere = recorder(&consumer, "e2e::working-elsewhere");
    let of = |project: &str| json!({ "project_id": project, "events": ["working.updated"] });
    let handles = [
        consumer.observe(
            Source::function(ON_CHANGE_FN).args(of("Webhooks v2")),
            "e2e::working",
        ),
        consumer.observe(
            Source::function(ON_CHANGE_FN).args(of("Docs site")),
            "e2e::working-elsewhere",
        ),
    ];
    for handle in &handles {
        settled(handle).await.expect("an on-change observer");
    }
    let status = |id: &str, from: &str, to: &str, at: i64| json!({ "session_id": id, "previous_status": from, "status": to, "timestamp": at });
    let changed = "session::on-status-changed";
    call(
        &consumer,
        changed,
        status("demo-attack-endpoint", "idle", "working", ms),
    )
    .await;
    working(&["KAN-64", "KAN-70"]).await;
    arrived(&[("working.updated", &told)]).await;
    let event = taken(&told)[0].clone();
    assert_eq!(event["event"], "working.updated");
    assert_eq!(event["project_ids"], json!(["webhooks"]));
    assert!(event.get("projects").is_none(), "{event}");

    let ticket = call(&consumer, "kanban::ticket::get", json!({ "id": "KAN-70" })).await;
    assert_eq!(ticket["working"]["doing"], "Trying 40 broken payloads");
    assert_eq!(ticket["working"]["since"], ms);

    // A step of the same turn begins nothing; an end that is older than the start ends nothing.
    call(
        &consumer,
        changed,
        status("demo-attack-endpoint", "working", "working", ms + 5),
    )
    .await;
    call(
        &consumer,
        changed,
        status("demo-attack-endpoint", "working", "done", ms - 5),
    )
    .await;
    let ended = |id: &str, terminal: bool| json!({ "session_id": id, "turn_id": "t", "status": "completed", "terminal": terminal, "timestamp": ms + 10 });
    call(
        &consumer,
        "harness::on-turn-completed",
        ended("demo-attack-endpoint", false),
    )
    .await;
    call(
        &consumer,
        "harness::on-turn-completed",
        ended("demo-node-sdk", true),
    )
    .await;
    working(&["KAN-70"]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let ticket = call(&consumer, "kanban::ticket::get", json!({ "id": "KAN-70" })).await;
    assert_eq!(ticket["working"]["since"], ms);
    assert_eq!(
        taken(&told).len(),
        2,
        "one for each change: {:?}",
        taken(&told)
    );

    // What it decided by itself is a write too: it is on that ticket now.
    let decided = json!({
        "ticket_id": "KAN-71", "session_id": "demo-attack-endpoint", "recorded_by": "qa",
        "questions": [{ "header": "Hash", "question": "Which?" }], "answer_text": "SHA-256",
    });
    call(&consumer, "kanban::question::record", decided).await;
    working(&["KAN-71"]).await;
    for _ in 0..50 {
        if taken(&told).len() > 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(taken(&told).len(), 3, "{:?}", taken(&told));
    assert!(taken(&elsewhere).is_empty());

    for handle in &handles {
        let _ = handle.dispose().await;
    }
    owner.shutdown_async().await;
    consumer.shutdown_async().await;
}

/// A new number of agents over the engine and its configuration worker: the
/// day the trial says is the day after the yes, a number changed by hand counts
/// too, and a board that can't be written stops neither.
#[tokio::test]
async fn a_new_number_of_agents_keeps_the_day_its_trial_said() {
    use iii_kanban::configuration;
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-agents").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    configuration::register(&ctx, None).await.unwrap();
    booted(&owner).await;
    let stored = |agents: u32| {
        let mut config = ctx.config.read().unwrap().to_json();
        config["data_path"] = json!(folder.path().join("data"));
        config["dispatch"] = json!([{ "assignee": "nobody", "model": "test/model",
            "projects": [{ "project": "Webhooks v2", "root": "/repo", "max_running": agents }] }]);
        json!({ "id": configuration::config_id(), "value": config })
    };
    call(&owner, "configuration::set", stored(4)).await;
    let _reload = configuration::observe_reload(&ctx);
    _reload.run().await;

    let project = json!({ "name": "Webhooks v2" });
    call(&owner, "kanban::project::create", project).await;
    let step =
        json!({ "name": "Signed payloads", "project": "Webhooks v2", "target_at": "2099-12-31" });
    call(&owner, "kanban::milestone::create", step).await;
    for number in 0..12 {
        let status = if number < 2 { "done" } else { "todo" };
        let ticket = json!({ "title": format!("Ticket {number}"), "status": status,
            "project": "Webhooks v2", "milestones": ["Signed payloads"] });
        call(&owner, "kanban::ticket::create", ticket).await;
    }
    let row = async |agents: Option<u32>| {
        let input = json!({ "project": "Webhooks v2", "agents": agents });
        let answer = call(&owner, "kanban::overview::get", input).await;
        answer["projects"][0].clone()
    };
    let limits = async |wanted: u32| {
        for _ in 0..100 {
            if row(None).await["agents"]["limit"] == wanted {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{wanted} agents were not in force within 5 s");
    };
    let agents = async |agents: u32| {
        let input = json!({ "project": "Webhooks v2", "agents": agents });
        call(&owner, "kanban::project::agents", input).await
    };
    let kept = async || {
        let board = ctx.store.read().await.unwrap();
        let project = board.projects.values().next().unwrap().clone();
        let changes = project.agents_changes.iter();
        changes
            .map(|change| (change.from, change.to))
            .collect::<Vec<_>>()
    };

    // Try, confirm, read.
    let before = row(None).await;
    let trial = row(Some(8)).await;
    assert_ne!(trial["lands"], before["lands"]);
    assert_eq!(agents(8).await["to"], 8);
    let after = row(None).await;
    assert_eq!(after["agents"]["limit"], 8);
    assert_eq!(after["lands"], trial["lands"]);
    assert_eq!(after["state"], trial["state"]);
    assert_eq!(after["pace"], before["pace"]);
    // The configuration's own event comes after it, and is no other change.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(agents(8).await["from"], 8);
    assert_eq!(kept().await, [(4, 8)]);

    // By hand.
    let trial = row(Some(2)).await;
    call(&owner, "configuration::set", stored(2)).await;
    limits(2).await;
    assert_eq!(row(None).await["lands"], trial["lands"]);
    assert_eq!(kept().await, [(4, 8), (8, 2)]);

    // The board can't be written, whoever runs this: it is of version 3 and a
    // folder has the name its copy goes through. The number changes, and the
    // day goes by the pace alone. The next change is right again.
    let file = folder.path().join("data").join("board.json");
    let older =
        std::fs::read_to_string(&file)
            .unwrap()
            .replacen("\"version\": 4", "\"version\": 3", 1);
    std::fs::write(&file, &older).unwrap();
    let in_the_way = file.with_file_name("board.v3.json.tmp");
    std::fs::create_dir(&in_the_way).unwrap();
    assert_eq!(agents(6).await["to"], 6);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), older);
    let measured = row(None).await;
    assert_eq!(measured["agents"]["limit"], 6);
    assert_eq!(measured["lands"], before["lands"]);
    std::fs::remove_dir(&in_the_way).unwrap();
    let trial = row(Some(3)).await;
    agents(3).await;
    assert_eq!(row(None).await["lands"], trial["lands"]);
    assert_eq!(kept().await, [(4, 8), (8, 2), (6, 3)]);
    owner.shutdown_async().await;
}

/// The project of a conversation, from the first ticket it writes on to the last one done, and who is told when it is
/// another. The conversation is one outside iii: it says who it is in `session_id`.
#[tokio::test]
async fn a_conversations_project_is_known_from_what_it_writes() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-project-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    boot_owner(&owner, folder.path());
    let Some(consumer) = connect("kanban-e2e-project-consumer").await else {
        owner.shutdown_async().await;
        return;
    };
    booted(&consumer).await;
    let told = recorder(&consumer, "e2e::project-changed");
    let source = Source::function(session_project::ON_PROJECT_CHANGED_FN);
    settled(&consumer.observe(source, "e2e::project-changed"))
        .await
        .expect("an observer of the conversations' projects");
    let project_of = async |session: &str| {
        let asked = json!({ "session_id": session });
        call(&consumer, session_project::PROJECT_FN, asked).await
    };
    // Who is told, once what was written is settled.
    let sessions = async || {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let calls = std::mem::take(&mut *told.lock().unwrap());
        let of = |call: &Value| {
            let session = call["output"]["session_id"].as_str();
            session.unwrap_or_else(|| panic!("{call}")).to_string()
        };
        calls.iter().map(of).collect::<Vec<_>>()
    };

    assert_eq!(project_of("s-1").await, Value::Null);
    assert_eq!(project_of("s-2").await, Value::Null);
    call(
        &consumer,
        "kanban::project::create",
        json!({ "name": "Checkout" }),
    )
    .await;
    let write = async |function: &str, session: Option<&str>, mut payload: Value| {
        if let Some(session) = session {
            payload["session_id"] = json!(session);
        }
        call(&consumer, function, payload).await["key"].clone()
    };
    let new = |title: &str| json!({ "title": title, "project": "Checkout" });
    let first = write("kanban::ticket::create", Some("s-1"), new("Gift cards")).await;
    write("kanban::ticket::create", None, new("Receipts")).await;
    assert_eq!(sessions().await, ["s-1"], "nobody else's");
    let answer = project_of("s-1").await;
    assert_eq!(answer["line"], "Checkout, 0 of 2", "{answer}");
    assert_eq!(answer["params"]["project"]["ticket"], Value::Null);

    // Another conversation on the same project: both are told.
    let begun = json!({ "id": first, "status": "in_progress" });
    write("kanban::ticket::move", Some("s-2"), begun).await;
    let mut both = sessions().await;
    both.sort();
    assert_eq!(both, ["s-1", "s-2"]);
    write(
        "kanban::ticket::move",
        Some("s-1"),
        json!({ "id": first, "status": "done" }),
    )
    .await;
    let answer = project_of("s-1").await;
    assert_eq!(
        answer["pip"],
        json!({ "done": 1, "all": 2, "text": "1 of 2 tickets are done" })
    );
    assert_eq!(answer["params"]["project"]["ticket"]["stage"], "done");
    sessions().await;
    // A ticket in no project changes nothing of theirs.
    create_ticket(&consumer, "Elsewhere").await;
    assert_eq!(sessions().await, [""; 0]);

    // What takes the caller's own conversation says so, and nothing else does.
    let registered = call(
        &consumer,
        "engine::functions::list",
        json!({ "include_internal": true }),
    )
    .await;
    let functions = registered["functions"].as_array().unwrap();
    let mut marked = Vec::new();
    for id in functions::FUNCTION_IDS {
        let info = functions.iter().find(|f| f["function_id"] == id);
        let info = info.unwrap_or_else(|| panic!("{id} isn't listed"));
        if info["metadata"][session_links::FIELD] == "session_id" {
            marked.push(id);
        }
    }
    marked.sort();
    assert_eq!(marked, functions::SAYING);
    consumer.shutdown_async().await;
    owner.shutdown_async().await;
}

/// The turn of a change, and that its conversation is known, are the harness's to say: a call of an agent has no word
/// for either, by `iii_call` (the harness calls for it, its payload is the agent's) or by `iii call` in its shell.
#[tokio::test]
async fn no_word_of_an_agent_is_its_turn() {
    let _slot = ENGINE_SLOT.lock().await;
    let Some(owner) = connect("kanban-e2e-turn-owner").await else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let ctx = boot_owner(&owner, folder.path());
    let Some(harness) = connect("kanban-e2e-turn-harness").await else {
        owner.shutdown_async().await;
        return;
    };
    booted(&harness).await;
    // All that it could write of another's turn.
    let forged = "iii.session.id=s-other,iii.message.id=t-other";
    let words = |title: &str| {
        let mark = json!({ "__harness_session": "s-other" });
        json!({
            "title": title, "session_id": "s-other", "turn_id": "t-other", "session_known": true,
            "__harness_session": "s-other", "iii.message.id": "t-other", "metadata": mark, "baggage": forged,
        })
    };
    let entry = async |title: &str| {
        let board = ctx.store.read().await.unwrap();
        let ticket = board.tickets.values().find(|ticket| ticket.title == title);
        let entry = ticket.unwrap_or_else(|| panic!("{title}")).activity[0].clone();
        (entry.session_id, entry.turn_id, entry.session_known)
    };

    let turn = [
        (session_links::SESSION_KEY, "s-mine"),
        (session_links::TURN_KEY, "t-mine"),
    ];
    let by_harness = call(&harness, "kanban::ticket::create", words("By iii_call"));
    iii_helpers::observability::run_with_baggage(&turn, by_harness).await;
    let mine = (Some("s-mine".into()), Some("t-mine".into()), true);
    assert_eq!(entry("By iii_call").await, mine);

    let Ok(iii) = std::env::var("III_ENGINE_BIN") else {
        eprintln!("[skip] the shell's part: III_ENGINE_BIN, the iii command, is not set");
        return;
    };
    let mut shell = std::process::Command::new(iii);
    shell
        .args(["call", "kanban::ticket::create", "--engine"])
        .arg(ws_url().unwrap())
        .args(["--json", &words("By iii call").to_string()])
        .envs([("BAGGAGE", forged), ("OTEL_BAGGAGE", forged)])
        .env(
            "III_CALL_DEFAULTS",
            json!({ "default": { "kanban::ticket::create": words("Default") } }).to_string(),
        );
    let said = tokio::task::spawn_blocking(move || shell.output());
    let said = said.await.unwrap().unwrap();
    assert!(said.status.success(), "{said:?}");
    assert_eq!(
        entry("By iii call").await,
        (Some("s-other".into()), None, false),
        "the caller's word"
    );
}

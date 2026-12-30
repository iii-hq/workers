//! Which functions say that a person must allow each call an agent makes
//! (`metadata.needs_human`), read from the registrations the engine receives.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use iii_sdk::{CallRequest, InitOptions, register_worker};
use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::deps::Deps;
use tokio::sync::RwLock;

const NEEDS_HUMAN: &[&str] = &[
    "slack::assistant::set-status",
    "slack::assistant::set-suggested-prompts",
    "slack::assistant::set-title",
    "slack::bookmarks::add",
    "slack::chat::delete",
    "slack::chat::post-ephemeral",
    "slack::chat::post-message",
    "slack::chat::schedule-message",
    "slack::chat::update",
    "slack::conversations::archive",
    "slack::conversations::create",
    "slack::conversations::invite",
    "slack::conversations::join",
    "slack::conversations::open",
    "slack::conversations::set-purpose",
    "slack::conversations::set-topic",
    "slack::events",
    "slack::files::upload",
    "slack::interactions",
    "slack::pins::add",
    "slack::reactions::add",
    "slack::reactions::remove",
    "slack::views::open",
    "slack::views::publish",
    "slack::views::push",
    "slack::views::update",
];

const NEEDS_NO_HUMAN: &[&str] = &[
    "slack::auth::test",
    "slack::chat::get-permalink",
    "slack::config-status",
    "slack::conversations::history",
    "slack::conversations::info",
    "slack::conversations::list",
    "slack::conversations::members",
    "slack::conversations::replies",
    "slack::files::download",
    "slack::files::info",
    "slack::files::list",
    "slack::pins::list",
    "slack::reactions::get",
    "slack::search::messages",
    "slack::users::conversations",
    "slack::users::info",
    "slack::users::list",
    "slack::users::lookup-by-email",
    "slack::users::profile-get",
];

/// Nobody decided these yet, or the worker only calls them itself.
const UNDECIDED: &[&str] = &[
    "slack::call",
    "slack::files::read",
    "slack::notify",
    "slack::on-message-added",
    "slack::on-message-updated",
    "slack::on-pending-created",
    "slack::on-pending-resolved",
    "slack::on-turn-completed",
    "slack::on-turn-started",
    "slack::usage",
];

#[tokio::test]
async fn every_function_carries_exactly_its_mark() {
    let registered: Arc<Mutex<BTreeMap<String, Value>>> = Arc::default();
    let log = registered.clone();
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        Some("registerfunction") => {
            log.lock().unwrap().insert(
                message["id"].as_str().unwrap().to_string(),
                message["metadata"]["needs_human"].clone(),
            );
            Vec::new()
        }
        Some("invokefunction") => vec![json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"],
            "function_id": message["function_id"], "result": null })],
        _ => Vec::new(),
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let config = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
    slack::functions::register_all(&iii, &Arc::new(Deps::new(iii.clone(), config)));
    // Sent after the registrations, so its answer means all of them arrived.
    iii.call(CallRequest {
        function_id: "test::registered".into(),
        payload: Value::Null,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
    .unwrap();

    let expected: BTreeMap<String, Value> = [
        (NEEDS_HUMAN, json!(true)),
        (NEEDS_NO_HUMAN, json!(false)),
        (UNDECIDED, Value::Null),
    ]
    .into_iter()
    .flat_map(|(ids, mark)| ids.iter().map(move |id| (id.to_string(), mark.clone())))
    .collect();
    assert_eq!(*registered.lock().unwrap(), expected);
    iii.shutdown_async().await;
}

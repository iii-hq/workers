//! Typed functions invoked the way the engine invokes them: a fake engine hands
//! a registered function its JSON payload, and a local stand-in for Slack shows
//! what reached Slack and with which token.

#[allow(dead_code)]
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc};
use tokio::time::timeout;

use slack::WorkerConfig;
use slack::deps::Deps;
use support::standin::{self, Response, fetch};

/// Register `slack::chat::*` on a worker connected to a fake engine, invoke
/// `function_id` once with `payload`, and return the invocation's result.
async fn invoke(cfg: WorkerConfig, function_id: &'static str, payload: Value) -> Value {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut payload = Some(payload);
    let engine = fake_engine::start(move |message| match message["type"].as_str() {
        Some("registerfunction") if message["id"] == function_id => {
            let data = payload.take().expect("registered once");
            vec![json!({
                "type": "invokefunction",
                "invocation_id": "00000000-0000-0000-0000-000000000001",
                "function_id": function_id,
                "data": data,
            })]
        }
        Some("invocationresult") => {
            tx.send(message).unwrap();
            vec![]
        }
        _ => vec![],
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        fetch(Arc::default()),
    ));
    slack::functions::chat::register(&iii, &deps);
    let result = timeout(Duration::from_secs(5), rx.recv())
        .await
        .expect("the call answers")
        .unwrap();
    iii.shutdown_async().await;
    assert!(result.get("error").is_none(), "{result}");
    result["result"].clone()
}

async fn slack() -> standin::StandIn {
    standin::start(|_| Response::json(json!({ "ok": true, "ts": "1.2" }))).await
}

fn cfg(slack: &standin::StandIn) -> WorkerConfig {
    WorkerConfig {
        bot_token: "xoxb-bot".into(),
        user_token: Some("xoxp-person".into()),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    }
}

#[tokio::test]
async fn slacks_own_as_user_passes_through_and_the_bot_token_is_used() {
    let slack = slack().await;
    let result = invoke(
        cfg(&slack),
        "slack::chat::post-message",
        json!({ "channel": "C1", "text": "hi", "as_user": "true" }),
    )
    .await;
    assert_eq!(result["ok"], true, "{result}");
    let requests = slack.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/api/chat.postMessage");
    assert_eq!(requests[0].header("authorization"), Some("Bearer xoxb-bot"));
    // A write goes as JSON; Slack's own `as_user` is passed on untouched.
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(
        sent,
        json!({ "channel": "C1", "text": "hi", "as_user": "true" })
    );
}

#[tokio::test]
async fn use_user_token_sends_the_user_token_and_never_reaches_slack() {
    let slack = slack().await;
    let result = invoke(
        cfg(&slack),
        "slack::chat::post-message",
        json!({ "channel": "C1", "text": "hi", "use_user_token": true }),
    )
    .await;
    assert_eq!(result["ok"], true, "{result}");
    let requests = slack.requests();
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer xoxp-person")
    );
    let sent: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent, json!({ "channel": "C1", "text": "hi" }));
}

/// What an approval gate goes by: a function names its describer in its metadata,
/// and that one lies under the same prefix and only reads.
#[tokio::test]
async fn whoever_is_asked_about_has_a_describer_that_only_reads() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = fake_engine::start(move |message| {
        if message["type"] == "registerfunction" {
            let _ = tx.send((message["id"].clone(), message["metadata"].clone()));
        }
        vec![]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(WorkerConfig::default()))),
        fetch(Arc::default()),
    ));
    slack::functions::chat::register(&iii, &deps);
    slack::functions::reactions::register(&iii, &deps);
    let asked = [
        "slack::chat::post-message",
        "slack::reactions::add",
        "slack::reactions::remove",
    ];
    let mut all = std::collections::HashMap::new();
    let is_there = |all: &std::collections::HashMap<String, Value>, id: &str| {
        all.contains_key(id) && all.contains_key(&format!("{id}::describe"))
    };
    // They come in any order.
    while !asked.iter().all(|id| is_there(&all, id)) || !all.contains_key("slack::reactions::get") {
        let next = timeout(Duration::from_secs(5), rx.recv()).await;
        let (id, metadata) = next.expect("all are registered").unwrap();
        all.insert(id.as_str().unwrap().to_string(), metadata);
    }
    iii.shutdown_async().await;
    for id in asked {
        let describer = format!("{id}::describe");
        assert_eq!(all[id]["approval_describe"], json!(describer));
        assert_eq!(all[&describer]["read_only"], true, "{describer}");
    }
    assert!(all["slack::reactions::get"]["approval_describe"].is_null());
}

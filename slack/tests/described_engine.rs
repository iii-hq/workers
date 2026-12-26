//! A call that a person was asked about, through a real engine: the worker is its own
//! process, started with `--only-described`, and a caller goes by what the engine says
//! of its functions, as an approval gate does. Slack is a local stand-in. Without an
//! engine the test skips (`support/engine.rs`).

mod support;

use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::{IIIClient, register_worker};
use serde_json::{Value, json};
use tokio::time::sleep;

use slack::WorkerConfig;
use slack::functions::chat::POST_ID;
use support::engine::{Engine, call, engine_or_skip, named};
use support::standin::{self, Response, StandIn};

/// The worker's process, for as long as the test runs.
struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Slack with one channel, whose name a test can change.
async fn slack_with(channel: &Arc<Mutex<&'static str>>) -> StandIn {
    let channel = channel.clone();
    standin::start(move |request| {
        Response::json(match request.path.trim_start_matches("/api/") {
            "auth.test" => json!({ "ok": true, "team": "Acme", "team_id": "T1", "user": "ada",
                "user_id": "U0" }),
            "conversations.info" => json!({ "ok": true, "channel": { "id": "C1",
                "name": *channel.lock().unwrap(), "is_channel": true, "is_private": false } }),
            "chat.postMessage" => json!({ "ok": true, "ts": "1.9" }),
            _ => json!({ "ok": false, "error": "missing_scope" }),
        })
    })
    .await
}

/// The worker on `engine`, once the engine knows `POST_ID`, and what the engine says
/// of that function.
async fn worker_on(
    engine: &Engine,
    caller: &IIIClient,
    slack: &StandIn,
    more: &[&str],
) -> (Worker, Value) {
    let seed = json!({
        "id": "slack",
        "name": "Slack",
        "description": "Slack test config",
        "schema": WorkerConfig::json_schema(),
        "initial_value": { "user_token": "xoxp-ada", "api_base_url": format!("{}/api", slack.origin) },
    });
    let seeded = call(caller, "configuration::ensure", seed).await;
    seeded.expect("seed the configuration");
    let mut worker = Command::new(env!("CARGO_BIN_EXE_slack"));
    for token in [
        "SLACK_BOT_TOKEN",
        "SLACK_USER_TOKEN",
        "SLACK_APP_TOKEN",
        "SLACK_SIGNING_SECRET",
    ] {
        worker.env_remove(token);
    }
    let worker = worker
        .arg("--only-described")
        .args(more)
        .arg("--url")
        .arg(&engine.url)
        .env(slack::config::ALLOW_LOOPBACK_ENV, "1")
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the worker");
    let mut worker = Worker(worker);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let about = json!({ "function_id": POST_ID });
        if let Ok(info) = call(caller, "engine::functions::info", about).await {
            return (worker, info);
        }
        let ended = worker.0.try_wait().expect("the worker's state");
        assert!(ended.is_none(), "the worker ended: {ended:?}");
        assert!(Instant::now() < deadline, "the worker didn't register");
        sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_described_call_goes_out_once_and_not_after_a_change() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let channel = Arc::new(Mutex::new("general"));
    let standin = slack_with(&channel).await;
    let caller = register_worker(&engine.url, named("slack-test-caller"));
    let gate = register_worker(&engine.url, named(slack::said::GATE));
    let (_worker, info) = worker_on(&engine, &caller, &standin, &[]).await;
    let describer = info["metadata"]["approval_describe"].as_str();
    let describer = describer.expect("the function names its describer");

    let message = json!({ "channel": "C1", "text": "See you at eight" });
    let describe = || call(&gate, describer, json!({ "arguments": message }));
    let post = || call(&caller, POST_ID, message.clone());
    let sent = || -> Vec<Value> {
        let requests = standin.requests().into_iter();
        let posts = requests.filter(|request| request.path == "/api/chat.postMessage");
        posts
            .map(|request| serde_json::from_slice(&request.body).unwrap())
            .collect()
    };
    let not_described = |answer: Result<Value, _>| {
        let error: iii_sdk::errors::Error = answer.unwrap_err();
        let error = error.to_string();
        assert!(error.contains("not_described: nothing was sent"), "{error}");
    };

    not_described(post().await);
    let line = json!({
        "summary": r#"Slack: send a message to the channel "general", in the workspace "Acme", as "ada": "See you at eight""#,
        "account": "Acme",
    });
    // Anybody reads the line, and only the gate's counts.
    let read = call(&caller, describer, json!({ "arguments": message })).await;
    assert_eq!(read.unwrap(), line);
    not_described(post().await);
    assert_eq!(describe().await.unwrap(), line);
    assert!(sent().is_empty());
    assert_eq!(post().await.unwrap()["ts"], "1.9");
    assert_eq!(sent(), std::slice::from_ref(&message));
    not_described(post().await);

    assert_eq!(describe().await.unwrap(), line);
    *channel.lock().unwrap() = "everybody";
    let error = post().await.unwrap_err().to_string();
    assert!(error.contains("changed: nothing was sent"), "{error}");
    not_described(post().await);
    assert_eq!(sent().len(), 1);
    for client in [&caller, &gate] {
        client.shutdown_async().await;
    }
}

/// A gate may be called something else.
#[tokio::test]
async fn the_gate_is_who_the_start_names() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let standin = slack_with(&Arc::new(Mutex::new("general"))).await;
    let caller = register_worker(&engine.url, named("slack-test-caller"));
    let usual = register_worker(&engine.url, named(slack::said::GATE));
    let gate = register_worker(&engine.url, named("my-gate"));
    let more = ["--described-for", "my-gate"];
    let (_worker, info) = worker_on(&engine, &caller, &standin, &more).await;
    let describer = info["metadata"]["approval_describe"].as_str().unwrap();
    let message = json!({ "channel": "C1", "text": "See you at eight" });
    for (by, counts) in [(&usual, false), (&gate, true)] {
        let described = call(by, describer, json!({ "arguments": message })).await;
        described.unwrap();
        let answer = call(&caller, POST_ID, message.clone()).await;
        assert_eq!(answer.is_ok(), counts, "{answer:?}");
    }
    for client in [&caller, &usual, &gate] {
        client.shutdown_async().await;
    }
}

#![cfg(all(feature = "test-fixtures", unix))]
//! pi asks nobody by itself: wherever a request of it would show, its process
//! starts with an extension that asks.

mod support;

use serde_json::{Value, json};
use support::fake_agent::as_program;
use support::{Started, boot_with, fast_run};

const GATE: &str = "approval::get-settings";

/// pi's adapter in chats that are on `chat`, with this `auto_allow`.
async fn pi(script: Value, env: Value, chat: &str, level: Value) -> (tempfile::TempDir, Started) {
    let (dir, mut entry) = as_program("pi-acp");
    entry["name"] = json!("pi");
    entry["env"] = env;
    let s = boot_with(
        script,
        entry,
        json!({"auto_allow": level}),
        fast_run(),
        None,
    )
    .await;
    on(&s, chat);
    (dir, s)
}

fn on(s: &Started, chat: &str) {
    let settings = json!({"settings": {"mode": chat}, "source": "stored"});
    s.host.answer(GATE, settings);
}

async fn run(s: &Started, turn: &str) -> Value {
    s.turn("s1", turn, json!({})).await.unwrap();
    s.completed("s1", turn).await
}

/// The environment of each process the chat started.
fn started(s: &Started) -> Vec<Value> {
    let envs = s.agent.envs().into_iter();
    envs.filter(|env| env["III_SESSION_ID"] == "s1").collect()
}

#[tokio::test]
async fn pi_starts_with_the_extension_wherever_a_request_would_show() {
    for (chat, level, asks) in [
        ("manual", json!(null), true),
        ("auto", json!(null), true),
        ("full", json!(null), false),
        ("manual", json!(true), false),
        ("full", json!(false), true),
        ("full", json!("edits"), true),
    ] {
        let (_dir, s) = pi(json!({}), json!({}), chat, level.clone()).await;
        assert_eq!(run(&s, "t1").await["status"], "completed");
        let started = started(&s);
        assert_eq!(started.len(), 1);
        let env = &started[0];
        assert_eq!(env["III_PI_ASKS"].is_string(), asks, "{chat}, {level}");
        assert_eq!(env["PI_ACP_PI_COMMAND"].is_string(), asks);
        let described = s.host.invoke("acp-fake::harness::describe", json!({}));
        let follows = described.await.unwrap()["capabilities"]["mode_follows"].clone();
        assert_eq!(follows == true, level.is_null(), "{chat}, {level}");
    }
}

#[tokio::test]
async fn a_change_of_the_chats_mode_starts_pi_anew_with_its_own_command() {
    let env = json!({"PI_ACP_PI_COMMAND": "/opt/my pi"});
    let (_dir, s) = pi(json!({}), env, "manual", json!(null)).await;
    run(&s, "t1").await;
    on(&s, "auto");
    run(&s, "t2").await;
    on(&s, "full");
    run(&s, "t3").await;
    let started = started(&s);
    assert_eq!(started.len(), 2, "{started:?}");
    assert_eq!(started[0]["III_PI_COMMAND"], "/opt/my pi");
    assert_ne!(started[0]["PI_ACP_PI_COMMAND"], "/opt/my pi");
    assert_eq!(started[1]["PI_ACP_PI_COMMAND"], "/opt/my pi");
    // The files of the first are gone with it.
    let asks = started[0]["III_PI_ASKS"].as_str().unwrap();
    assert!(!std::path::Path::new(asks).exists());
}

#[tokio::test]
async fn a_chat_that_asks_sends_nothing_to_a_pi_without_the_extension() {
    let script = json!({"extension": false});
    let (_dir, s) = pi(script, json!({}), "manual", json!(null)).await;
    let completed = run(&s, "t1").await;
    assert_eq!(completed["status"], "failed");
    let why = completed["reason"].to_string();
    assert!(
        why.contains("pi can't ask before its tools run"),
        "{completed}"
    );
    assert!(!s.methods().contains(&"session/prompt".to_string()));
    on(&s, "full");
    assert_eq!(run(&s, "t2").await["status"], "completed");
}

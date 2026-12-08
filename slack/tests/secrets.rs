//! `secret://NAME` tokens against a local stand-in for Slack: the resolved value
//! is the bearer Slack sees, a rotation is used on the next call, and no error
//! carries a token.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::IIIClient;
use serde_json::json;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::clients::slack as client;
use slack::deps::Deps;
use slack::secrets::{Fetch, SecretError, SecretValue};
use support::standin::{self, Response};

type Answers = Arc<Mutex<HashMap<String, Result<String, SecretError>>>>;

/// A stand-in for `secrets::resolve`, answering from `answers`.
fn fetch(answers: Answers) -> Fetch {
    Arc::new(move |name: String| {
        let outcome = answers
            .lock()
            .unwrap()
            .get(&name)
            .cloned()
            .unwrap_or(Err(SecretError::NotFound));
        Box::pin(async move { outcome.map(SecretValue::new) })
    })
}

fn deps(cfg: WorkerConfig, answers: Answers) -> Deps {
    // Never connected: every engine call in these tests goes through `fetch`.
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    Deps::with_secret_fetch(iii, Arc::new(RwLock::new(Arc::new(cfg))), fetch(answers))
}

async fn slack_ok() -> standin::StandIn {
    standin::start(|_| Response::json(json!({ "ok": true, "user_id": "U1" }))).await
}

#[tokio::test]
async fn a_reference_sends_the_resolved_token_and_a_rotation_lands_on_the_next_call() {
    let slack = slack_ok().await;
    let answers: Answers = Arc::default();
    answers
        .lock()
        .unwrap()
        .insert("secret://SLACK_BOT".into(), Ok("xoxb-first".into()));
    let deps = deps(
        WorkerConfig {
            bot_token: "secret://SLACK_BOT".into(),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        answers.clone(),
    );

    client::call(&deps, "auth.test", json!({})).await.unwrap();

    // The secrets worker rotates the value and announces it.
    answers
        .lock()
        .unwrap()
        .insert("secret://SLACK_BOT".into(), Ok("xoxb-second".into()));
    deps.secrets.evict("secret://SLACK_BOT");
    client::call(&deps, "auth.test", json!({})).await.unwrap();

    let seen: Vec<_> = slack
        .requests()
        .iter()
        .map(|r| (r.path.clone(), r.header("authorization").map(str::to_owned)))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("/api/auth.test".into(), Some("Bearer xoxb-first".into())),
            ("/api/auth.test".into(), Some("Bearer xoxb-second".into())),
        ]
    );
}

#[tokio::test]
async fn a_literal_token_keeps_working() {
    let slack = slack_ok().await;
    let deps = deps(
        WorkerConfig {
            bot_token: "xoxb-literal".into(),
            user_token: Some("xoxp-literal".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    client::call(&deps, "auth.test", json!({})).await.unwrap();
    client::call_user(&deps, "search.messages", json!({ "query": "q" }))
        .await
        .unwrap();
    let auth: Vec<_> = slack
        .requests()
        .iter()
        .map(|r| r.header("authorization").unwrap().to_owned())
        .collect();
    assert_eq!(auth, ["Bearer xoxb-literal", "Bearer xoxp-literal"]);
}

#[tokio::test]
async fn an_unresolved_reference_fails_the_call_without_a_fallback_or_a_token() {
    let slack = slack_ok().await;
    let answers: Answers = Arc::default();
    answers
        .lock()
        .unwrap()
        .insert("env://SLACK_USER".into(), Err(SecretError::Forbidden));
    let deps = deps(
        WorkerConfig {
            bot_token: "xoxb-should-not-be-used".into(),
            user_token: Some("env://SLACK_USER".into()),
            app_token: Some("secret://xapp-pasted-token".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        answers,
    );

    let error = client::call_user(&deps, "search.messages", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("user_token: slack is not allowed to read env://SLACK_USER"),
        "{error}"
    );
    assert!(!error.contains("xox"), "{error}");
    assert!(slack.requests().is_empty(), "nothing reached Slack");

    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    let text = serde_json::to_string(&status).unwrap();
    assert!(text.contains("SLACK_USER"), "{text}");
    assert!(
        text.contains("app_token holds a malformed secret reference"),
        "{text}"
    );
    assert!(!text.contains("xapp-pasted-token"), "{text}");
    assert!(!text.contains("xoxb-should-not-be-used"), "{text}");
}

#[tokio::test]
async fn a_slack_error_names_the_method_and_code_only() {
    let slack =
        standin::start(|_| Response::json(json!({ "ok": false, "error": "invalid_auth" }))).await;
    let deps = deps(
        WorkerConfig {
            bot_token: "xoxb-secret-value".into(),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    let error = client::call(&deps, "auth.test", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("slack auth.test failed: invalid_auth"),
        "{error}"
    );
    assert!(!error.contains("xoxb-secret-value"), "{error}");
}

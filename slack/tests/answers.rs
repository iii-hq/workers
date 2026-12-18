//! What counts as Slack's answer: an HTTP failure is never a success whatever
//! its body says, and `config-status` checks the configuration it reports.

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::IIIClient;
use serde_json::json;
use tokio::net::TcpListener;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::clients::slack::{TokenKind, auth_test_in, call_with_token};
use slack::configuration::ConfigCell;
use slack::deps::Deps;
use slack::secrets::{Fetch, SecretError, SecretValue};
use support::standin::{self, Response};

#[tokio::test]
async fn a_failed_http_answer_that_says_ok_is_no_success() {
    let slack = standin::start(|_| Response {
        status: 503,
        ..Response::json(json!({ "ok": true, "user_id": "U1" }))
    })
    .await;
    let deps = standin::deps(WorkerConfig::default(), Default::default());
    let base = format!("{}/api", slack.origin);
    let err = call_with_token(&deps, &base, "auth.test", json!({}), "xoxb-x", 5_000)
        .await
        .expect_err("a 503 is not a success");
    assert!(err.to_string().contains("HTTP 503"), "{err}");
}

#[tokio::test]
async fn slack_own_failure_keeps_its_error_whatever_the_status() {
    let slack = standin::start(|_| Response {
        status: 429,
        ..Response::json(json!({ "ok": false, "error": "ratelimited" }))
    })
    .await;
    let deps = standin::deps(WorkerConfig::default(), Default::default());
    let base = format!("{}/api", slack.origin);
    let err = call_with_token(&deps, &base, "auth.test", json!({}), "xoxb-x", 5_000)
        .await
        .expect_err("ratelimited");
    assert!(err.to_string().contains("ratelimited"), "{err}");
}

#[tokio::test]
async fn the_status_check_uses_the_configuration_it_is_given() {
    let slack = standin::start(|r| {
        if r.header("authorization") == Some("Bearer xoxb-snapshot") {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        } else {
            Response::json(json!({ "ok": false, "error": "invalid_auth" }))
        }
    })
    .await;
    let root = format!("{}/api", slack.origin);
    // The live configuration has moved on to a user token only.
    let live = WorkerConfig {
        user_token: Some("xoxp-live".into()),
        api_base_url: root.clone(),
        ..WorkerConfig::default()
    };
    let snapshot = WorkerConfig {
        bot_token: "xoxb-snapshot".into(),
        api_base_url: root,
        ..WorkerConfig::default()
    };
    let deps = standin::deps(live, Default::default());
    let id = auth_test_in(&deps, &snapshot, None, TokenKind::Bot)
        .await
        .expect("the snapshot's bot token is checked");
    assert_eq!(id.user_id.as_deref(), Some("UBOT"));
}

#[tokio::test]
async fn config_status_reports_the_tokens_of_the_configuration_it_lists() {
    let slack = standin::start(|r| {
        if r.header("authorization") == Some("Bearer xoxb-listed") {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        } else {
            Response::json(json!({ "ok": false, "error": "invalid_auth" }))
        }
    })
    .await;
    let root = format!("{}/api", slack.origin);
    let listed = WorkerConfig {
        bot_token: "secret://SLACK_BOT".into(),
        api_base_url: root.clone(),
        ..WorkerConfig::default()
    };
    let later = WorkerConfig {
        user_token: Some("xoxp-later".into()),
        api_base_url: root,
        ..WorkerConfig::default()
    };
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(listed)));
    // A reload to a user token alone lands while the status resolves the listed
    // bot's secret: after config-status took its snapshot, before it checks.
    let reload: Arc<Mutex<Option<WorkerConfig>>> = Arc::new(Mutex::new(Some(later)));
    let fetch: Fetch = {
        let cell = cell.clone();
        Arc::new(move |name: String| {
            if let Some(next) = reload.lock().unwrap().take() {
                *cell.try_write().expect("nobody holds the config") = Arc::new(next);
            }
            let value = (name.trim_start_matches("secret://") == "SLACK_BOT")
                .then(|| "xoxb-listed".to_string());
            Box::pin(async move { value.map(SecretValue::new).ok_or(SecretError::NotFound) })
        })
    };
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Deps::with_secret_fetch(iii, cell, fetch);

    let status = slack::functions::admin::config_status(&deps)
        .await
        .expect("config-status answers");
    assert_eq!(status.configured_tokens, vec!["bot_token".to_string()]);
    let bot = status.bot.expect("the listed bot is checked");
    assert!(bot.ok, "the listed bot authenticates: {:?}", bot.error);
}

#[tokio::test]
async fn a_failed_http_answer_to_apps_connections_open_opens_no_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ws_url = format!("ws://{}/socket", listener.local_addr().unwrap());
    let opened = Arc::new(AtomicUsize::new(0));
    tokio::spawn({
        let opened = opened.clone();
        async move {
            while let Ok((stream, _)) = listener.accept().await {
                if tokio_tungstenite::accept_async(stream).await.is_ok() {
                    opened.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
    });
    let http = standin::start(move |r| {
        if r.path == "/api/apps.connections.open" {
            Response {
                status: 503,
                ..Response::json(json!({ "ok": true, "url": ws_url }))
            }
        } else {
            Response::json(json!({ "ok": true, "user_id": "UBOT" }))
        }
    })
    .await;
    let cfg = WorkerConfig {
        bot_token: "xoxb-a".into(),
        app_token: Some("xapp-a".into()),
        api_base_url: format!("{}/api", http.origin),
        ..WorkerConfig::default()
    };
    let cell: ConfigCell = Arc::new(RwLock::new(Arc::new(cfg)));
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let deps = Arc::new(Deps::with_secret_fetch(
        iii,
        cell,
        standin::fetch(Arc::default()),
    ));
    slack::ingress::apply(&deps).await;
    // The loop asks apps.connections.open at once and again after its backoff.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        http.requests()
            .iter()
            .any(|r| r.path == "/api/apps.connections.open"),
        "the loop asked for a connection"
    );
    assert_eq!(opened.load(Ordering::SeqCst), 0, "no socket from a 503");
    slack::ingress::shutdown(&deps).await;
}

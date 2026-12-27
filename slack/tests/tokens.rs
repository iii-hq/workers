//! Which token each call sends, against a local stand-in for Slack: the bot by
//! default, the user with `use_user_token`, and the user for everything when there is
//! no bot token.

mod support;

use std::sync::Arc;

use serde_json::json;

use slack::WorkerConfig;
use slack::clients::slack as client;
use support::standin::{self, Response, deps};

async fn slack() -> standin::StandIn {
    standin::start(|r| {
        let user = match r.header("authorization") {
            Some("Bearer xoxb-bot") => "UBOT",
            _ => "UPERSON",
        };
        Response::json(json!({ "ok": true, "team": "T", "team_id": "T1", "user_id": user }))
    })
    .await
}

fn route(use_user_token: bool) -> client::Route {
    client::Route {
        use_user_token,
        ..client::Route::default()
    }
}

fn bearers(slack: &standin::StandIn) -> Vec<String> {
    slack
        .requests()
        .iter()
        .map(|r| r.header("authorization").unwrap_or("").to_owned())
        .collect()
}

#[tokio::test]
async fn bot_by_default_user_when_asked() {
    let slack = slack().await;
    let deps = deps(
        WorkerConfig {
            bot_token: "xoxb-bot".into(),
            user_token: Some("xoxp-person".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    client::call_routed(
        &deps,
        "chat.postMessage",
        json!({ "channel": "C1" }),
        &route(false),
    )
    .await
    .unwrap();
    client::call_routed(
        &deps,
        "chat.postMessage",
        json!({ "channel": "C1" }),
        &route(true),
    )
    .await
    .unwrap();
    assert_eq!(bearers(&slack), ["Bearer xoxb-bot", "Bearer xoxp-person"]);
    let sent: serde_json::Value = serde_json::from_slice(&slack.requests()[1].body).unwrap();
    assert_eq!(sent, json!({ "channel": "C1" }));
}

#[tokio::test]
async fn a_user_token_alone_serves_every_call_and_reports_the_bridge_off() {
    let slack = slack().await;
    let deps = deps(
        WorkerConfig {
            user_token: Some("xoxp-person".into()),
            app_token: Some("xapp-1".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    client::call_routed(&deps, "conversations.list", json!({}), &route(false))
        .await
        .unwrap();
    assert_eq!(bearers(&slack), ["Bearer xoxp-person"]);

    // The bridge's own calls need the bot and say so.
    let error = client::call(&deps, "chat.startStream", json!({}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("bot_token is not configured"), "{error}");

    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    let status = serde_json::to_value(&status).unwrap();
    assert_eq!(status["ok"], true, "{status}");
    assert_eq!(
        status["configured_tokens"],
        json!(["user_token", "app_token"])
    );
    assert!(status.get("bot").is_none(), "{status}");
    assert_eq!(status["user"]["user_id"], "UPERSON");
    assert_eq!(status["bridge_enabled"], false);
    assert!(
        status["bridge_disabled_reason"]
            .as_str()
            .unwrap()
            .contains("needs a bot_token")
    );
    assert!(!status.to_string().contains("xoxp-person"));
}

#[tokio::test]
async fn config_status_reports_each_tokens_identity() {
    let slack = slack().await;
    let deps = deps(
        WorkerConfig {
            bot_token: "xoxb-bot".into(),
            user_token: Some("xoxp-person".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    let status = serde_json::to_value(&status).unwrap();
    assert_eq!(status["ok"], true);
    assert_eq!(status["bot"]["user_id"], "UBOT");
    assert_eq!(status["user"]["user_id"], "UPERSON");
    assert_eq!(status["bot_user_id"], "UBOT");
    assert_eq!(
        status["configured_tokens"],
        json!(["bot_token", "user_token"])
    );
}

#[tokio::test]
async fn without_a_bot_the_bridge_skips_quietly_and_notify_says_why() {
    let slack = slack().await;
    let deps = deps(
        WorkerConfig {
            user_token: Some("xoxp-person".into()),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Arc::default(),
    );
    // A stream left over from when there was a bot is dropped, without Slack.
    deps.runtime.streams.insert(
        "s1".into(),
        slack::deps::StreamState {
            channel: "C1".into(),
            thread_ts: "1.2".into(),
            ts: Some("3.4".into()),
            ..Default::default()
        },
    );
    let _ = deps.runtime.stream_lock("s1");
    assert!(slack::functions::bindings::bridge_off(&deps, "slack::on-turn-completed", "s1").await);
    assert!(deps.runtime.streams.get("s1").is_none());
    assert!(deps.runtime.stream_locks.get("s1").is_none());
    assert!(slack.requests().is_empty(), "no Slack call");

    let request = serde_json::from_value(json!({ "session_id": "s1", "text": "hi" })).unwrap();
    let error = slack::functions::notify::handle(&deps, request)
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("no bot token configured"), "{error}");
}

//! Several workspaces against local stand-ins for Slack: a call goes to the
//! workspace it names (its token, its API root), absent means the default, and
//! an unknown name lists the configured ones.

mod support;

use std::sync::Arc;

use serde_json::json;

use slack::WorkerConfig;
use slack::clients::slack::{self as client, Route};
use slack::workspaces::WorkspaceConfig;
use support::standin::{self, Answers, Response, deps};

async fn slack() -> standin::StandIn {
    standin::start(|r| {
        let user = match r.header("authorization").unwrap_or("") {
            "Bearer xoxb-default" => "UBOT",
            "Bearer xoxp-acme" => "UACME",
            _ => "UOTHER",
        };
        Response::json(json!({ "ok": true, "team_id": "T", "user_id": user }))
    })
    .await
}

fn in_ws(name: Option<&str>, use_user_token: bool) -> Route {
    Route {
        workspace: name.map(str::to_string),
        use_user_token,
    }
}

/// Top-level bot token as the default; `acme` with a user token from the
/// secrets worker on the same stand-in; `other` with a bot token on its own.
fn config(main: &standin::StandIn, other: &standin::StandIn) -> WorkerConfig {
    WorkerConfig {
        bot_token: "xoxb-default".into(),
        api_base_url: format!("{}/api", main.origin),
        workspaces: [
            (
                "acme".to_string(),
                WorkspaceConfig {
                    user_token: Some("secret://ACME_USER_TOKEN".into()),
                    ..WorkspaceConfig::default()
                },
            ),
            (
                "other".to_string(),
                WorkspaceConfig {
                    bot_token: Some("xoxb-other".into()),
                    api_base_url: Some(format!("{}/api", other.origin)),
                    ..WorkspaceConfig::default()
                },
            ),
        ]
        .into(),
        ..WorkerConfig::default()
    }
}

fn answers() -> Answers {
    let answers: Answers = Arc::default();
    answers
        .lock()
        .unwrap()
        .insert("secret://ACME_USER_TOKEN".into(), Ok("xoxp-acme".into()));
    answers
}

fn bearers(slack: &standin::StandIn) -> Vec<String> {
    slack
        .requests()
        .iter()
        .map(|r| r.header("authorization").unwrap_or("").to_owned())
        .collect()
}

#[tokio::test]
async fn each_call_goes_to_the_workspace_it_names() {
    let (main, other) = (slack().await, slack().await);
    let deps = deps(config(&main, &other), answers());

    client::call_routed(&deps, "auth.test", json!({}), &in_ws(None, false))
        .await
        .unwrap();
    client::call_routed(
        &deps,
        "auth.test",
        json!({}),
        &in_ws(Some("default"), false),
    )
    .await
    .unwrap();
    // acme has no bot token: its user token is used without use_user_token.
    client::call_routed(&deps, "auth.test", json!({}), &in_ws(Some("acme"), false))
        .await
        .unwrap();
    client::call_user(
        &deps,
        Some("acme"),
        "search.messages",
        json!({ "query": "q" }),
    )
    .await
    .unwrap();
    client::call_routed(&deps, "auth.test", json!({}), &in_ws(Some("other"), false))
        .await
        .unwrap();

    assert_eq!(
        bearers(&main),
        [
            "Bearer xoxb-default",
            "Bearer xoxb-default",
            "Bearer xoxp-acme",
            "Bearer xoxp-acme"
        ]
    );
    assert_eq!(bearers(&other), ["Bearer xoxb-other"]);

    // A token a workspace lacks is an error naming its field.
    let error = client::call_routed(&deps, "auth.test", json!({}), &in_ws(Some("other"), true))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("workspaces.other.user_token"), "{error}");
}

#[tokio::test]
async fn an_unknown_workspace_fails_with_the_configured_names() {
    let (main, other) = (slack().await, slack().await);
    let deps = deps(config(&main, &other), answers());
    let error = client::call_routed(&deps, "auth.test", json!({}), &in_ws(Some("nope"), false))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("unknown workspace \"nope\"; configured: default, acme, other"),
        "{error}"
    );
    assert!(main.requests().is_empty() && other.requests().is_empty());
}

#[tokio::test]
async fn config_status_lists_every_workspace_and_its_identities() {
    let (main, other) = (slack().await, slack().await);
    let deps = deps(config(&main, &other), answers());
    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    let status = serde_json::to_value(&status).unwrap();
    assert_eq!(status["ok"], true, "{status}");
    let names: Vec<_> = status["workspaces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["name"].clone(), w["default"].clone()))
        .collect();
    assert_eq!(
        names,
        [
            (json!("default"), json!(true)),
            (json!("acme"), json!(false)),
            (json!("other"), json!(false))
        ]
    );
    let acme = &status["workspaces"][1];
    assert_eq!(acme["configured_tokens"], json!(["user_token"]));
    assert_eq!(acme["user"]["user_id"], "UACME");
    assert!(acme.get("bot").is_none());
    assert_eq!(status["bot_user_id"], "UBOT");
    assert!(!status.to_string().contains("xoxp-acme"));
    // Said only while it is so.
    assert!(status.get("only_described").is_none());
    deps.said.only_described();
    let status = slack::functions::admin::config_status(&deps).await.unwrap();
    assert!(status.only_described);
}

#[tokio::test]
async fn default_workspace_moves_the_default_and_the_bridge_to_an_entry() {
    let (main, other) = (slack().await, slack().await);
    let cfg = WorkerConfig {
        bot_token: String::new(),
        default_workspace: Some("other".into()),
        ..config(&main, &other)
    };
    cfg.validate().unwrap();
    assert!(cfg.has_bot());
    let deps = deps(cfg, answers());
    client::call(&deps, "chat.postMessage", json!({}))
        .await
        .unwrap();
    client::call_routed(&deps, "auth.test", json!({}), &in_ws(None, false))
        .await
        .unwrap();
    assert_eq!(bearers(&other), ["Bearer xoxb-other", "Bearer xoxb-other"]);
    assert!(main.requests().is_empty());
}

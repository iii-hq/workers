//! Web API calls against a local stand-in for Slack: the read methods that
//! accept nothing else get their arguments form-encoded, and the rest get JSON.

mod support;

use std::sync::Arc;

use iii_sdk::IIIClient;
use serde_json::json;
use tokio::sync::RwLock;

use slack::WorkerConfig;
use slack::clients::slack as client;
use slack::deps::Deps;
use slack::secrets::{Fetch, SecretError};
use support::standin::{self, Response};

const FORM: &str = "application/x-www-form-urlencoded";
const JSON: &str = "application/json; charset=utf-8";

async fn call(method: &str, params: serde_json::Value, content_type: &str) -> standin::Request {
    let slack = standin::start(|_| Response::json(json!({ "ok": true }))).await;
    let cfg = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    // Never connected, and no secrets: the token is a literal.
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let fetch: Fetch = Arc::new(|_| Box::pin(async { Err(SecretError::NotFound) }));
    let deps = Deps::with_secret_fetch(iii, Arc::new(RwLock::new(Arc::new(cfg))), fetch);
    client::call(&deps, method, params).await.unwrap();
    let requests = slack.requests();
    assert_eq!(requests.len(), 1);
    let request = requests[0].clone();
    assert_eq!(request.path, format!("/api/{method}"));
    assert_eq!(request.header("content-type"), Some(content_type));
    assert_eq!(request.header("authorization"), Some("Bearer xoxb-bot"));
    request
}

#[tokio::test]
async fn a_read_sends_its_arguments_form_encoded() {
    let request = call(
        "conversations.history",
        json!({ "channel": "C1", "limit": 20, "oldest": "1700000000.000100" }),
        FORM,
    )
    .await;
    assert_eq!(
        request.form(),
        json!({ "channel": "C1", "limit": "20", "oldest": "1700000000.000100" })
    );
}

#[tokio::test]
async fn files_info_gets_its_file() {
    let request = call("files.info", json!({ "file": "F1" }), FORM).await;
    assert_eq!(request.form(), json!({ "file": "F1" }));
}

#[tokio::test]
async fn a_write_sends_its_arguments_as_json() {
    let blocks = json!([{ "type": "section", "text": { "type": "mrkdwn", "text": "a & b" } }]);
    let params = json!({ "channel": "C1", "text": "x", "blocks": blocks, "unfurl_links": false });
    let request = call("chat.postMessage", params.clone(), JSON).await;
    let sent: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(sent, params);
}

#[tokio::test]
async fn users_conversations_goes_form_encoded_through_the_typed_function() {
    use slack::functions::{Routed, passthrough, users::ConversationsReq};
    let slack = standin::start(|_| Response::json(json!({ "ok": true }))).await;
    let cfg = WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    };
    let iii = Arc::new(IIIClient::new("ws://127.0.0.1:9"));
    let fetch: Fetch = Arc::new(|_| Box::pin(async { Err(SecretError::NotFound) }));
    let deps = Deps::with_secret_fetch(iii, Arc::new(RwLock::new(Arc::new(cfg))), fetch);
    let req: Routed<ConversationsReq> = serde_json::from_value(json!({
        "types": "im,mpim", "exclude_archived": true, "limit": 100
    }))
    .unwrap();
    passthrough(&deps, "users.conversations", req)
        .await
        .unwrap();
    let request = slack.requests()[0].clone();
    assert_eq!(request.path, "/api/users.conversations");
    assert_eq!(request.header("content-type"), Some(FORM));
    assert_eq!(
        request.form(),
        json!({ "types": "im,mpim", "exclude_archived": "true", "limit": "100" })
    );
}

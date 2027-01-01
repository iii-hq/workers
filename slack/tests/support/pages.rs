//! A Slack for the tests of reading: its messages, and who the tokens are.

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::messages::poll::slack_now;

use super::standin::{self, Request, Response, StandIn};

/// A message `seconds` after now, as Slack stores it.
pub fn said(seconds: i64, user: &str) -> Value {
    json!({ "type": "message", "user": user, "ts": ts(seconds), "text": "made-up words" })
}

pub fn ts(seconds: i64) -> String {
    let now: i64 = slack_now().split('.').next().unwrap().parse().unwrap();
    format!("{}.000100", now + seconds)
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub type Pages = Arc<Mutex<Box<dyn Fn(&Request) -> Response + Send>>>;

/// A Slack whose bot is `UBOT`, whose person is `UME`, and which answers reads
/// with whatever `pages` gives.
pub async fn slack(pages: impl Fn(&Request) -> Response + Send + 'static) -> (StandIn, Pages) {
    let pages: Pages = Arc::new(Mutex::new(Box::new(pages)));
    let answers = pages.clone();
    let standin = standin::start(move |request| {
        if request.path == "/api/auth.test" {
            let user = match request.header("authorization") {
                Some("Bearer xoxp-person") => "UME",
                _ => "UBOT",
            };
            return Response::json(
                json!({ "ok": true, "user_id": user, "url": "https://acme.slack.com/" }),
            );
        }
        answers.lock().unwrap()(request)
    })
    .await;
    (standin, pages)
}

pub fn page(messages: Vec<Value>) -> Response {
    Response::json(json!({ "ok": true, "messages": messages, "has_more": false }))
}

pub fn cfg(slack: &StandIn) -> WorkerConfig {
    WorkerConfig {
        bot_token: "xoxb-bot".into(),
        api_base_url: format!("{}/api", slack.origin),
        ..WorkerConfig::default()
    }
}

pub fn ts_of(message: &Value) -> &str {
    message["ts"].as_str().unwrap()
}

pub fn with_person(slack: &StandIn) -> WorkerConfig {
    WorkerConfig {
        user_token: Some("xoxp-person".into()),
        ..cfg(slack)
    }
}

pub fn matches(found: Vec<Value>) -> Response {
    Response::json(json!({ "ok": true, "messages": { "matches": found } }))
}

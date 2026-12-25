//! The streaming methods name the message `ts`. Slack refuses any other name
//! with `invalid_arguments`, and the person then sees an empty message.

mod support;

use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::deps::StreamState;
use support::standin::{self, Response};

/// The arguments Slack documents for the two methods that take a stream.
fn accepts(method: &str, sent: &Value) -> bool {
    let known: &[&str] = match method {
        "chat.appendStream" => &["channel", "ts", "markdown_text", "chunks"],
        "chat.stopStream" => &["channel", "ts", "markdown_text", "chunks", "blocks"],
        _ => return true,
    };
    let sent = sent.as_object().unwrap();
    sent.contains_key("channel")
        && sent.contains_key("ts")
        && sent.keys().all(|k| known.contains(&k.as_str()))
}

#[tokio::test]
async fn an_answer_reaches_the_stream_and_closes_it() {
    let slack = standin::start(|r| {
        let method = r.path.trim_start_matches("/api/");
        let sent = serde_json::from_slice(&r.body).unwrap_or_else(|_| r.form());
        Response::json(if accepts(method, &sent) {
            json!({ "ok": true })
        } else {
            json!({ "ok": false, "error": "invalid_arguments" })
        })
    })
    .await;
    let deps = standin::deps(
        WorkerConfig {
            bot_token: "xoxb-bot".into(),
            api_base_url: format!("{}/api", slack.origin),
            ..WorkerConfig::default()
        },
        Default::default(),
    );
    deps.runtime.streams.insert(
        "s1".into(),
        StreamState {
            channel: "D1".into(),
            thread_ts: "1.2".into(),
            is_dm: true,
            ts: Some("3.4".into()),
            entry_id: "e1".into(),
            ..Default::default()
        },
    );

    let message = serde_json::from_value(json!({ "role": "assistant", "timestamp": 1,
        "content": [{ "type": "text", "text": "76 passed" }] }))
    .unwrap();
    slack::stream::on_assistant_message(&deps, "s1", "e1", &message, 1)
        .await
        .expect("Slack takes the text");
    slack::stream::finalize(&deps, "s1").await.unwrap();

    let sent: Vec<(String, Value)> = slack
        .requests()
        .iter()
        .filter(|r| r.path.ends_with("Stream"))
        .map(|r| (r.path.clone(), serde_json::from_slice(&r.body).unwrap()))
        .collect();
    assert_eq!(
        sent,
        [
            (
                "/api/chat.appendStream".to_string(),
                json!({
                    "channel": "D1",
                    "ts": "3.4",
                    "chunks": [{ "type": "markdown_text", "text": "76 passed" }],
                }),
            ),
            (
                "/api/chat.stopStream".to_string(),
                json!({ "channel": "D1", "ts": "3.4" }),
            ),
        ]
    );
}

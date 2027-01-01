//! State answers, but there is no configuration worker.
#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{InitOptions, register_worker};
use serde_json::json;
use tokio::sync::mpsc;

#[tokio::test]
async fn a_chat_still_gets_an_answer_without_configuration() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = fake_engine::start(move |frame| {
        let id = &frame["function_id"];
        if frame["type"] == "invocationresult" && id == "notifications::settings::get" {
            tx.send(frame["result"].clone()).unwrap();
        }
        if frame["type"] != "invokefunction" || frame["invocation_id"].is_null() {
            return vec![];
        }
        let mut answer = json!({
            "type": "invocationresult", "invocation_id": frame["invocation_id"], "function_id": id,
        });
        match id.as_str().unwrap() {
            "configuration::ensure" | "configuration::get" => {
                answer["error"] = json!({ "code": "function_not_found", "message": "no worker" });
                if id == "configuration::get" {
                    let ask = json!({
                        "type": "invokefunction", "function_id": "notifications::settings::get",
                        "invocation_id": "00000000-0000-0000-0000-000000000001",
                        "data": { "session_id": "chat", "topic": "needs-you" },
                    });
                    return vec![answer, ask];
                }
            }
            "notifications::state::get" if frame["data"]["key"] == "settings" => {
                answer["result"] = json!({ "chats": { "chat": {
                    "mode": "off", "set_by": { "agent": true, "at_ms": 1 },
                } } });
            }
            _ => answer["result"] = json!({}),
        }
        vec![answer]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let boot = iii_notifications::boot::start(iii.clone(), false);
    let answer = tokio::time::timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("the worker answers")
        .unwrap();
    assert_eq!(answer["holds"]["by"], "chat");
    assert_eq!(answer["holds"]["how"], "loud");
    boot.shutdown();
    iii.shutdown_async().await;
}

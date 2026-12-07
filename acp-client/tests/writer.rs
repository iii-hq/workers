//! The transcript writer on the fake host: the wire of each write, how
//! streams coalesce, and what a muted writer does.

mod support;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use acp_client::transcript::{StopReason, Write};
use acp_client::writer::{STREAM_BATCH, TranscriptWriter};
use serde_json::{Value, json};
use support::FakeHost;

const APPEND: &str = "session::append";
const UPDATE: &str = "session::update-message";

fn writer(host: &Arc<FakeHost>) -> TranscriptWriter {
    TranscriptWriter::new(host.clone(), "s1", "t1", "acp-fake", STREAM_BATCH)
}

fn text(t: &str) -> Vec<Value> {
    vec![json!({"type": "text", "text": t})]
}

fn open(entry_id: &str) -> Write {
    Write::OpenAssistant {
        entry_id: entry_id.into(),
        content: text("a"),
    }
}

fn stream(entry_id: &str, t: &str) -> Write {
    Write::Stream {
        entry_id: entry_id.into(),
        content: text(t),
    }
}

fn close(entry_id: &str) -> Write {
    Write::CloseAssistant {
        entry_id: entry_id.into(),
        content: text("done"),
        stop_reason: StopReason::FunctionCall,
    }
}

fn calls_to(host: &FakeHost, function_id: &str) -> Vec<Value> {
    host.calls()
        .into_iter()
        .filter(|(id, _)| id == function_id)
        .map(|(_, payload)| payload)
        .collect()
}

#[tokio::test]
async fn open_appends_a_streaming_assistant_with_agent_model_and_provider() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.set_model("fake-smart");
    w.apply(vec![open("e1")]).await;

    let calls = host.calls();
    assert_eq!(calls.len(), 1);
    let (function_id, payload) = &calls[0];
    assert_eq!(function_id, APPEND);
    assert_eq!(payload["session_id"], "s1");
    assert_eq!(payload["entry_id"], "e1");
    assert_eq!(payload["origin"], json!({"turn_id": "t1"}));
    let message = &payload["message"];
    assert_eq!(message["role"], "assistant");
    assert_eq!(message["content"], json!(text("a")));
    assert_eq!(message["stop_reason"], "end");
    assert_eq!(message["streaming"], true);
    assert_eq!(message["agent"], "acp-fake");
    assert_eq!(message["provider"], "acp-fake");
    assert_eq!(message["model"], "fake-smart");
    assert!(message["timestamp"].as_i64().unwrap() > 0);
}

#[tokio::test]
async fn an_unset_model_writes_the_harness_id() {
    let host = FakeHost::new();
    writer(&host).apply(vec![open("e1")]).await;
    assert_eq!(host.calls()[0].1["message"]["model"], "acp-fake");
}

#[tokio::test]
async fn streams_within_one_batch_coalesce_into_one_write() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.apply(vec![open("e1")]).await;
    w.apply((1..=5).map(|n| stream("e1", &n.to_string())).collect())
        .await;
    assert!(
        calls_to(&host, UPDATE).is_empty(),
        "streams wait for a tick"
    );

    tokio::time::sleep(Duration::from_millis(120)).await;
    w.tick().await;
    let updates = calls_to(&host, UPDATE);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0]["content"], json!(text("5")));
    assert_eq!(updates[0]["streaming"], true);
    assert_eq!(updates[0]["origin"], json!({"turn_id": "t1"}));

    // A tick inside the batch after a stream write holds the next one back.
    w.apply(vec![stream("e1", "6")]).await;
    w.tick().await;
    assert_eq!(calls_to(&host, UPDATE).len(), 1);
    w.flush().await;
    assert_eq!(calls_to(&host, UPDATE)[1]["content"], json!(text("6")));
}

#[tokio::test]
async fn closing_an_entry_drops_its_pending_stream() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.apply(vec![open("e1"), stream("e1", "ab"), close("e1")])
        .await;

    let updates = calls_to(&host, UPDATE);
    assert_eq!(updates.len(), 1);
    let close = &updates[0];
    assert_eq!(close["content"], json!(text("done")));
    assert_eq!(close["stop_reason"], "function_call");
    assert!(close["timestamp"].as_i64().unwrap() > 0);
    assert!(close.get("streaming").is_none());
    assert_eq!(close["origin"], json!({"turn_id": "t1"}));
}

#[tokio::test]
async fn results_and_notices_append_in_order() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.apply(vec![
        open("e1"),
        stream("e1", "ab"),
        close("e1"),
        Write::AppendResult {
            entry_id: "e2".into(),
            call_id: "c1".into(),
            function_id: "agent::read".into(),
            content: text("out"),
            details: Value::Null,
            is_error: true,
        },
        Write::Notice {
            entry_id: "e3".into(),
            data: json!({"reason": "stopped", "message": "stopped by user."}),
        },
    ])
    .await;

    let order: Vec<String> = host.calls().into_iter().map(|(id, _)| id).collect();
    assert_eq!(order, [APPEND, UPDATE, APPEND, APPEND]);
    let appends = calls_to(&host, APPEND);
    let result = &appends[1];
    assert_eq!(result["entry_id"], "e2");
    assert_eq!(result["origin"], json!({"turn_id": "t1"}));
    let message = &result["message"];
    assert_eq!(message["role"], "function_result");
    assert_eq!(message["function_call_id"], "c1");
    assert_eq!(message["function_id"], "agent::read");
    assert_eq!(message["content"], json!(text("out")));
    assert_eq!(message["details"], Value::Null);
    assert_eq!(message["is_error"], true);
    assert!(message["timestamp"].as_i64().unwrap() > 0);
    let notice = &appends[2];
    assert_eq!(notice["origin"], json!({"turn_id": "t1"}));
    assert_eq!(
        notice["custom"],
        json!({"custom_type": "notice", "data": {"reason": "stopped", "message": "stopped by user."}})
    );

    let transcript = host.transcript("s1");
    let ids: Vec<&Value> = transcript.iter().map(|e| &e["id"]).collect();
    assert_eq!(ids, [&json!("e1"), &json!("e2"), &json!("e3")]);
    assert_eq!(transcript[0]["message"]["stop_reason"], "function_call");
    assert!(transcript[0]["message"].get("streaming").is_none());
    assert_eq!(transcript[2]["custom"]["custom_type"], "notice");
}

#[tokio::test(start_paused = true)]
async fn a_failed_structural_write_is_retried() {
    let host = FakeHost::new();
    let failures = Arc::new(AtomicUsize::new(0));
    let seen = failures.clone();
    host.answer_with(APPEND, move |_| {
        if seen.fetch_add(1, Ordering::SeqCst) < 2 {
            Err("session::append is not registered".into())
        } else {
            Ok(json!({"entry_id": "e1"}))
        }
    });
    writer(&host).apply(vec![open("e1")]).await;

    assert_eq!(calls_to(&host, APPEND).len(), 3);
    assert_eq!(host.transcript("s1").len(), 1);
}

#[tokio::test]
async fn a_muted_writer_writes_nothing() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.apply(vec![
        open("e1"),
        stream("e1", "ab"),
        update_result("r1", "plan"),
    ])
    .await;
    w.mute();
    w.flush().await;
    w.apply(vec![stream("e1", "abc"), close("e1")]).await;
    w.tick().await;
    w.flush().await;

    let calls = host.calls();
    assert_eq!(calls.len(), 1, "only the open before the mute: {calls:?}");
}

fn update_result(entry_id: &str, t: &str) -> Write {
    Write::UpdateResult {
        entry_id: entry_id.into(),
        content: text(t),
    }
}

#[tokio::test]
async fn an_updated_result_is_written_at_the_next_flush_with_only_its_content() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    w.apply(vec![open("e1"), stream("e1", "ab")]).await;
    w.apply(vec![update_result("r1", "plan")]).await;
    assert!(calls_to(&host, UPDATE).is_empty(), "nothing before a flush");

    w.flush().await;
    let updates = calls_to(&host, UPDATE);
    assert_eq!(updates.len(), 2, "{updates:?}");
    assert_eq!(
        updates[0]["entry_id"], "e1",
        "the pending stream goes first"
    );
    let result = &updates[1];
    let mut keys: Vec<&str> = result
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["content", "entry_id", "origin", "session_id"]);
    assert_eq!(result["entry_id"], "r1");
    assert_eq!(result["content"], json!(text("plan")));
    assert_eq!(result["origin"], json!({"turn_id": "t1"}));
}

#[tokio::test]
async fn updated_results_within_one_batch_coalesce() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    for n in 1..=100 {
        w.apply(vec![update_result("r1", &n.to_string())]).await;
        w.tick().await;
    }
    w.flush().await;
    let updates: Vec<Value> = calls_to(&host, UPDATE)
        .into_iter()
        .filter(|p| p["entry_id"] == "r1")
        .collect();
    assert!(updates.len() <= 2, "{} writes", updates.len());
    assert_eq!(updates.last().unwrap()["content"], json!(text("100")));
}

#[tokio::test]
async fn a_structural_write_flushes_a_pending_updated_result_first() {
    let host = FakeHost::new();
    let mut w = writer(&host);
    let notice = Write::Notice {
        entry_id: "n1".into(),
        data: json!({"message": "m"}),
    };
    w.apply(vec![update_result("r1", "plan"), notice]).await;
    let order: Vec<(String, Value)> = host
        .calls()
        .into_iter()
        .map(|(id, payload)| (id, payload["entry_id"].clone()))
        .collect();
    assert_eq!(
        order,
        [(UPDATE.into(), json!("r1")), (APPEND.into(), json!("n1"))]
    );
}

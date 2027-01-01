#![cfg(feature = "test-fixtures")]
//! The spans of a turn: it is one of its chat's in the engine's traces, and
//! so are the calls it makes.

mod support;

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};

use acp_client::runtime::SESSION_SCOPE;
use iii_helpers::observability::opentelemetry::trace::{
    SpanId, Status, TraceContextExt as _, TraceId,
};
use iii_helpers::observability::opentelemetry::{Context, global};
use iii_helpers::observability::{
    BaggageSpanProcessor, current_trace_id, get_all_baggage, run_in_span, run_with_baggage,
};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use serde_json::json;
use support::{Started, boot, eventually, fast_run};

/// Every span of this test binary, tagged from the baggage as the SDK does.
static SPANS: LazyLock<InMemorySpanExporter> = LazyLock::new(|| {
    let spans = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_span_processor(BaggageSpanProcessor)
        .with_simple_exporter(spans.clone())
        .build();
    global::set_tracer_provider(provider);
    spans
});

type Tags = BTreeMap<String, String>;

/// Each report's kind, with the trace and the tags its call was made in.
type Reported = Arc<Mutex<Vec<(String, Option<String>, Tags)>>>;

fn reported(s: &Started) -> Reported {
    let reported = Reported::default();
    let seen = reported.clone();
    s.host.answer_with("harness::turn::report", move |report| {
        let kind = report["kind"].as_str().unwrap().to_string();
        let tags = get_all_baggage().into_iter().collect();
        seen.lock().unwrap().push((kind, current_trace_id(), tags));
        Ok(json!({"ok": true}))
    });
    reported
}

/// The ended span of the chat's turn.
async fn turn_span(session: &str) -> SpanData {
    let find = || {
        let spans = SPANS.get_finished_spans().unwrap();
        let mut turns = spans.into_iter().filter(|span| {
            span.name == "acp turn"
                && tags(span)
                    .get("iii.session.id")
                    .is_some_and(|s| s == session)
        });
        let turn = turns.next();
        assert!(turns.next().is_none(), "one span for one turn");
        turn
    };
    eventually("the turn's span ended", || async { find().is_some() }).await;
    find().unwrap()
}

fn tags(span: &SpanData) -> Tags {
    let pairs = span.attributes.iter();
    pairs
        .map(|a| (a.key.to_string(), a.value.to_string()))
        .collect()
}

fn tagged(pairs: &[(&str, &str)]) -> Tags {
    let pairs = pairs.iter();
    pairs.map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[tokio::test]
async fn a_turn_and_its_calls_are_its_own_chats_under_the_call_that_started_it() {
    LazyLock::force(&SPANS);
    // The delay before the text lets the progress report go out first.
    let usage = json!({"sessionUpdate": "usage_update", "used": 10, "size": 100});
    let text =
        json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "ok"}});
    let script = json!({"prompts": [{"delay_ms": 50, "updates": [usage, text]}]});
    let s = boot(script, json!({}), fast_run()).await;
    let reported = reported(&s);

    // Another chat's turn starts this one, as with a sub-agent.
    let other = [
        ("iii.session.id", "other"),
        ("iii.session.name", "Another chat"),
        ("iii.tag.hidden", "harness state"),
        ("iii.tag.message", "Ask the other agent"),
    ];
    let started = run_in_span("harness::send", None, || async {
        s.turn("s1", "t1", json!({})).await.unwrap();
        Context::current().span().span_context().clone()
    });
    let caller = run_with_baggage(&other, started).await;
    s.completed("s1", "t1").await;

    let turn = turn_span("s1").await;
    assert_eq!(turn.parent_span_id, caller.span_id());
    assert_eq!(turn.span_context.trace_id(), caller.trace_id());
    let own = [
        ("iii.session.id", "s1"),
        ("iii.message.id", "t1"),
        ("iii.tag.kind", "acp.turn"),
        ("iii.tag.message", "hi"),
    ];
    let mut with_status = tagged(&own);
    with_status.insert("iii.turn.status".into(), "completed".into());
    assert_eq!(tags(&turn), with_status);
    assert_eq!(turn.status, Status::Unset);

    let trace = Some(caller.trace_id().to_string());
    let reported = reported.lock().unwrap().clone();
    assert_eq!(
        reported,
        ["progress", "completed"].map(|kind| (kind.to_string(), trace.clone(), tagged(&own)))
    );
}

#[tokio::test]
async fn a_failed_turn_says_so_without_the_agents_words() {
    LazyLock::force(&SPANS);
    let script = json!({"prompts": [{"error": {"code": -32603, "message": "secret words"}}]});
    let s = boot(script, json!({}), fast_run()).await;

    s.turn("s2", "t2", json!({})).await.unwrap();
    assert_eq!(s.completed("s2", "t2").await["status"], "failed");

    let turn = turn_span("s2").await;
    assert_eq!(tags(&turn)["iii.turn.status"], "failed");
    assert_eq!(tags(&turn)["iii.tag.outcome"], "failed");
    assert_eq!(turn.status, Status::error("acp turn failed"));
}

#[tokio::test]
async fn a_turn_the_last_worker_left_ends_under_its_chat_too() {
    LazyLock::force(&SPANS);
    let s = boot(json!({}), json!({}), fast_run()).await;
    let row = json!({"session_id": "s3", "agent": "fake", "fingerprint": "f", "cwd": "/tmp", "turn_id": "t3"});
    s.host.set_state_value(SESSION_SCOPE, "s3", row);

    s.manager.boot_sweep().await;
    s.completed("s3", "t3").await;

    let turn = turn_span("s3").await;
    assert_eq!(turn.parent_span_id, SpanId::INVALID);
    assert_ne!(turn.span_context.trace_id(), TraceId::INVALID);
    assert_eq!(tags(&turn)["iii.message.id"], "t3");
    assert_eq!(tags(&turn)["iii.turn.status"], "failed");
}

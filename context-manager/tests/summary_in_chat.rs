//! `context::compact` with `options.chat_request`: the summary is asked for
//! inside the conversation's own request, which the provider has cached, and
//! the head is summarised as before whenever that gives no whole summary.

#[path = "common/fakes.rs"]
#[allow(dead_code)]
mod fakes;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use context_manager::config::WorkerConfig;
use context_manager::functions::compact;
use context_manager::ports::{Deps, SummarizeError, lease_cell};
use context_manager::types::{Failure, FailureKind};
use fakes::{FakeClock, FakeModelResolver, FakeSummarizer, InMemoryLeaseStore};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const WHOLE: &str = "## Goal\n- ship it\n\n## Constraints & Preferences\n- (none)\n\n## Progress\n### Done\n- a\n\n## Next Steps\n- b\n\n## Critical Context\n- c\n\n## Relevant Files\n- src/lib.rs";
/// What `FakeSummarizer` answers to the separate prompt.
const SEPARATE: &str = "## Goal\n- (scripted default summary)";

fn history() -> Vec<Value> {
    (0..6)
        .flat_map(|n| {
            [
                json!({ "role": "user", "timestamp": 1,
                        "content": [{ "type": "text", "text": format!("question {n}") }] }),
                json!({ "role": "assistant", "stop_reason": "end", "model": "m", "provider": "p",
                        "timestamp": 2,
                        "content": [{ "type": "text", "text": format!("answer {n}") }] }),
            ]
        })
        .collect()
}

fn chat_request() -> Value {
    let mut messages = history();
    // A field context-manager does not know stays as it is, and a request may
    // have more around a message's words.
    messages[0]["later_field"] = json!(7);
    messages[2]["content"][0]["text"] = json!("<note>\nquestion 1\n</note>");
    json!({
        "system_prompt": "You are the agent.",
        "system_sections": [{ "text": "You are the agent.", "cache_boundary": true }],
        "cache_intent": { "surface_digest": "sha256:1" },
        "messages": messages,
        "tools": [{ "name": "agent_call", "parameters": { "z": 1, "a": 2 } }],
        "thinking_level": "high",
        "session_id": "s-1",
    })
}

async fn run(
    reply: Result<String, SummarizeError>,
    options: Value,
) -> (Value, Arc<FakeSummarizer>) {
    let summarizer = Arc::new(FakeSummarizer::new());
    *summarizer.chat_reply.lock().unwrap() = Some(reply);
    run_with(summarizer, WorkerConfig::default(), options).await
}

async fn run_with(
    summarizer: Arc<FakeSummarizer>,
    config: WorkerConfig,
    options: Value,
) -> (Value, Arc<FakeSummarizer>) {
    let deps = Deps {
        config: Arc::new(RwLock::new(Arc::new(config))),
        resolver: Arc::new(FakeModelResolver::new()),
        summarizer: summarizer.clone(),
        leases: lease_cell(Arc::new(InMemoryLeaseStore::new())),
        clock: Arc::new(FakeClock::new()),
    };
    let request = serde_json::from_value(json!({
        "messages": history(),
        "model": { "id": "m", "provider": "p",
                   "limits": { "context_window": 200_000, "max_output_tokens": 8_000 } },
        "options": options,
    }))
    .unwrap();
    let response = compact::handle(&deps, request).await.unwrap();
    (serde_json::to_value(response).unwrap(), summarizer)
}

#[tokio::test]
async fn the_summary_is_asked_for_in_one_more_message_of_the_chat() {
    let options = json!({ "chat_request": chat_request(), "instructions": "keep the ticket ids",
                          "provider_options": { "p": { "account": "work" } } });
    let (response, summarizer) = run(Ok(WHOLE.into()), options).await;
    assert_eq!(response["status"], "ok");
    assert_eq!(response["summary"], WHOLE);
    assert_eq!(response["used_chat_request"], true);
    assert!(
        response["tail_start_index"]
            .as_u64()
            .is_some_and(|at| at > 0)
    );
    assert!(summarizer.calls().is_empty(), "no second request");

    let chats = summarizer.chats.lock().unwrap().clone();
    let [sent] = chats.as_slice() else {
        panic!("one request: {chats:?}")
    };
    assert_eq!(
        (sent.model.as_str(), sent.provider.as_deref()),
        ("m", Some("p"))
    );
    assert_eq!(
        sent.provider_options.as_ref().unwrap()["p"]["account"],
        "work"
    );
    let mut request = Value::Object(sent.request.clone());
    let ask = request["messages"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(request, chat_request(), "the rest is as it was sent");
    let ask = ask["content"][0]["text"].as_str().unwrap();
    assert!(ask.contains("do not call any function"), "{ask}");
    assert!(
        ask.contains("Summarise the whole conversation above."),
        "{ask}"
    );
    assert!(ask.contains("keep the ticket ids"), "{ask}");
}

#[tokio::test]
async fn an_earlier_summary_is_updated_not_written_again() {
    let options = json!({ "chat_request": chat_request(), "previous_summary": "## Goal\n- old" });
    let (response, summarizer) = run(Ok(WHOLE.into()), options).await;
    assert_eq!(response["used_prior_summary"], true);
    let chats = summarizer.chats.lock().unwrap();
    let ask = chats[0].request["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        ask.contains("Update the summary under \"# Conversation summary\""),
        "{ask}"
    );
    assert!(!ask.contains("- old"), "it is in the system prompt already");
}

#[tokio::test]
async fn without_a_whole_summary_the_head_is_summarised_as_before() {
    let cut_off = WHOLE.split("## Relevant Files").next().unwrap().to_string();
    for reply in [
        Ok("Sure, I'll go on with the build.".to_string()),
        Ok(cut_off),
        Err(SummarizeError::ContextOverflow("too long".into())),
        Err(SummarizeError::Failed(
            "it called a function".to_string().into(),
        )),
        Err(SummarizeError::Empty),
    ] {
        let case = format!("{reply:?}");
        let options = json!({ "chat_request": chat_request() });
        let (response, summarizer) = run(reply, options).await;
        assert_eq!(response["status"], "ok", "{case}");
        assert_eq!(response["summary"], SEPARATE, "{case}");
        assert_eq!(response["used_chat_request"], false, "{case}");
        assert_eq!(summarizer.calls().len(), 1, "{case}");
    }
}

#[tokio::test]
async fn a_usage_limit_is_not_met_twice() {
    let limit = Failure::new(FailureKind::UsageLimit, "reached its limit");
    let options = json!({ "chat_request": chat_request() });
    let (response, summarizer) = run(Err(SummarizeError::Failed(limit)), options).await;
    assert_eq!(response["status"], "overflow");
    assert_eq!(response["failure"]["kind"], "usage_limit");
    assert!(summarizer.calls().is_empty());
}

#[tokio::test]
async fn without_the_option_nothing_changes() {
    let (response, summarizer) = run(Ok(WHOLE.into()), json!({})).await;
    assert_eq!(response["summary"], SEPARATE);
    assert_eq!(response["used_chat_request"], false);
    assert!(summarizer.chats.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_chat_that_does_not_answer_leaves_time_for_the_other_way() {
    let summarizer = Arc::new(FakeSummarizer::new());
    summarizer.chat_hangs.store(true, Ordering::SeqCst);
    let config = WorkerConfig {
        summarizer_timeout_ms: 600,
        ..WorkerConfig::default()
    };
    let options = json!({ "chat_request": chat_request() });
    let (response, summarizer) = run_with(summarizer, config, options).await;
    assert_eq!(response["status"], "ok");
    assert_eq!(response["summary"], SEPARATE);
    assert_eq!(summarizer.calls().len(), 1);
}

#[tokio::test]
async fn a_request_that_lacks_a_message_of_the_head_is_not_used() {
    let mut cut = chat_request();
    cut["messages"].as_array_mut().unwrap().remove(2);
    let (response, summarizer) = run(Ok(WHOLE.into()), json!({ "chat_request": cut })).await;
    assert_eq!(response["status"], "ok");
    assert_eq!(response["summary"], SEPARATE);
    assert_eq!(response["used_chat_request"], false);
    assert!(summarizer.chats.lock().unwrap().is_empty(), "never asked");
}

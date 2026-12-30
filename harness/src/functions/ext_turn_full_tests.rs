//! A foreign turn that failed because the conversation fills the model's
//! window, over the mock engine of `ext_turn_tests.rs`.
use super::*;

async fn compacting_harness(takes_compact: bool) -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id":"acp-fake","name":"Fake","worker":"fake","state":"ready",
            "capabilities":{"compact":takes_compact}}),
    );
    stack
}

async fn send(stack: &Stack, text: &str) -> SendResponse {
    handle(
        &stack.deps,
        request(json!({ "session_id": "s1", "message": text })),
    )
    .await
    .unwrap()
}

async fn fail(stack: &Stack, turn_id: &str, code: &str) {
    let ack = report(
        &stack.deps,
        report_req(json!({
            "session_id": "s1", "turn_id": turn_id, "kind": "completed", "status": "failed",
            "reason": "Prompt is too long", "failure": { "code": code, "retryable": false }
        })),
    )
    .await
    .unwrap();
    assert!(ack.ok);
}

/// What the agent was sent, in order.
fn ran(stack: &Stack) -> Vec<String> {
    let turns = stack.calls("acp-fake::harness::turn");
    let text = |turn: &Value| {
        turn["message"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .into()
    };
    turns.iter().map(text).collect()
}

// Prevents: a full conversation that fails every message, also the ones
// nobody sits in front of, until somebody types `/compact`; a failure hidden
// by a compaction that ran after it; and a message run twice that may have
// changed files before it failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_conversation_compacts_before_the_next_message() {
    let stack = compacting_harness(true).await;
    let refused = send(&stack, "first").await;
    fail(&stack, &refused.turn_id, full::WINDOW_FULL_CODE).await;
    assert_eq!(ran(&stack), ["first"], "not before somebody goes on");
    assert_eq!(stack.record("s1").await.status, TurnStatus::Failed);

    assert_eq!(send(&stack, "second").await.queued, Some(true));
    assert_eq!(ran(&stack), ["first", "/compact"]);
    let compacting = stack.record("s1").await;
    complete_turn(&stack, &compacting.turn_id).await;
    assert_eq!(ran(&stack), ["first", "/compact", "second"]);
}

// Prevents: a notification, or a message that waited already, that still
// meets the full window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_nobody_types_waits_for_the_compaction_too() {
    let stack = compacting_harness(true).await;
    let refused = send(&stack, "first").await;
    send(&stack, "waits").await;
    fail(&stack, &refused.turn_id, full::WINDOW_FULL_CODE).await;
    assert_eq!(ran(&stack), ["first", "/compact"]);
    let compacting = stack.record("s1").await;
    complete_turn(&stack, &compacting.turn_id).await;
    let waited = stack.record("s1").await;
    assert_eq!(ran(&stack), ["first", "/compact", "waits"]);

    fail(&stack, &waited.turn_id, full::WINDOW_FULL_CODE).await;
    assert!(notice(&stack, "e_notice").await.queued);
    assert_eq!(ran(&stack)[3..], ["/compact"]);
}

// Prevents: compactions that follow each other for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compaction_that_meets_the_full_window_starts_no_other() {
    let stack = compacting_harness(true).await;
    let refused = send(&stack, "first").await;
    fail(&stack, &refused.turn_id, full::WINDOW_FULL_CODE).await;
    send(&stack, "second").await;
    let own = stack.record("s1").await;
    fail(&stack, &own.turn_id, full::WINDOW_FULL_CODE).await;
    assert_eq!(ran(&stack), ["first", "/compact", "second"]);

    // One the person types is not preceded by another, nor followed by one.
    let second = stack.record("s1").await;
    fail(&stack, &second.turn_id, full::WINDOW_FULL_CODE).await;
    let typed = send(&stack, "/compact keep the plan").await;
    assert_eq!(typed.queued, None);
    fail(&stack, &typed.turn_id, full::WINDOW_FULL_CODE).await;
    send(&stack, "third").await;
    assert_eq!(ran(&stack)[3..], ["/compact keep the plan", "third"]);
}

// Prevents: a compaction nobody asked for after another failure, in an agent
// that takes no `/compact`, in a sub-agent, which takes no command, in a
// conversation that takes one from a person only, or for somebody who went on
// with a model that has room for all of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_else_compacts_a_conversation() {
    let full = full::WINDOW_FULL_CODE;
    let nothing = |_: &mut ExtTurnRecord| {};
    let sub_agent = |record: &mut ExtTurnRecord| record.parent_session_id = Some("p1".into());
    let limits = |record: &mut ExtTurnRecord| {
        record.limits = Some(serde_json::from_value(json!({ "allow": ["*"] })).unwrap());
    };
    type Change<'a> = &'a dyn Fn(&mut ExtTurnRecord);
    let cases: [(&str, bool, &str, Change); 5] = [
        ("another failure", true, "llm.transient", &nothing),
        ("no /compact", false, full, &nothing),
        ("a sub-agent", true, full, &sub_agent),
        ("limits", true, full, &limits),
        ("another model", true, full, &nothing),
    ];
    for (case, takes_compact, code, change) in cases {
        let stack = compacting_harness(takes_compact).await;
        let mut next = json!({ "session_id": "s1", "message": "second" });
        if case == "another model" {
            next["model"] = json!("largest");
        }
        let refused = send(&stack, "first").await;
        fail(&stack, &refused.turn_id, code).await;
        let mut record = stack.record("s1").await;
        change(&mut record);
        {
            let key = (SCOPE.to_string(), "s1".to_string());
            let mut data = stack.data.lock().unwrap();
            let fake = data.describe.get_mut("acp-fake").unwrap();
            fake["capabilities"]["limits"] = json!(case == "limits");
            data.state
                .insert(key, serde_json::to_value(&record).unwrap());
        }
        handle(&stack.deps, request(next)).await.unwrap();
        assert_eq!(ran(&stack), ["first", "second"], "{case}");
    }
}

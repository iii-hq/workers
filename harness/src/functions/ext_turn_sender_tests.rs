//! Another chat's message to a conversation another harness runs keeps its
//! sender on every way in. iii's agents may not send there; the harness
//! knows the sender all the same when one can be proven.
use super::*;
use crate::calling_chat::Sender;

fn other() -> Sender {
    Sender::session("other", Some("Fix login bug".into()))
}

async fn send_as_other(stack: &Stack, text: &str) -> SendResponse {
    let req = request(json!({ "session_id": "s1", "message": text, "idempotency_key": text }));
    let session = Some("s1");
    let route = crate::functions::harnesses::resolve_route(&stack.deps, None, session).await;
    let (crate::functions::harnesses::Route::Foreign(target), stored) = route.unwrap() else {
        panic!("s1 runs in another harness");
    };
    crate::functions::ext_turn::send(
        &stack.deps,
        req,
        target,
        stored,
        false,
        None,
        Some(other()),
        None,
    )
    .await
    .unwrap()
}

fn sender_of(stack: &Stack, text: &str) -> Value {
    let appends = stack.calls("session::append");
    let append = appends
        .iter()
        .find(|p| p["message"]["content"][0]["text"] == text)
        .expect("the message");
    append["sender"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_started_and_a_queued_message_keep_their_sender() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let first = send_as_other(&stack, "first").await;
    assert_eq!(sender_of(&stack, "first"), json!(other()));

    let second = send_as_other(&stack, "second").await;
    assert_eq!(second.queued, Some(true));
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    assert_eq!(rows.unwrap()[0].sender, Some(other()));

    let done = json!({ "session_id": "s1", "turn_id": first.turn_id, "kind": "completed",
        "status": "completed" });
    report(&stack.deps, report_req(done)).await.unwrap();
    assert_eq!(sender_of(&stack, "second"), json!(other()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_into_a_running_turn_keeps_its_sender() {
    let stack = super::steer::steering_harness().await;
    start(&stack, "first").await;
    let steered = send_as_other(&stack, "second").await;
    assert_eq!(steered.merged, Some(true));
    assert_eq!(sender_of(&stack, "second"), json!(other()));
}

/// A turn that fails before its agent got the message hands it over again.
async fn retried(text: &str) -> Stack {
    let stack = claude_harness(json!({}), tmux_accounts()).await;
    let first = send_as_other(&stack, text).await;
    let failed = json!({ "session_id": "s1", "turn_id": first.turn_id, "kind": "completed",
        "status": "failed", "reason": "no proxy", "undelivered": true,
        "failure": { "code": "harness.accounts_unavailable", "retryable": true } });
    report(&stack.deps, report_req(failed)).await.unwrap();
    let again = crate::accounts::RetryRequest {
        session_id: "s1".into(),
        report_to_parent: None,
    };
    crate::accounts::retry(&stack.deps, again).await.unwrap();
    assert_eq!(stack.calls("cc-fake::harness::turn").len(), 2);
    stack
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_message_keeps_its_sender() {
    let stack = retried("first").await;
    let entries = stack.appended("s1");
    assert_eq!(entries[0]["sender"], json!(other()));
}

/// The agent there is told, however the message reaches it; the transcript is
/// not touched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_worker_is_told_that_another_chat_sent_it() {
    let started = Stack::new().await.with_fake_worker().await;
    foreign_session(&started);
    send_as_other(&started, "do it").await;
    let steered = super::steer::steering_harness().await;
    start(&steered, "first").await;
    send_as_other(&steered, "do it").await;
    let retried = retried("do it").await;
    for (stack, function) in [
        (started, "acp-fake::harness::turn"),
        (steered, "cc-steer::harness::steer"),
        (retried, "cc-fake::harness::turn"),
    ] {
        let calls = stack.calls(function);
        let told = &calls.last().unwrap()["message"]["content"];
        let line = "[Sent by the agent in chat other, titled \"Fix login bug\", not by the user.]";
        assert_eq!(told[0]["text"], line, "{function}");
        assert_eq!(told[1]["text"], "do it", "{function}");
        let entries = stack.appended("s1");
        let sent = json!([{ "type": "text", "text": "do it" }]);
        let as_sent = |entry: &&Value| entry["message"]["content"] == sent;
        assert_eq!(entries.iter().filter(as_sent).count(), 1, "{function}");
        // A worker that writes the row itself writes this one.
        if function.ends_with("::steer") {
            let row = &calls.last().unwrap()["row"];
            assert_eq!(row["message"]["content"], sent);
            assert_eq!(row["sender"], json!(other()));
        }
    }
}

/// Another chat's stop, then a person's: the first keeps its name, on the
/// record, in `harness::status`, on the event and in one entry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_turn_says_which_chat_stopped_it() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    for by in [Some(&other()), None] {
        let stopped = stop_with_deadline(&stack.deps, &stop_req(None), by, 60_000).await;
        assert!(stopped.unwrap().unwrap().stopping);
    }
    let req = StatusRequest {
        session_id: "s1".into(),
        verbose: false,
    };
    let status = crate::functions::status::handle(&stack.deps, req).await;
    assert_eq!(status.unwrap().unwrap().stopped_by, Some(other()));

    let done = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed",
        "status": "cancelled" });
    report(&stack.deps, report_req(done)).await.unwrap();
    assert_eq!(stack.record("s1").await.stopped_by, Some(other()));
    let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    assert_eq!(ends.last().unwrap()["stopped_by"], json!(other()));
    let entries: Vec<Value> = stack
        .calls("session::append")
        .into_iter()
        .filter(|p| p["custom"]["custom_type"] == crate::turn_stopped::TURN_STOPPED)
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["entry_id"], format!("e_{turn}_stopped_by"));
    assert_eq!(
        entries[0]["custom"]["data"],
        json!({ "turn_id": turn, "stopped_by": other() })
    );
    let notice = stack.calls("session::append").into_iter().find(|p| {
        p["custom"]["custom_type"] == "notice" && p["custom"]["data"]["reason"] == "stopped"
    });
    assert_eq!(
        notice.expect("the notice")["custom"]["data"]["message"],
        "stopped by another chat."
    );
}

/// The agent finished before the stop reached it: nobody stopped it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_completed_all_the_same_was_stopped_by_nobody() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let by = other();
    let stopped = stop_with_deadline(&stack.deps, &stop_req(None), Some(&by), 60_000).await;
    stopped.unwrap();
    let done = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed",
        "status": "completed" });
    report(&stack.deps, report_req(done)).await.unwrap();
    assert_eq!(stack.record("s1").await.stopped_by, None);
}

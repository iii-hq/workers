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
    crate::functions::ext_turn::send(&stack.deps, req, target, stored, false, Some(other()))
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

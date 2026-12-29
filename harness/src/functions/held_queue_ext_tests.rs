//! Messages held over a restart ([`crate::held_queue`]) in a session another
//! harness runs, which takes one message per turn.
use super::*;
use crate::held_queue::{ResumeQueuedRequest, hold_at_boot, resume};

const TURN: &str = "acp-fake::harness::turn";

async fn write(stack: &Stack, text: &str, key: &str) -> SendResponse {
    try_write(stack, text, key).await.unwrap()
}

async fn try_write(stack: &Stack, text: &str, key: &str) -> Result<SendResponse, HarnessError> {
    let req = request(
        json!({ "session_id": "s1", "message": text, "idempotency_key": key,
        "options": { "hold_on_restart": true } }),
    );
    crate::functions::send::handle_call(&stack.deps, req).await
}

async fn held(stack: &Stack) -> usize {
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000);
    let rows = rows.await.unwrap();
    rows.iter().filter(|row| row.held).count()
}

/// The running turn ends; answers what the harness was given since.
async fn end(stack: &Stack) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    let done = serde_json::from_value(done).unwrap();
    assert!(report(&stack.deps, done).await.unwrap().ok);
}

fn given(stack: &Stack) -> Vec<String> {
    let calls = stack.calls(TURN);
    let id = |call: &Value| call["user_entry_id"].as_str().unwrap().to_string();
    calls.iter().map(id).collect()
}

/// Two messages wait behind a running turn, the harness starts again, and the
/// turn ends.
async fn restarted() -> Stack {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    for (text, key) in [("running", "k0"), ("first", "k1"), ("second", "k2")] {
        write(&stack, text, key).await;
    }
    assert_eq!(hold_at_boot(&stack.deps).await.unwrap().len(), 2);
    end(&stack).await;
    stack
}

// Prevents: the end of the turn the restart cut starting what was queued.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_starts_no_held_message() {
    let stack = restarted().await;

    assert_eq!(given(&stack), ["e_idem_k0"]);
    assert_eq!(held(&stack).await, 2);
    assert_eq!(stack.record("s1").await.status, TurnStatus::Completed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_starts_the_first_and_the_next_follows() {
    let stack = restarted().await;
    let request = || ResumeQueuedRequest {
        session_id: "s1".into(),
    };

    assert_eq!(resume(&stack.deps, request()).await.unwrap().resumed, 2);

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    assert_eq!(resume(&stack.deps, request()).await.unwrap().resumed, 0);
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1", "e_idem_k2"]);
}

// Prevents: Resume writing the messages into the chat as failed when the
// other harness has not come back yet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resume_without_the_other_harness_changes_nothing() {
    let stack = restarted()
        .await
        .with_registry(&["acp-fake::harness::describe"])
        .await;
    let session_id = "s1".into();

    let refused = resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap_err();

    assert_eq!(
        refused.rejected_code().as_deref(),
        Some("harness_unavailable")
    );
    assert_eq!(held(&stack).await, 2);
    assert_eq!(stack.appended("s1").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_persons_next_message_starts_at_once_and_they_follow() {
    let stack = restarted().await;

    write(&stack, "something else first", "k3").await;

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k3"]);
    assert_eq!(held(&stack).await, 0);
    end(&stack).await;
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k1", "e_idem_k2"]);
}

// Prevents: a message in the chat that no turn answers and Resume cannot find, because
// its turn could not be recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resume_whose_turn_cannot_be_recorded_can_be_pressed_again() {
    let stack = restarted().await;
    let press = || {
        let session_id = "s1".into();
        resume(&stack.deps, ResumeQueuedRequest { session_id })
    };
    stack.data.lock().unwrap().fail_record_swap = true;
    assert!(press().await.is_err());
    stack.data.lock().unwrap().fail_record_swap = false;
    assert_eq!(held(&stack).await, 2);
    // In the chat it would look sent, and nobody could take it out any more.
    assert_eq!(stack.appended("s1").len(), 1);

    assert_eq!(press().await.unwrap().resumed, 2);

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k2"]);
    assert_eq!(stack.appended("s1").len(), 3);
}

/// Waits until the worker was given `count` messages in all.
async fn given_in_time(stack: &Stack, count: usize) -> Vec<String> {
    for _ in 0..1_000 {
        if given(stack).len() >= count {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    given(stack)
}

fn stored_status(stack: &Stack) -> Value {
    stack.data.lock().unwrap().state[&(SCOPE.to_string(), "s1".to_string())]["status"].clone()
}

// Prevents: a chat that runs for ever and a message Resume releases into nothing, because
// the turn was recorded, nobody could tell, and no worker got it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_no_worker_has_ends_by_itself() {
    for (undo_fails, pressed_early) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let case = format!("undo fails: {undo_fails}, pressed early: {pressed_early}");
        let stack = restarted().await;
        let press = || {
            let session_id = "s1".into();
            resume(&stack.deps, ResumeQueuedRequest { session_id })
        };
        let broken = |on: bool| {
            let mut data = stack.data.lock().unwrap();
            data.lose_record_swap = on && !undo_fails;
            data.record_lost = false;
            data.fail_record_undo = on && undo_fails;
            data.fail_append = on && undo_fails;
        };
        broken(true);
        assert!(press().await.is_err(), "{case}");
        assert_eq!(stored_status(&stack), "running", "{case}");
        broken(false);
        assert_eq!(given(&stack), ["e_idem_k0"], "{case}");

        if pressed_early {
            press().await.unwrap();
        } else {
            for _ in 0..1_000 {
                if stored_status(&stack) != "running" {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(stored_status(&stack), "failed", "{case}");
            assert_eq!(held(&stack).await, 2, "{case}");
            assert_eq!(press().await.unwrap().resumed, 2, "{case}");
        }

        let given_now = given_in_time(&stack, 2).await;
        assert_eq!(given_now, ["e_idem_k0", "e_idem_k1"], "{case}");
        end(&stack).await;
        assert_eq!(given(&stack)[2..], ["e_idem_k2"], "{case}");
        let mut in_chat = stack.appended("s1");
        in_chat.retain(|entry| !entry["message"].is_null());
        assert_eq!(in_chat.len(), 3, "{case}");
    }
}

// Prevents: what waits behind such a turn waiting for good, because the answer to the
// write that ended it was lost too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_queue_goes_on_when_that_end_loses_its_answer_too() {
    let stack = restarted().await;
    stack.data.lock().unwrap().lose_record_swap = true;
    let session_id = "s1".into();
    let pressed = resume(&stack.deps, ResumeQueuedRequest { session_id }).await;
    assert!(pressed.is_err());
    // As a second press does while the turn looks like a running one.
    let at = stack.deps.cancels.tick(None);
    let released = crate::held_queue::release(&stack.deps, "s1", at).await;
    assert_eq!(released.unwrap().len(), 2);

    stack.data.lock().unwrap().record_lost = false;
    for _ in 0..1_000 {
        if stored_status(&stack) != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(stored_status(&stack), "failed");
    assert_eq!(given(&stack), ["e_idem_k0"]);
    {
        let mut data = stack.data.lock().unwrap();
        (data.lose_record_swap, data.record_lost) = (false, false);
    }

    assert_eq!(given_in_time(&stack, 2).await, ["e_idem_k0", "e_idem_k1"]);
    end(&stack).await;
    assert_eq!(given(&stack)[2..], ["e_idem_k2"]);
}

// Prevents: the same in the first turn of a chat: what was sent behind it waits for good,
// and the message sent again counts as taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_turn_no_worker_has_lets_the_next_message_go() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    stack.data.lock().unwrap().lose_record_swap = true;
    assert!(try_write(&stack, "first", "k0").await.is_err());
    assert_eq!(stored_status(&stack), "running");
    {
        let mut data = stack.data.lock().unwrap();
        (data.lose_record_swap, data.record_lost) = (false, false);
    }

    write(&stack, "second", "k1").await;

    assert_eq!(given_in_time(&stack, 1).await, ["e_idem_k1"]);
    write(&stack, "first", "k0").await;
    end(&stack).await;
    assert_eq!(given(&stack), ["e_idem_k1", "e_idem_k0"]);
}

// Prevents: a message that waits with no turn and no Resume, because the end of the turn
// before it could not write it into the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_the_end_of_a_turn_could_not_start_is_held() {
    let stack = Stack::new().await.with_fake_worker().await;
    foreign_session(&stack);
    write(&stack, "running", "k0").await;
    write(&stack, "first", "k1").await;
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    stack.data.lock().unwrap().fail_append = true;
    let ended = report(&stack.deps, report_req(done)).await;
    stack.data.lock().unwrap().fail_append = false;

    assert!(ended.is_err());
    assert_eq!(stack.record("s1").await.turn_id, turn_id);
    assert_eq!(held(&stack).await, 1);
    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();
    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1"]);
}

// Prevents: a message that went out twice because its row outlived its turn's start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_whose_turn_was_there_does_not_start_again() {
    let stack = restarted().await;
    let rows = crate::state::list_queued(&stack.deps.iii, "s1", 1000).await;
    let first = rows.unwrap().remove(0);
    let request = || ResumeQueuedRequest {
        session_id: "s1".into(),
    };
    resume(&stack.deps, request()).await.unwrap();
    // As if it could not be deleted then.
    let first = QueuedMessage {
        held: false,
        ..first
    };
    crate::state::enqueue_message(&stack.deps.iii, &first, 1000)
        .await
        .unwrap();

    end(&stack).await;

    assert_eq!(given(&stack), ["e_idem_k0", "e_idem_k1", "e_idem_k2"]);
    end(&stack).await;
    assert_eq!(given(&stack).len(), 3);
    assert!(queued_entries(&stack).await.is_empty());
}

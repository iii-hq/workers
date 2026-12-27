//! Messages that wait for the end of the turn (`options.after_turn`), and "Send now"
//! ([`crate::functions::send_queued`]), in iii's own loop.
use super::*;
use crate::functions::send_queued::{self, SendQueuedRequest, Sent};
use crate::turn_loop::drain_queued;

async fn write_later(stack: &Stack, text: &str, key: &str) -> SendResponse {
    let mut req = request("s", text, Some(key), None);
    let options = req.options.as_mut().unwrap();
    options.hold_on_restart = true;
    options.after_turn = true;
    Box::pin(handle_call(&stack.deps, req)).await.unwrap()
}

/// A chat with a running turn and `keys` waiting for its end.
async fn later(keys: &[&str]) -> Stack {
    let stack = waiting(&[]).await;
    for key in keys {
        assert_eq!(
            write_later(&stack, key, key).await.queued,
            Some(true),
            "{key}"
        );
    }
    stack
}

async fn send_now(stack: &Stack, key: &str) -> Sent {
    let req = SendQueuedRequest {
        session_id: "s".into(),
        entry_id: format!("e_idem_{key}"),
    };
    Box::pin(send_queued::handle(&stack.deps, req))
        .await
        .unwrap()
        .sent
}

async fn stopped(stack: &Stack) {
    let stop = json!({ "session_id": "s" });
    let stop: StopAndHoldRequest = serde_json::from_value(stop).unwrap();
    assert!(stop_and_hold(&stack.deps, stop).await.unwrap().held);
    step(stack, after_a_stop::FIRST).await;
}

/// What the running turn reads at its next step.
async fn next_step(stack: &Stack) {
    let session = stack.deps.session().await;
    drain_queued(&stack.deps, &session, "s").await.unwrap();
}

// Prevents: a message the person wanted to wait joining the running turn, and two of them
// answered as one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_waits_for_the_end_and_gets_a_turn() {
    let stack = later(&["a", "b"]).await;

    next_step(&stack).await;
    assert_eq!(transcript(&stack), ["old"]);

    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack), ["old", "a"]);
    assert_eq!(queue(&stack).await, ["b"]);
    let first = turn(&stack).await;
    assert_eq!(first.status, TurnStatus::Running);

    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack), ["old", "a", "b"]);
    assert_ne!(turn(&stack).await.turn_id, first.turn_id);

    end_turn(&stack.deps, "s").await;
    assert_eq!(turn(&stack).await.status, TurnStatus::Completed);
}

// Prevents: a waiting message keeping one that joins, or a sub-agent's report, from the
// running turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_joins_the_turn_passes_it() {
    let stack = later(&["a"]).await;
    write(&stack, "joins", "now").await;

    next_step(&stack).await;

    assert_eq!(transcript(&stack), ["old", "now"]);
    assert_eq!(queue(&stack).await, ["a"]);
}

// Prevents: a message sent with another model answered by the one before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn its_turn_runs_on_the_model_it_was_sent_with() {
    let stack = later(&["a"]).await;
    let before = turn(&stack).await.options.model;
    let mut req = request("s", "b", Some("b"), None);
    req.model = Some("another".into());
    req.options.as_mut().unwrap().after_turn = true;
    Box::pin(handle_call(&stack.deps, req)).await.unwrap();

    end_turn(&stack.deps, "s").await;
    assert_eq!(turn(&stack).await.options.model, before);
    end_turn(&stack.deps, "s").await;
    assert_eq!(turn(&stack).await.options.model, "another");
}

// Prevents: a waiting message that starts by itself after a Stop, or that a Stop writes
// into the chat without an answer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_holds_them_and_resume_goes_on_in_order() {
    let stack = later(&["a", "b"]).await;

    stopped(&stack).await;
    assert_eq!(queue(&stack).await, ["[a]", "[b]"]);
    assert!(after_a_stop::started(&stack).is_empty());

    resumed(&stack).await;
    assert_eq!(transcript(&stack).last().unwrap(), "a");
    assert_eq!(queue(&stack).await, ["b"]);
    end_turn(&stack.deps, "s").await;
    assert_eq!(transcript(&stack).last().unwrap(), "b");
}

// Prevents: "Send now" that only moves the message, or takes the others along.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_joins_the_running_turn_alone() {
    let stack = later(&["a", "b"]).await;

    assert_eq!(send_now(&stack, "b").await, Sent::Joined);
    next_step(&stack).await;

    assert_eq!(transcript(&stack), ["old", "b"]);
    assert_eq!(queue(&stack).await, ["a"]);
    // A second click, or another tab.
    assert_eq!(send_now(&stack, "b").await, Sent::Gone);
    assert_eq!(transcript(&stack), ["old", "b"]);
}

// Prevents: "Send now" in a stopped chat that sends the whole queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_starts_a_turn_and_the_others_stay_paused() {
    let stack = later(&["a", "b", "c"]).await;
    stopped(&stack).await;

    assert_eq!(send_now(&stack, "b").await, Sent::Started);

    assert_eq!(transcript(&stack).last().unwrap(), "b");
    assert_eq!(queue(&stack).await, ["[a]", "[c]"]);
    end_turn(&stack.deps, "s").await;
    assert_eq!(queue(&stack).await, ["[a]", "[c]"]);
    assert_eq!(turn(&stack).await.status, TurnStatus::Completed);
}

// Prevents: a message behind `/clear` read by the session before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_now_passes_a_clear() {
    let stack = later(&["a"]).await;
    write(&stack, "/clear", "clear").await;
    write_later(&stack, "b", "b").await;

    assert_eq!(send_now(&stack, "b").await, Sent::Joined);
    next_step(&stack).await;

    assert_eq!(transcript(&stack), ["old", "b"]);
    assert_eq!(queue(&stack).await, ["a", "clear"]);
}

//! Another model picked while messages wait ([`crate::functions::repick_queued`]), in a
//! session another harness runs.
use super::*;
use crate::functions::repick_queued::{self, RepickQueuedRequest};
use crate::held_queue::{ResumeQueuedRequest, resume};

/// A message that waits for the end of the turn, sent on the model `slow`. `follows`: that
/// is the conversation's, not its own.
async fn on_slow(stack: &Stack, key: &str, follows: bool) {
    let req = request(json!({
        "session_id": "s1", "message": key, "idempotency_key": key,
        "model": "slow", "provider": "old",
        "options": { "after_turn": true, "model_follows": follows, "thinking_level": "high",
            "metadata": { "fs_scope": { "root": "/work" } } },
    }));
    let sent = crate::functions::send::handle_call(&stack.deps, req).await;
    assert_eq!(sent.unwrap().queued, Some(true), "{key}");
}

/// The person picks something in the composer.
async fn pick(stack: &Stack, picked: Value) -> Result<usize, HarnessError> {
    let mut req = picked;
    req["session_id"] = json!("s1");
    let req: RepickQueuedRequest = serde_json::from_value(req).unwrap();
    let answer = repick_queued::handle(&stack.deps, req).await;
    answer.map(|answer| answer.changed)
}

fn quick() -> Value {
    json!({ "model": "quick", "provider": "new", "thinking_level": "low", "provider_options": {} })
}

/// The running turn ends.
async fn end(stack: &Stack) {
    let turn_id = stack.record("s1").await.turn_id;
    let done = json!({ "session_id": "s1", "turn_id": turn_id, "kind": "completed" });
    assert!(report(&stack.deps, report_req(done)).await.unwrap().ok);
}

/// A running turn, with a message that follows and one with a model of its own behind it.
async fn running() -> Stack {
    let stack = steering_harness().await;
    send_text(&stack, "read the files", "k0").await;
    on_slow(&stack, "k1", true).await;
    on_slow(&stack, "k2", false).await;
    stack
}

// Prevents: a waiting message that runs on the model the person has left, one with a model
// of its own that loses it, and a pick that changes anything else of a send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_that_follows_runs_on_the_model_picked_since() {
    let stack = running().await;
    let before = queued(&stack).await;

    assert_eq!(pick(&stack, quick()).await.unwrap(), 1);

    let opts = TurnOpts {
        model: Some("quick".into()),
        provider: Some("new".into()),
        thinking_level: Some(ThinkingLevel::Low),
        ..before[0].turn_opts.clone().unwrap()
    };
    let follows = QueuedMessage {
        turn_opts: Some(opts),
        ..before[0].clone()
    };
    assert_eq!(queued(&stack).await, [follows, before[1].clone()]);

    end(&stack).await;
    end(&stack).await;
    let turns = stack.calls(TURN);
    assert_eq!(turns.len(), 3);
    assert_eq!(turns[1]["user_entry_id"], "e_idem_k1");
    assert_eq!(turns[1]["model"], "quick");
    assert_eq!(turns[1]["provider"], "new");
    assert_eq!(turns[1]["thinking_level"], "low");
    assert_eq!(turns[1]["cwd"], "/work");
    assert_eq!(turns[2]["user_entry_id"], "e_idem_k2");
    assert_eq!(turns[2]["model"], "slow");
    assert_eq!(turns[2]["thinking_level"], "high");
}

// Prevents: a paused queue that goes back to the model at its limit with Resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_one_goes_on_with_it_after_resume() {
    let stack = running().await;
    crate::held_queue::hold_at_boot(&stack.deps).await.unwrap();
    end(&stack).await;
    assert_eq!(stack.calls(TURN).len(), 1);

    assert_eq!(pick(&stack, quick()).await.unwrap(), 1);
    assert!(queued(&stack).await.iter().all(|row| row.held));
    let session_id = "s1".into();
    resume(&stack.deps, ResumeQueuedRequest { session_id })
        .await
        .unwrap();

    let turns = stack.calls(TURN);
    assert_eq!(turns[1]["user_entry_id"], "e_idem_k1");
    assert_eq!(turns[1]["model"], "quick");
}

// Prevents: a message for one agent that is given another agent's model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_agents_model_changes_nothing() {
    let stack = running().await;
    let before = queued(&stack).await;

    for harness in ["iii", "acp-fake"] {
        let mut elsewhere = quick();
        elsewhere["harness"] = json!(harness);
        let refused = pick(&stack, elsewhere).await.unwrap_err();
        let code = refused.rejected_code();
        assert_eq!(code.as_deref(), Some("harness_mismatch"), "{harness}");
    }

    assert_eq!(queued(&stack).await, before);
}

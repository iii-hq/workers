//! `harness::on-session-finished` and `waits_for` over the mock of
//! `ext_turn_tests.rs`: `s1` ended its turn and waits for one thing, `watcher`
//! observes its end. Each end has to be told when that thing ends, long before
//! [`LOOK_AGAIN_MS`].
use super::*;
use crate::bindings::Binding;
use crate::functions::ext_turn::tests::{Stack, foreign_session, report_req, start};
use crate::functions::ext_turn::{self, ExtTurnRecord, swap_record};
use crate::types::turn::TurnStatus;

/// `s1` with its turn over, and that turn.
async fn ended() -> (Stack, String) {
    let stack = Stack::new().await.with_switch_workers().await;
    foreign_session(&stack);
    let turn = start(&stack, "hello").await;
    let report = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed" });
    ext_turn::report(&stack.deps, report_req(report))
        .await
        .unwrap();
    (stack, turn)
}

/// `s1` waits for `what`, and its watcher, there from now on, hears nothing.
async fn waits(stack: &Stack, what: WaitsFor) {
    follow_observers(&stack.deps);
    stack.deps.finished.add("s1", "watcher");
    tell(&stack.deps, "s1", None).await;
    assert_eq!(waits_for(&stack.deps, "s1").await.unwrap(), Some(what));
    assert_eq!(stack.calls(ON_SESSION_FINISHED_FN), Vec::<Value>::new());
}

/// The watcher was told, once, that `s1` finished with `turn`.
async fn told_at_once(stack: &Stack, turn: &str) {
    for _ in 0..300 {
        if !stack.calls(ON_SESSION_FINISHED_FN).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // Whatever else looks now finds that it was told.
    tell(&stack.deps, "s1", None).await;
    let told = stack.calls(ON_SESSION_FINISHED_FN);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["turn_id"], turn);
    assert_eq!(told[0]["outcome"], "finished");
    assert_eq!(waits_for(&stack.deps, "s1").await.unwrap(), None);
}

async fn store(stack: &Stack, binding: &Binding) {
    crate::state::cas_binding(&stack.deps.iii, None, binding, 1000)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dismissed_question_ends_the_wait() {
    let (stack, turn) = ended().await;
    let ask = json!({ "questions": [{ "header": "Builds", "question": "How?",
        "options": [{ "label": "Isolate" }, { "label": "Allow-list" }] }] });
    let ask = serde_json::from_value(ask).unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    waits(&stack, WaitsFor::Answer).await;
    let dismiss = json!({ "session_id": "s1", "question_id": "q1", "by": { "channel": "chat" } });
    crate::ask_store::dismiss(&stack.deps, serde_json::from_value(dismiss).unwrap())
        .await
        .unwrap();
    told_at_once(&stack, &turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_taken_back_ends_the_wait() {
    let (stack, turn) = ended().await;
    let row = json!({ "id": "row", "session_id": "s1", "entry_id": "e_later", "queued_at": 1,
        "message": AgentMessage::user_text("later") });
    let row = serde_json::from_value(row).unwrap();
    crate::state::enqueue_message(&stack.deps.iii, &row, 1000)
        .await
        .unwrap();
    waits(&stack, WaitsFor::Queue).await;
    let unqueue = json!({ "session_id": "s1", "entry_id": "e_later" });
    let unqueue = serde_json::from_value(unqueue).unwrap();
    let done = crate::functions::send::unqueue(&stack.deps, unqueue).await;
    assert!(done.unwrap().removed);
    told_at_once(&stack, &turn).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removed_observer_ends_the_wait() {
    let (stack, turn) = ended().await;
    store(&stack, &tests::binding(true, 0)).await;
    waits(&stack, WaitsFor::Observer).await;
    let bindings = stack.deps.bindings().await;
    bindings.delete("sub_1").await.unwrap();
    told_at_once(&stack, &turn).await;
}

/// Its report comes only when it fails, so its good end says nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_silent_sub_agent_ends_the_wait() {
    use crate::child_report::{Mode, tests::report_binding};
    let (stack, turn) = ended().await;
    let running = ExtTurnRecord {
        session_id: "child".into(),
        turn_id: "t_child".into(),
        parent_session_id: Some("s1".into()),
        status: TurnStatus::Running,
        ..stack.record("s1").await
    };
    assert!(
        swap_record(&stack.deps, None, Some(&running))
            .await
            .unwrap()
    );
    store(
        &stack,
        &report_binding("cr_1", "s1", "child", Mode::Failures),
    )
    .await;
    waits(&stack, WaitsFor::Subagent).await;
    let over = ExtTurnRecord {
        status: TurnStatus::Completed,
        ..running.clone()
    };
    let swapped = swap_record(&stack.deps, Some(&running), Some(&over)).await;
    assert!(swapped.unwrap());
    crate::child_report::on_foreign_completed(&stack.deps, &over, true);
    told_at_once(&stack, &turn).await;
}

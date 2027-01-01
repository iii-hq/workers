//! The confirmation a move needs from approval-gate.
use super::tests::{asked, move_now, on, pick, send, two_goes_its_own_way, untouched};
use super::{SET_MODE_FN, call};
use crate::functions::ext_turn::tests::Stack;
use crate::functions::pending_handover::{PENDING_KEY, SCOPE};
use crate::functions::switch;
use crate::types::message::AgentMessage;
use serde_json::{Value, json};

const READ: &str = "approval::confirmed-move";
const RELEASE: &str = "acp-fake::harness::release";

async fn manual() -> Stack {
    let stack = on("manual").await;
    two_goes_its_own_way(&stack);
    stack
}

async fn question(stack: &Stack) -> Value {
    let refusal = move_now(stack, Value::Null).await.unwrap_err();
    assert_eq!(refusal["reason"], "needs_yes");
    refusal["needs_yes"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmation_is_taken_once_just_before_release() {
    let stack = manual().await;
    let q = question(&stack).await;
    stack.confirm_move("acp-two", &q);
    stack.data.lock().unwrap().release = json!({"status":"busy", "reason":"turn"});
    let refusal = move_now(&stack, Value::Null).await.unwrap_err();
    assert_eq!(refusal["reason"], "agent_busy");
    assert_eq!(question(&stack).await, q);
    assert_eq!(stack.calls(RELEASE).len(), 1);
    assert!(stack.calls("session::set-harness").is_empty());
    let data = stack.data.lock().unwrap();
    let pos = data
        .calls
        .iter()
        .position(|(name, _)| name == RELEASE)
        .unwrap();
    let (name, payload) = &data.calls[pos - 1];
    assert_eq!(name, READ);
    assert_eq!(
        payload,
        &json!({"session_id":"s1", "to":"acp-two", "end":true})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmation_that_ends_before_release_keeps_both_agents_where_they_are() {
    for picked in [false, true] {
        let stack = manual().await;
        let q = if picked {
            pick(&stack, json!({})).await;
            asked(&stack)
        } else {
            question(&stack).await
        };
        stack.confirm_move("acp-two", &q);
        stack.data.lock().unwrap().at_take = Some(Value::Null);
        if picked {
            let refused = send(&stack).await.unwrap_err();
            assert_eq!(refused["needs_yes"], q);
        } else {
            assert_eq!(question(&stack).await, q);
        }
        assert_eq!(stack.calls(READ).last().unwrap()["end"], true);
        untouched(&stack);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sentence_must_still_match_at_release() {
    let stack = manual().await;
    let q = question(&stack).await;
    stack.confirm_move("acp-two", &q);
    {
        let mut data = stack.data.lock().unwrap();
        let mut replacement = data.move_answer.clone();
        replacement["answer"]["sentence"] = json!("Another sentence.");
        data.at_take = Some(replacement);
    }
    assert_eq!(question(&stack).await, q);
    assert_eq!(stack.calls(READ).last().unwrap()["end"], true);
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmation_has_to_match_the_chat_agent_question_sentence_and_mode() {
    let stack = manual().await;
    let q = question(&stack).await;
    stack.confirm_move("acp-two", &q);
    stack.data.lock().unwrap().move_answer["session_id"] = json!("s2");
    assert_eq!(question(&stack).await, q);
    stack.confirm_move("acp-three", &q);
    assert_eq!(question(&stack).await, q);
    for (field, value) in [
        ("question_id", json!("another")),
        ("sentence", json!("A different sentence.")),
        ("mode", json!("auto")),
        ("until", json!(AgentMessage::now_ms())),
    ] {
        stack.confirm_move("acp-two", &q);
        stack.data.lock().unwrap().move_answer["answer"][field] = value;
        assert_eq!(question(&stack).await, q);
    }
    assert!(stack.calls(READ).iter().all(|p| p["end"].is_null()));
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_immediate_move_accepts_at_most_ten_minutes_even_for_a_pick() {
    let stack = manual().await;
    pick(&stack, json!({})).await;
    let q = asked(&stack);
    stack.confirm_move("acp-two", &q);
    {
        let mut data = stack.data.lock().unwrap();
        let at = AgentMessage::now_ms() - 601_000;
        data.move_answer["answer"]["confirmed_at"] = json!(at);
        data.move_answer["answer"]["until"] = json!(at + 86_400_000);
    }
    let now = question(&stack).await;
    assert_eq!(now["id"], q["id"]);
    assert_eq!(now["valid_for_ms"], 600_000);
    assert_eq!(q["valid_for_ms"], 86_400_000);
    untouched(&stack);
    send(&stack).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().harness, "acp-two");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setting_the_same_mode_ends_the_confirmation_of_a_pick() {
    let stack = manual().await;
    pick(&stack, json!({})).await;
    let q = asked(&stack);
    stack.confirm_move("acp-two", &q);
    pick(&stack, json!({})).await;
    assert!(stack.data.lock().unwrap().metadata[PENDING_KEY]["needs_yes"].is_null());
    call(
        &stack.deps,
        SET_MODE_FN,
        json!({"session_id":"s1","mode":"manual"}),
        1000,
    )
    .await
    .unwrap();
    assert_eq!(send(&stack).await.unwrap_err()["needs_yes"], q);
    assert_eq!(asked(&stack), q);
    assert!(stack.calls(RELEASE).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_pick_needs_the_gates_answer() {
    let stack = manual().await;
    pick(&stack, json!({})).await;
    let q = asked(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        let mut pick = data.metadata[PENDING_KEY].clone();
        pick.as_object_mut().unwrap().remove("needs_yes");
        data.metadata[PENDING_KEY] = pick.clone();
        data.state.insert(
            (SCOPE.into(), "s1".into()),
            json!({"pick":pick,"yes":q["id"]}),
        );
    }
    assert_eq!(send(&stack).await.unwrap_err()["needs_yes"], q);
    assert_eq!(asked(&stack), q);
    untouched(&stack);
    stack.confirm_move("acp-two", &q);
    send(&stack).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().harness, "acp-two");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_must_answer_before_a_pick_or_a_move() {
    for (answer, reason, message) in [
        (
            "missing",
            "confirmation_unavailable",
            "Update approval-gate, then move the chat.",
        ),
        (
            "invalid",
            "confirmation_unread",
            "approval-gate didn't answer. Try moving the chat again in a moment.",
        ),
        (
            "hang",
            "confirmation_unread",
            "approval-gate didn't answer. Try moving the chat again in a moment.",
        ),
    ] {
        let stack = manual().await;
        stack.data.lock().unwrap().move_answer = json!(answer);
        for when in [Value::Null, json!("next_message")] {
            let req = json!({"session_id":"s1", "harness":"acp-two", "when":when});
            let err = switch::handle(&stack.deps, serde_json::from_value(req).unwrap())
                .await
                .unwrap_err();
            let body: Value = serde_json::from_str(&err.to_string()).unwrap();
            assert_eq!(body["reason"], reason);
            assert_eq!(body["message"], message);
        }
        assert!(stack.data.lock().unwrap().metadata[PENDING_KEY].is_null());
        untouched(&stack);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn losing_the_gates_answer_at_release_keeps_the_pick_and_message() {
    let stack = manual().await;
    pick(&stack, json!({})).await;
    let q = asked(&stack);
    stack.confirm_move("acp-two", &q);
    stack.data.lock().unwrap().at_take = Some(json!("hang"));
    assert_eq!(
        send(&stack).await.unwrap_err()["reason"],
        "confirmation_unread"
    );
    assert_eq!(asked(&stack), q);
    untouched(&stack);
}

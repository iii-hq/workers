//! A chat that comes to iii from another agent, over the mock of
//! `switch_tests.rs`: `acp-fake` has the chat.
use super::*;
use crate::config::{DefaultModel, WorkerConfig};
use crate::functions::ext_turn;
use crate::functions::ext_turn::tests::{Stack, request};
use crate::functions::pending_handover::PENDING_KEY;
use crate::functions::send::handle_call;
use crate::functions::switch::handle as switch;
use crate::functions::switch::tests::{finished_turn, iii_stack, lines, moved_line, switch_stack};

async fn move_to(stack: &Stack, harness: &str) {
    let req = json!({"session_id": "s1", "harness": harness});
    let answer = switch(&stack.deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
    assert_eq!(answer.to, harness);
    assert_eq!(stack.data.lock().unwrap().harness, harness);
}
async fn pick_iii(stack: &Stack, model: Option<&str>) {
    let req = json!({"session_id": "s1", "harness": "iii", "when": "next_message",
        "model": model, "thinking_level": model.map(|_| "high")});
    switch(&stack.deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
}
fn metadata(stack: &Stack) -> Value {
    stack.data.lock().unwrap().metadata.clone()
}
fn set_metadata(stack: &Stack, metadata: Value) {
    stack.data.lock().unwrap().metadata = metadata;
}
/// What new chats start with on this engine.
async fn new_chats_start_with(stack: &Stack, model: &str) {
    let config = WorkerConfig {
        session_timeout_ms: 1000,
        default_model: Some(DefaultModel {
            model: model.into(),
            thinking_level: Some("low".into()),
        }),
        ..Default::default()
    };
    *stack.deps.config.write().await = std::sync::Arc::new(config);
}
/// A person's message from a client that names no agent and no model.
async fn send(stack: &Stack, text: &str) -> Result<super::super::send::SendResponse, HarnessError> {
    let req = json!({"session_id": "s1", "message": text, "idempotency_key": text});
    handle_call(&stack.deps, request(req)).await
}
fn iii_turn(stack: &Stack) -> Value {
    let key = (crate::state::TURN_SCOPE.to_string(), "s1".to_string());
    let data = stack.data.lock().unwrap();
    data.state.get(&key).cloned().unwrap_or_default()
}
/// The model, the provider and the effort of iii's turn.
fn runs_on(stack: &Stack) -> [Value; 3] {
    let turn = iii_turn(stack);
    ["model", "provider", "thinking_level"].map(|key| turn["options"][key].clone())
}
/// Where the transcript has the line of the move, and the message `text`.
fn line_and(stack: &Stack, text: &str) -> (Option<usize>, Option<usize>) {
    let entries = stack.appended("s1");
    let line = |e: &Value| e["message"]["custom_type"] == "harness_switch";
    let message = |e: &Value| e["message"]["content"][0]["text"] == text;
    (
        entries.iter().position(line),
        entries.iter().position(message),
    )
}

// Prevents: a chat that cannot come to iii, or that comes with another agent's
// model, or with a profile it does not run as.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_of_another_agent_comes_to_iii_and_starts_on_the_default_model() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    new_chats_start_with(&stack, "anthropic::haiku").await;
    set_metadata(
        &stack,
        json!({"model": "acp-fake::old", "thinking_level": "high", "owner": "u_1",
            "agent_profile": {"id": "reviewer"}, "skills": ["review"], "fs_scope": {"root": "/work"}}),
    );
    move_to(&stack, "iii").await;
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    let left = ext_turn::get_record(&stack.deps, "s1").await.unwrap();
    assert!(
        left.is_none(),
        "the old agent's turn is no longer the chat's"
    );
    let now = metadata(&stack);
    assert_eq!(
        (&now["model"], &now["thinking_level"], &now["owner"]),
        (&json!("anthropic::haiku"), &json!("low"), &json!("u_1"))
    );
    for key in CHOSEN_HERE {
        assert_eq!(now[key], Value::Null, "{key}");
    }
    let line = moved_line(&stack);
    assert_eq!(
        line["message"],
        "Handing over from Fake (acp-fake::old) to iii."
    );
    assert_eq!((&line["to"], &line["now"]), (&json!("iii"), &json!("iii")));

    // iii has no turn to go by: the first message runs on what the chat has.
    let sent = send(&stack, "go on").await.unwrap();
    assert_eq!(iii_turn(&stack)["turn_id"], sent.turn_id);
    assert_eq!(
        runs_on(&stack),
        [json!("haiku"), json!("anthropic"), json!("low")]
    );
    let folder = &iii_turn(&stack)["options"]["metadata"]["fs_scope"]["root"];
    assert_eq!(folder, "/work");
    let (line, message) = line_and(&stack, "go on");
    assert!(line.unwrap() < message.unwrap());
    let line = moved_line(&stack);
    assert_eq!(
        line["message"],
        "Handing over from Fake (acp-fake::old) to iii (haiku)."
    );
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);
}

// Prevents: a client that names a model and no agent, as the terminal client
// does, unable to send in a chat nobody knows a model of iii's for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_the_message_names_counts_when_none_is_known() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    set_metadata(&stack, json!({}));
    move_to(&stack, "iii").await;
    assert_eq!(metadata(&stack)["model"], Value::Null);
    let send = json!({"session_id": "s1", "message": "go on", "idempotency_key": "k",
        "model": "opus-5", "provider": "anthropic", "options": {"thinking_level": "high"}});
    handle_call(&stack.deps, request(send)).await.unwrap();
    assert_eq!(
        runs_on(&stack),
        [json!("opus-5"), json!("anthropic"), json!("high")]
    );
}

// Prevents: a chat that comes back to iii on a model it never had there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_comes_back_runs_on_what_it_last_had_in_iii() {
    let chosen = json!({"model": "anthropic::opus-5", "thinking_level": "high", "speed": "fast"});
    for (before, expected) in [
        (chosen.clone(), chosen),
        // No client has chosen one: the last turn's.
        (json!({}), json!({"model": "opus-5"})),
    ] {
        let stack = iii_stack(json!({})).await;
        new_chats_start_with(&stack, "anthropic::haiku").await;
        set_metadata(&stack, before);
        move_to(&stack, "acp-two").await;
        set_metadata(&stack, {
            let mut there = metadata(&stack);
            there["model"] = json!("acp-two::big");
            there
        });
        move_to(&stack, "iii").await;
        let now = metadata(&stack);
        for key in RUNS_ON {
            assert_eq!(now[key], expected[key], "{key}");
        }
        let past = now[PAST_KEY].as_array().unwrap().clone();
        assert_eq!(past.len(), 2);
        assert_eq!(
            (&past[0]["harness"], &past[1]["harness"]),
            (&json!("iii"), &json!("acp-two"))
        );
    }
}

// Prevents: a profile, instructions or skills that are gone without a word when a
// chat is back in iii, and a chat told so that never had any there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_is_back_says_what_did_not_come_back() {
    let chosen = json!({"agent_profile": {"id": "reviewer", "name": "Reviewer"},
        "system_prompt": {"choice": "custom"}, "skills": ["review"]});
    let stack = iii_stack(json!({})).await;
    set_metadata(&stack, chosen.clone());
    move_to(&stack, "acp-two").await;
    move_to(&stack, "iii").await;
    let back = lines(&stack, "harness_switch").pop().unwrap();
    assert_eq!(
        back["not_brought_back"],
        json!({"kinds": ["profile", "skills"], "profile": "Reviewer"})
    );
    assert_eq!(
        back["message"],
        "Handing over from Two to iii. Chosen in iii before and not brought back: the profile Reviewer and the skills."
    );
    assert_eq!(back["left_behind"], Value::Null);

    let been = |more: Value| {
        let mut metadata = more.as_object().unwrap().clone();
        metadata.insert(
            PAST_KEY.into(),
            json!([{"harness": "iii"}, {"harness": "acp-two"}]),
        );
        not_brought_back(&metadata).map(|back| back.kinds)
    };
    assert_eq!(been(json!({"agent_profile": {"id": "default"}})), None);
    assert_eq!(been(json!({"skills": []})), None);
    let own = Some(vec!["instructions".to_string()]);
    assert_eq!(been(json!({"system_prompt": {"choice": "custom"}})), own);
    assert_eq!(not_brought_back(chosen.as_object().unwrap()), None);
}

// Prevents: a turn of iii's from before the other agent, left behind by a failed
// removal, that decides what the chat runs on when it is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leftover_turn_does_not_speak_for_a_chat_that_is_back() {
    let stack = iii_stack(json!({})).await;
    stack.data.lock().unwrap().fail_turn_delete = true;
    move_to(&stack, "acp-two").await;
    assert_eq!(iii_turn(&stack)["turn_id"], "t_iii");
    // It can't be removed now either: the chat stays.
    let req = json!({"session_id": "s1", "harness": "iii"});
    let refused = switch(&stack.deps, serde_json::from_value(req).unwrap()).await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("earlier turn in iii"), "{refused}");
    assert_eq!(stack.data.lock().unwrap().harness, "acp-two");
    stack.data.lock().unwrap().fail_turn_delete = false;
    move_to(&stack, "iii").await;
    assert_eq!(iii_turn(&stack), Value::Null);
}

// Prevents: a message that goes to the old agent, or to iii on that agent's
// model, and one that starts two turns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_next_message_brings_the_chat_to_iii_on_the_picked_model() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    pick_iii(&stack, Some("anthropic::opus-5")).await;
    assert_eq!(metadata(&stack)[PENDING_KEY]["name"], "iii");
    let from_a_phone = json!({"session_id": "s1", "message": "go on", "idempotency_key": "k",
        "model": "old", "provider": "acp-fake", "options": {"thinking_level": "low",
            "provider_options": {"acp-fake": {"reasoning_effort": "low"}}}});
    let sent = handle_call(&stack.deps, request(from_a_phone.clone()))
        .await
        .unwrap();
    assert_eq!(stack.data.lock().unwrap().harness, "iii");
    assert_eq!(iii_turn(&stack)["turn_id"], sent.turn_id);
    assert_eq!(
        runs_on(&stack),
        [json!("opus-5"), json!("anthropic"), json!("high")]
    );
    assert_eq!(iii_turn(&stack)["options"]["provider_options"], Value::Null);
    assert_eq!(metadata(&stack)[PENDING_KEY], Value::Null);
    let (line, message) = line_and(&stack, "go on");
    assert!(line.unwrap() < message.unwrap());
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 1);

    let again = handle_call(&stack.deps, request(from_a_phone))
        .await
        .unwrap();
    assert_eq!(again.turn_id, sent.turn_id);
    assert_eq!(again.deduplicated, Some(true));
}

// Prevents: a chat that has come to iii with a message nothing can run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_for_iii_without_any_model_leaves_the_chat_where_it_is() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    pick_iii(&stack, None).await;
    let refused = send(&stack, "go on").await.unwrap_err();
    let refused: Value = serde_json::from_str(&refused.to_string()).unwrap();
    assert_eq!(refused["code"], "no_model");
    assert_eq!(stack.data.lock().unwrap().harness, "acp-fake");
    assert_eq!(metadata(&stack)[PENDING_KEY]["harness"], "iii");
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    assert_eq!(line_and(&stack, "go on"), (None, None));

    new_chats_start_with(&stack, "anthropic::haiku").await;
    send(&stack, "go on").await.unwrap();
    assert_eq!(runs_on(&stack)[0], "haiku");
}

// Prevents: a turn of iii's in a chat whose transcript does not say where the
// other agent's part ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iii_starts_no_turn_above_the_line_of_the_move() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    new_chats_start_with(&stack, "anthropic::haiku").await;
    stack.data.lock().unwrap().fail_append = true;
    move_to(&stack, "iii").await;
    assert_eq!(line_and(&stack, "go on"), (None, None));
    let refused = send(&stack, "go on").await.unwrap_err();
    assert!(
        refused.to_string().contains("the line that says so"),
        "{refused}"
    );
    assert_eq!(iii_turn(&stack), Value::Null);
    stack.data.lock().unwrap().fail_append = false;
    send(&stack, "go on").await.unwrap();
    let (line, message) = line_and(&stack, "go on");
    assert!(line.unwrap() < message.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_default_model_set_after_the_move_counts() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    set_metadata(&stack, json!({}));
    move_to(&stack, "iii").await;
    let refused = send(&stack, "go on").await.unwrap_err();
    assert!(refused.to_string().contains("without `model`"), "{refused}");
    new_chats_start_with(&stack, "anthropic::haiku").await;
    send(&stack, "go on").await.unwrap();
    assert_eq!(runs_on(&stack)[0], "haiku");
}

//! What a hook tells another harness's agent with a message
//! (`hooks/prompt_note.rs`), over the mock engine of `ext_turn_tests.rs`.
use super::*;
use crate::functions::harnesses::{Route, resolve_route};
use crate::hooks::ON_PRE_PROMPT_FN;

const MEMORY: &str = "memory::note";
const TURN: &str = "acp-fake::harness::turn";

/// A chat of `acp-fake`, which takes `notes` or doesn't, whose pre-prompt hook
/// has one observer that answers `answer`.
async fn stack(takes_it: bool, answer: Value) -> Stack {
    let observers = json!([{ "id": "memory", "target": MEMORY, "args": { "timeout_ms": 200 } }]);
    let functions = ["describe", "turn", "steer"].map(|name| format!("acp-fake::harness::{name}"));
    let functions: Vec<_> = functions.iter().map(String::as_str).collect();
    let stack = Stack::with_hooks(ON_PRE_PROMPT_FN, observers)
        .await
        .with_registry(&functions)
        .await;
    foreign_session(&stack);
    let mut data = stack.data.lock().unwrap();
    let capabilities = json!({ "stop": true, "steer": true, "notes": takes_it });
    data.describe.insert(
        "acp-fake".into(),
        json!({ "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
            "capabilities": capabilities }),
    );
    data.hooks.insert(MEMORY.into(), answer);
    let taken = json!({ "accepted": true, "note": takes_it });
    data.hooks.insert(TURN.into(), taken);
    drop(data);
    stack
}

fn says(text: &str) -> Value {
    json!({ "mutations": { "append_messages": [
        { "role": "user", "content": [{ "type": "text", "text": text }] }
    ] } })
}

fn turn(stack: &Stack) -> Value {
    stack.calls(TURN).pop().unwrap()
}

/// The texts the chat keeps as a hook's.
fn kept(stack: &Stack) -> Vec<Value> {
    let appended = stack.calls("session::append");
    let notices = appended
        .iter()
        .filter(|entry| entry["custom"]["custom_type"] == crate::window::MODEL_NOTICE);
    notices
        .map(|entry| entry["custom"]["data"]["text"].clone())
        .collect()
}

// Prevents: a hook's words inside the person's message, and an agent told
// something that nobody who reads the chat can see.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hooks_text_goes_beside_the_message_and_stays_in_the_chat() {
    let stack = stack(true, says("Ana likes rye.")).await;
    let turn_id = start(&stack, "bake bread").await;

    let input = &stack.calls(MEMORY)[0];
    assert_eq!(input["point"], "pre_prompt");
    assert_eq!(input["harness"], "acp-fake");
    assert_eq!(input["turn_id"], json!(turn_id));
    assert_eq!(input["prompt"][0]["text"], "bake bread");
    assert!(input["prompt"][0]["entry_id"].is_string());

    let turn = turn(&stack);
    assert_eq!(turn["message"]["content"][0]["text"], "bake bread");
    let beside = turn["note"].as_str().unwrap();
    assert!(beside.contains("not from the person"), "{beside}");
    assert!(beside.ends_with("\nAna likes rye."), "{beside}");
    assert_eq!(kept(&stack), ["Ana likes rye."]);
}

// Prevents: a chat that shows a text its agent never got.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_its_agent_does_not_get_is_not_kept() {
    let taken = json!({ "accepted": true });
    // The worker refuses the turn; it takes the message as a card's answer.
    for answer in [json!("no agent here"), taken] {
        let stack = stack(true, says("Ana likes rye.")).await;
        stack.data.lock().unwrap().hooks.insert(TURN.into(), answer);
        start(&stack, "bake bread").await;
        assert!(turn(&stack)["note"].is_string());
        assert!(kept(&stack).is_empty());
    }
}

// Prevents: an observer's notification taken for the person's words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_sees_who_wrote_the_message_and_how_the_last_turn_ended() {
    let stack = stack(true, Value::Null).await;
    start(&stack, "bake bread").await;
    let origin = json!({ "notification": true });
    let stored = json!([{ "entry_id": "e_n", "origin": origin }]);
    let entries = stored.as_array().unwrap().clone();
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .insert("s1".into(), entries);
    let message: AgentMessage = serde_json::from_value(json!({
        "role": "user", "content": [{ "type": "text", "text": "orders are ready" }], "timestamp": 1
    }))
    .unwrap();
    let record = stack.record("s1").await;
    let mut stopped = record.clone();
    stopped.turn_id = "t_stopped".into();
    stopped.status = TurnStatus::Cancelled;
    let (stopped, until) = (Some(&stopped), Instant::now() + prompt_note::ASKED_FOR);
    prompt_note::ask(&stack.deps, &record, stopped, &message, "e_n", until).await;
    let asked = stack.calls(MEMORY);
    // Its agent may not have got what was said with that one.
    let previous = json!({ "turn_id": "t_stopped", "status": "cancelled" });
    assert_eq!(asked[1]["previous_turn"], previous);
    assert!(asked[0].get("previous_turn").is_none());
    assert!(asked[0]["prompt"][0].get("origin").is_none());
    assert_eq!(asked[1]["prompt"][0]["origin"], origin);
}

// Prevents: asking for a text that has nowhere to go, or that would change
// what a command means.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_is_asked_where_the_text_cannot_go() {
    let older = stack(false, says("Ana likes rye.")).await;
    start(&older, "bake bread").await;
    assert!(older.calls(MEMORY).is_empty());
    assert!(turn(&older).get("note").is_none());

    let command = stack(true, says("Ana likes rye.")).await;
    start(&command, "/status").await;
    assert!(command.calls(MEMORY).is_empty());

    let heading = stack(true, says("Ana likes rye.")).await;
    start(&heading, "# Bread for Sunday").await;
    assert_eq!(heading.calls(MEMORY).len(), 1);
}

// Prevents: a hook that hangs, fails or refuses holding up the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hook_that_says_nothing_of_use_stops_nothing() {
    let refusal = json!({ "decision": "deny", "reason": "no" });
    for answer in [json!(NO_REPLY), json!("crashed"), refusal, Value::Null] {
        let stack = stack(true, answer.clone()).await;
        start(&stack, "bake bread").await;
        assert_eq!(stack.calls(MEMORY).len(), 1, "{answer}");
        let turn = turn(&stack);
        assert_eq!(turn["message"]["content"][0]["text"], "bake bread");
        assert!(turn.get("note").is_none(), "{answer}");
        assert!(kept(&stack).is_empty(), "{answer}");
    }
}

// Prevents: a message handed over again with another text than the chat shows,
// or a second row for the same one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_handed_over_again_has_the_note_it_had() {
    let stack = stack(true, says("Ana likes rye.")).await;
    start(&stack, "bake bread").await;
    let first = turn(&stack);
    // The worker took it, and its agent ended before it got the message.
    let previous = stack.record("s1").await;
    assert_eq!(previous.undelivered_entry_id, previous.user_entry_id);
    let entry_id = previous.user_entry_id.clone().unwrap();
    let spelt = says("Ana likes spelt.");
    stack
        .data
        .lock()
        .unwrap()
        .hooks
        .insert(MEMORY.into(), spelt);
    let message = serde_json::from_value(first["message"].clone()).unwrap();
    let (route, _) = resolve_route(&stack.deps, None, Some("s1")).await.unwrap();
    let Route::Foreign(target) = route else {
        panic!("acp-fake runs the chat");
    };
    let again = Some((&message, entry_id.as_str(), None));
    launch(&stack.deps, &target, "s1", again, previous.opts())
        .await
        .unwrap();
    assert_eq!(turn(&stack)["note"], first["note"]);
    assert_eq!(stack.calls(MEMORY).len(), 1, "asked once");
}

// Prevents: a private value a person gave reaching another harness's agent, or
// the chat, in what a hook adds to a message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_has_no_private_value_in_it() {
    use crate::private_form::{Reader, clean_text, tests::KEY};
    for (fails, note) in [(false, Some("The key is [private].")), (true, None)] {
        let stack = stack(true, says(&format!("The key is {KEY}."))).await;
        stack.data.lock().unwrap().private = Some(KEY);
        // The harness knows from here on that something is stored.
        let heard = clean_text(&stack.deps, Reader::agent("s1"), KEY.into()).await;
        assert_eq!(heard, "[private]");
        stack.data.lock().unwrap().fail_scrub = fails;
        start(&stack, "which key?").await;
        let sent = turn(&stack);
        assert_eq!(sent["note"].as_str().is_some(), note.is_some(), "{sent}");
        assert!(note.is_none_or(|note| sent["note"].as_str().unwrap().contains(note)));
        assert!(!sent.to_string().contains(KEY), "{sent}");
        assert!(!json!(kept(&stack)).to_string().contains(KEY));
    }
}

// Prevents: a turn that waits for `secrets` because a hook had something to say.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_nobody_checks_in_time_holds_up_no_turn() {
    use crate::private_form::{Reader, clean_text, tests::KEY};
    let stack = stack(true, says(&format!("The key is {KEY}."))).await;
    start(&stack, "bake bread").await;
    let message: AgentMessage = serde_json::from_value(json!({
        "role": "user", "content": [{ "type": "text", "text": "which key?" }], "timestamp": 1
    }))
    .unwrap();
    let record = stack.record("s1").await;
    let entry_id = record.user_entry_id.clone().unwrap();
    stack.data.lock().unwrap().private = Some(KEY);
    clean_text(&stack.deps, Reader::agent("s1"), KEY.into()).await;
    let asks = || {
        let until = Instant::now() + Duration::from_millis(600);
        prompt_note::ask(&stack.deps, &record, None, &message, &entry_id, until)
    };
    assert!(asks().await.is_some());
    stack.data.lock().unwrap().silent_scrub = true;
    let started = Instant::now();
    assert!(asks().await.is_none());
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(stack.calls(MEMORY).len(), 3);
}

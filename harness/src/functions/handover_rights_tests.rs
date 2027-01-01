//! What a chat asks after a handover, over the mock of `switch_tests.rs`:
//! `acp-fake` has the chat, `acp-two` is the one it goes to.
use super::*;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::ext_turn::tests::{Stack, report_req, request, start};
use crate::functions::pending_handover::PENDING_KEY;
use crate::functions::send::handle_call;
use crate::functions::switch::handle as switch;
use crate::functions::switch::tests::{
    finished_turn, lines, moved_line, switch_stack, switch_stack_with_gate,
};

const NOT_MANUAL: &str =
    "Two doesn't follow this chat's Manual: what it does without asking is up to its own settings.";
const TO_MANUAL: &str = "This chat goes to Manual, because Fake asked for more than Full.";

/// `acp-two`, as one that asks as its own settings say.
pub(super) fn two_goes_its_own_way(stack: &Stack) {
    stack.data.lock().unwrap().describe.insert(
        "acp-two".into(),
        json!({"id": "acp-two", "name": "Two", "worker": "two", "state": "ready",
            "capabilities": {"switch_from": true, "switch_to": true}}),
    );
}
fn set_mode(stack: &Stack, mode: &str) {
    stack.data.lock().unwrap().approvals =
        json!({"mode": mode, "always_allow": [], "approved_always": []});
}
/// A chat of Fake's on `mode`, on an engine with an approval gate.
async fn on(mode: &str) -> Stack {
    let stack = switch_stack_with_gate(true).await;
    set_mode(&stack, mode);
    stack
}
fn mode_of(stack: &Stack) -> Value {
    stack.data.lock().unwrap().approvals["mode"].clone()
}
fn harness_of(stack: &Stack) -> Value {
    stack.data.lock().unwrap().harness.clone()
}
/// The pick as every client sees it.
fn shown(stack: &Stack) -> Value {
    stack.data.lock().unwrap().metadata[PENDING_KEY].clone()
}
/// The id of the question the pick shows.
fn asked(stack: &Stack) -> Value {
    let id = shown(stack)["needs_yes"]["id"].clone();
    assert!(id.is_string(), "nothing to say yes to");
    id
}
/// Moves the chat to `acp-two` now; `Err` is the refusal's body.
async fn move_now(stack: &Stack, confirmed: Value) -> Result<(), Value> {
    let req = json!({"session_id": "s1", "harness": "acp-two", "confirmed": confirmed});
    let moved = switch(&stack.deps, serde_json::from_value(req).unwrap()).await;
    moved.map(drop).map_err(body)
}
async fn pick(stack: &Stack, more: Value) {
    let mut req = json!({"session_id": "s1", "harness": "acp-two", "when": "next_message"});
    for (key, value) in more.as_object().unwrap() {
        req[key] = value.clone();
    }
    switch(&stack.deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
}
/// The person's message, from a client that knows nothing of any of this.
async fn send(stack: &Stack) -> Result<(), Value> {
    let req = json!({"session_id": "s1", "message": "go on", "idempotency_key": "k"});
    let sent = handle_call(&stack.deps, request(req)).await;
    sent.map(drop).map_err(body)
}
fn body(error: HarnessError) -> Value {
    let text = error.to_string();
    serde_json::from_str(&text).unwrap_or(json!(text))
}
/// The id of the yes that `answer` was refused for.
#[track_caller]
fn needs_yes(answer: Result<(), Value>, sentence: &str) -> Value {
    let refused = answer.unwrap_err();
    assert_eq!(
        (&refused["code"], &refused["reason"], &refused["message"]),
        (
            &json!("switch_refused"),
            &json!("needs_yes"),
            &json!(sentence)
        )
    );
    assert_eq!(refused["needs_yes"]["sentence"], sentence);
    refused["needs_yes"]["id"].clone()
}
/// The old agent has the chat and was never asked to let go.
#[track_caller]
fn untouched(stack: &Stack) {
    assert_eq!(harness_of(stack), "acp-fake");
    for call in [
        "acp-fake::harness::release",
        "approval::set-mode",
        "approval::clear-grants",
        "session::set-harness",
        "acp-two::harness::turn",
    ] {
        assert!(stack.calls(call).is_empty(), "{call}");
    }
    let entries = stack.appended("s1");
    let wrote = |entry: &Value| entry["message"]["content"][0]["text"] == "go on";
    assert!(!entries.iter().any(wrote), "the message was written");
}
/// Sends a message to `id`, and what its turn says about the chat's mode.
async fn says(stack: &Stack, id: &str) -> Value {
    let req = json!({"session_id": id, "message": "go on"});
    handle_call(&stack.deps, request(req)).await.unwrap();
    let data = stack.data.lock().unwrap();
    let mut calls = data.calls.iter().rev();
    let turn = calls.find(|(f, _)| f.ends_with("::harness::turn"));
    let (_, turn) = turn.unwrap();
    assert_eq!(turn["session_id"], id);
    turn["follow_chat_mode"].clone()
}
async fn end(stack: &Stack, turn: &str, status: &str) {
    let end = json!({"session_id": "s1", "turn_id": turn, "kind": "completed",
        "status": status, "earlier": "taken"});
    ext_turn::report(&stack.deps, report_req(end))
        .await
        .unwrap();
}

#[test]
fn what_a_handover_changes_is_a_yes_a_change_or_nothing() {
    use Asks::{More, NoMore, Unknown};
    use Mode::{Auto, Full, GateStopped, Manual, NoGate};
    let own = "what it does without asking is up to its own settings.";
    let rights = |follows, mode, asks| Rights {
        session_id: "s1".into(),
        from: "acp-codex".into(),
        from_name: "Codex".into(),
        to: "acp-opencode".into(),
        to_name: "OpenCode".into(),
        follows,
        mode,
        asks,
    };
    let manual =
        |mode: &str| format!("This chat goes to Manual, because Codex asked for more than {mode}.");
    let ignores = |mode: &str| format!("OpenCode doesn't follow this chat's {mode}: {own}");
    // One that follows the mode: only what the old agent asked beyond it counts.
    for (mode, asks, sentence, sets_manual) in [
        (Manual, NoMore, None, false),
        (Manual, Unknown, None, false),
        (Manual, More, None, true),
        (Auto, NoMore, None, false),
        (Auto, More, Some(manual("Auto")), true),
        (Full, NoMore, None, false),
        (Full, More, Some(manual("Full")), true),
    ] {
        let rights = rights(true, mode, asks);
        let case = format!("{mode:?} {asks:?}");
        assert_eq!(rights.sentence(), sentence, "{case}");
        assert_eq!(rights.sets_manual(), sets_manual, "{case}");
        assert_eq!(rights.question(), None, "{case}");
    }
    // On Full and Auto it may ask for less, and nobody knows what the old one did.
    for (mode, sentence) in [
        (
            Full,
            "Nobody can say whether Codex asked for more than this chat's Full. OpenCode follows the chat's mode, and Full lets it act without asking.",
        ),
        (
            Auto,
            "Nobody can say whether Codex asked for more than this chat's Auto. OpenCode follows the chat's mode, and on Auto it may act without asking.",
        ),
    ] {
        let question = rights(true, mode, Unknown).question().unwrap();
        assert_eq!(question.sentence, sentence);
    }
    // One that doesn't.
    for (mode, asks, sentence, sets_manual) in [
        (Manual, NoMore, Some(ignores("Manual")), false),
        (Manual, Unknown, Some(ignores("Manual")), false),
        (Auto, NoMore, Some(ignores("Auto")), false),
        (Auto, Unknown, Some(ignores("Auto")), false),
        (
            Auto,
            More,
            Some(format!("{} {}", manual("Auto"), ignores("Manual"))),
            true,
        ),
        (Full, NoMore, None, false),
        (
            Full,
            Unknown,
            Some(format!(
                "Nobody can say whether Codex asked for more than this chat's Full, and OpenCode doesn't follow the chat's mode: {own}"
            )),
            false,
        ),
        (
            Full,
            More,
            Some(format!("{} {}", manual("Full"), ignores("Manual"))),
            true,
        ),
    ] {
        let rights = rights(false, mode, asks);
        let case = format!("{mode:?} {asks:?}");
        assert_eq!(rights.sentence(), sentence, "{case}");
        assert_eq!(rights.sets_manual(), sets_manual, "{case}");
        let asked = rights.question().map(|question| question.sentence);
        assert_eq!(asked, sentence, "{case}");
    }
    // Without a gate there is no mode, so following it helps nobody.
    for follows in [true, false] {
        for (mode, asks, yes) in [
            (NoGate, NoMore, false),
            (NoGate, Unknown, true),
            (NoGate, More, true),
            (GateStopped, NoMore, true),
            (GateStopped, Unknown, true),
        ] {
            let rights = rights(follows, mode, asks);
            assert_eq!(rights.question().is_some(), yes, "{mode:?} {asks:?}");
            assert!(!rights.sets_manual(), "{mode:?} {asks:?}");
        }
        assert!(rights(follows, GateStopped, More).is_stuck());
        assert!(!rights(follows, NoGate, More).is_stuck());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_turn_says_that_the_mode_decides_until_one_got_through() {
    let stack = on("auto").await;
    let said = |harness: &str| -> Vec<Value> {
        let turns = stack.calls(&format!("{harness}::harness::turn"));
        let said = turns.iter().map(|turn| turn["follow_chat_mode"].clone());
        said.collect()
    };
    move_now(&stack, Value::Null).await.unwrap();
    // The agent read the chat, and then its turn failed or was stopped.
    for status in ["failed", "cancelled", "completed"] {
        let turn = start(&stack, "go on").await;
        end(&stack, &turn, status).await;
    }
    start(&stack, "and then").await;
    assert_eq!(
        said("acp-two"),
        [json!(true), json!(true), json!(true), Value::Null]
    );
    assert_eq!(said("acp-fake"), [Value::Null], "only after a handover");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_agent_that_does_not_follow_the_mode_is_told_nothing() {
    let stack = on("full").await;
    two_goes_its_own_way(&stack);
    move_now(&stack, Value::Null).await.unwrap();
    start(&stack, "go on").await;
    let turns = stack.calls("acp-two::harness::turn");
    assert_eq!(turns[0]["follow_chat_mode"], Value::Null);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_second_move_still_owes_the_first_agent_the_mode() {
    let stack = on("auto").await;
    move_now(&stack, Value::Null).await.unwrap();
    stack.data.lock().unwrap().fail_set_harness = true;
    let back = json!({"session_id": "s1", "harness": "acp-fake"});
    switch(&stack.deps, serde_json::from_value(back).unwrap())
        .await
        .unwrap_err();
    start(&stack, "go on").await;
    let turns = stack.calls("acp-two::harness::turn");
    assert_eq!(turns[0]["follow_chat_mode"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_of_a_chat_that_was_handed_over_is_owed_the_mode() {
    let stack = on("auto").await;
    // As `session::fork` makes one: with the metadata the source has then.
    let copy = |id: &str, from: &str| {
        let mut data = stack.data.lock().unwrap();
        let source = data.sessions.get(from).cloned();
        let source =
            source.unwrap_or_else(|| json!({"harness": data.harness, "metadata": data.metadata}));
        let copy = json!({"session_id": id, "forked_from": from, "harness": source["harness"],
            "metadata": source["metadata"]});
        data.sessions.insert(id.into(), copy);
    };
    copy("before", "s1");
    move_now(&stack, Value::Null).await.unwrap();
    copy("first", "s1");
    // The chat itself is told, and that settles nothing for its copies.
    let turn = start(&stack, "go on").await;
    end(&stack, &turn, "completed").await;
    assert_eq!(says(&stack, "s1").await, Value::Null);
    copy("copy_of_copy", "first");
    copy("later", "s1");
    for id in ["first", "copy_of_copy", "later"] {
        assert_eq!(says(&stack, id).await, true, "{id}");
    }
    assert_eq!(
        says(&stack, "before").await,
        Value::Null,
        "never handed over"
    );
    // Not to a harness that does not know the word, unless it can't say so.
    two_goes_its_own_way(&stack);
    copy("not_told", "first");
    assert_eq!(says(&stack, "not_told").await, Value::Null);
    let describes = |more: Value| {
        let mut data = stack.data.lock().unwrap();
        let two = data.describe.get_mut("acp-two").unwrap();
        two["state"] = more;
    };
    describes(json!("soon"));
    copy("unsure", "first");
    assert_eq!(says(&stack, "unsure").await, true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_asked_for_more_goes_to_manual_before_it_moves() {
    for (asks, mode) in [(true, "manual"), (false, "full")] {
        let stack = on("full").await;
        stack.data.lock().unwrap().release = json!({"status": "released", "asks": asks});
        move_now(&stack, Value::Null).await.unwrap();
        assert_eq!(
            (mode_of(&stack), harness_of(&stack)),
            (json!(mode), json!("acp-two"))
        );
        let line = moved_line(&stack);
        if asks {
            assert_eq!(
                stack.calls("approval::set-mode"),
                [json!({"session_id": "s1", "mode": "manual"})]
            );
            let data = stack.data.lock().unwrap();
            let at = |id: &str| data.calls.iter().position(|(f, _)| f == id).unwrap();
            assert!(at("acp-fake::harness::release") < at("approval::set-mode"));
            assert!(at("approval::set-mode") < at("session::set-harness"));
            assert_eq!(line["permissions"], TO_MANUAL);
            assert_eq!(
                line["message"],
                format!("Handing over from Fake to Two. {TO_MANUAL}")
            );
        } else {
            assert!(stack.calls("approval::set-mode").is_empty());
            assert!(line["permissions"].is_null());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_cannot_be_set_to_manual_stays() {
    let stack = on("full").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.release = json!({"status": "released", "asks": true});
        data.fail_set_mode = true;
    }
    let refused = move_now(&stack, Value::Null).await.unwrap_err();
    let refused = refused.as_str().unwrap();
    assert!(
        refused.starts_with("harness/dependency: The switch to Two did not finish: Fake asked for more than this chat's permission mode, and the chat could not be set to Manual ("),
        "{refused}"
    );
    assert_eq!(harness_of(&stack), "acp-fake");
    assert!(stack.calls("session::set-harness").is_empty());
    assert!(stack.calls("approval::clear-grants").is_empty());
    assert_eq!(lines(&stack, "harness_switch_failed").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_does_not_follow_the_mode_needs_a_yes_with_the_pick() {
    let stack = on("manual").await;
    two_goes_its_own_way(&stack);
    pick(&stack, json!({})).await;
    let first = shown(&stack);
    let id = asked(&stack);
    assert_eq!(
        first["needs_yes"],
        json!({"id": id, "sentence": NOT_MANUAL})
    );
    assert_eq!(first["permissions"], NOT_MANUAL);
    assert_eq!(needs_yes(send(&stack).await, NOT_MANUAL), id);
    untouched(&stack);
    assert_eq!(shown(&stack), first, "the pick stays");
    pick(&stack, json!({"confirmed": id})).await;
    assert!(shown(&stack)["needs_yes"].is_null());
    // The next pick is not the one the person said yes to.
    pick(&stack, json!({"speed": "fast"})).await;
    needs_yes(send(&stack).await, NOT_MANUAL);
    untouched(&stack);

    pick(&stack, json!({"speed": "fast", "confirmed": id})).await;
    assert_eq!(shown(&stack)["permissions"], NOT_MANUAL);
    send(&stack).await.unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
    assert_eq!(mode_of(&stack), "manual");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_yes_counts_for_the_sentence_that_was_shown() {
    let not_auto = NOT_MANUAL.replace("Manual", "Auto");
    let stack = on("auto").await;
    two_goes_its_own_way(&stack);
    pick(&stack, json!({})).await;
    let to_auto = asked(&stack);
    assert_eq!(
        needs_yes(move_now(&stack, Value::Null).await, &not_auto),
        to_auto
    );
    set_mode(&stack, "manual");
    // The answer brings the new sentence, with the pick and with a switch.
    pick(&stack, json!({"confirmed": to_auto})).await;
    assert_eq!(shown(&stack)["needs_yes"]["sentence"], NOT_MANUAL);
    let to_manual = needs_yes(move_now(&stack, to_auto.clone()).await, NOT_MANUAL);
    assert_eq!(to_manual, asked(&stack));
    assert_ne!(to_manual, to_auto);
    needs_yes(move_now(&stack, json!("yes")).await, NOT_MANUAL);
    untouched(&stack);
    move_now(&stack, to_manual).await.unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_is_read_again_when_the_message_comes() {
    // Full, and its agent asked for nothing: no yes needed then.
    let stack = on("full").await;
    two_goes_its_own_way(&stack);
    pick(&stack, json!({})).await;
    let free = shown(&stack);
    assert!(free["needs_yes"].is_null() && free["permissions"].is_null());
    set_mode(&stack, "manual");
    needs_yes(send(&stack).await, NOT_MANUAL);
    untouched(&stack);
    // Every client sees what there is to say yes to, and the pick is the same.
    let now = shown(&stack);
    assert_eq!(now["needs_yes"]["sentence"], NOT_MANUAL);
    assert_eq!(now["picked_at"], free["picked_at"]);

    // A yes to Auto is none to Manual.
    let stack = on("auto").await;
    two_goes_its_own_way(&stack);
    pick(&stack, json!({})).await;
    pick(&stack, json!({"confirmed": asked(&stack)})).await;
    assert!(shown(&stack)["needs_yes"].is_null());
    set_mode(&stack, "manual");
    needs_yes(send(&stack).await, NOT_MANUAL);
    untouched(&stack);
    pick(&stack, json!({"confirmed": asked(&stack)})).await;
    send(&stack).await.unwrap();
    assert_eq!(harness_of(&stack), "acp-two");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_the_old_agent_asked_is_known_before_it_lets_go() {
    let unsure = "Nobody can say whether Fake asked for more than this chat's Full, and Two doesn't follow the chat's mode: what it does without asking is up to its own settings.";
    for (view, sentence) in [
        // No answer, an older worker's, and settings that show every request.
        (json!("down"), unsure.to_string()),
        (json!({"options": []}), unsure.to_string()),
        (
            json!({"asks": false, "auto_allow": false, "auto_allow_level": false}),
            unsure.to_string(),
        ),
        (
            json!({"asks": false, "auto_allow": true, "auto_allow_level": "edits"}),
            unsure.to_string(),
        ),
        (json!({"asks": true}), format!("{TO_MANUAL} {NOT_MANUAL}")),
    ] {
        let stack = on("full").await;
        two_goes_its_own_way(&stack);
        stack.data.lock().unwrap().options_view = view;
        needs_yes(move_now(&stack, Value::Null).await, &sentence);
        untouched(&stack);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_needs_a_yes_when_nobody_knows_what_the_old_agent_asked() {
    let sentence = "Nobody can say whether Fake asked for more than this chat's Full. Two follows the chat's mode, and Full lets it act without asking.";
    for view in [
        json!("down"),
        json!({"asks": false, "auto_allow": false, "auto_allow_level": false}),
    ] {
        let stack = on("full").await;
        stack.data.lock().unwrap().options_view = view;
        pick(&stack, json!({})).await;
        assert_eq!(needs_yes(send(&stack).await, sentence), asked(&stack));
        untouched(&stack);
        pick(&stack, json!({"confirmed": asked(&stack)})).await;
        send(&stack).await.unwrap();
        assert_eq!(
            (mode_of(&stack), harness_of(&stack)),
            (json!("full"), json!("acp-two"))
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auto_needs_a_yes_only_when_the_old_agent_had_a_level_of_its_own() {
    for (view, yes) in [
        (
            json!({"asks": false, "auto_allow": false, "auto_allow_level": "chat"}),
            false,
        ),
        (
            json!({"asks": false, "auto_allow": true, "auto_allow_level": true}),
            false,
        ),
        (
            json!({"asks": true, "asks_more": false, "auto_allow": false, "auto_allow_level": false}),
            false,
        ),
        (
            json!({"asks": false, "auto_allow": false, "auto_allow_level": false}),
            true,
        ),
        (
            json!({"asks": false, "auto_allow": true, "auto_allow_level": "edits"}),
            true,
        ),
        (json!("down"), true),
    ] {
        let stack = on("auto").await;
        stack.data.lock().unwrap().options_view = view.clone();
        pick(&stack, json!({})).await;
        assert_eq!(shown(&stack)["needs_yes"].is_object(), yes, "{view}");
        assert_eq!(send(&stack).await.is_err(), yes, "{view}");
        assert_eq!(mode_of(&stack), "auto", "{view}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pick_says_that_the_chat_goes_to_manual() {
    let stack = on("full").await;
    {
        let mut data = stack.data.lock().unwrap();
        data.options_view = json!({"asks": true});
        data.release = json!({"status": "released", "asks": false});
    }
    pick(&stack, json!({})).await;
    let pick = shown(&stack);
    assert_eq!(pick["permissions"], TO_MANUAL);
    assert!(pick["needs_yes"].is_null(), "Two asks as the mode says");
    assert_eq!(mode_of(&stack), "full", "not before the message");
    send(&stack).await.unwrap();
    assert_eq!(mode_of(&stack), "manual");
    assert_eq!(moved_line(&stack)["permissions"], TO_MANUAL);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_that_brings_up_a_yes_keeps_the_chat() {
    let both = format!("{TO_MANUAL} {NOT_MANUAL}");
    let stays = |stack: &Stack, refused: &Value| {
        assert_eq!(refused["reason"], "needs_yes");
        assert_eq!(refused["needs_yes"]["sentence"], both);
        let message = refused["message"].as_str().unwrap();
        assert!(
            message.starts_with(&format!("{both} Fake already ended")),
            "{message}"
        );
        assert_eq!(harness_of(stack), "acp-fake");
        assert_eq!(mode_of(stack), "full");
        assert_eq!(lines(stack, "harness_switch_failed").len(), 1);
    };
    let stack = on("full").await;
    two_goes_its_own_way(&stack);
    stack.data.lock().unwrap().release = json!({"status": "released", "asks": true});
    let refused = move_now(&stack, Value::Null).await.unwrap_err();
    stays(&stack, &refused);

    // Its yes counts, though the worker says before the next release, too, that
    // the agent asks for nothing.
    let yes = refused["needs_yes"]["id"].clone();
    pick(&stack, json!({"confirmed": yes})).await;
    let pick_now = shown(&stack);
    assert!(pick_now["needs_yes"].is_null());
    assert_eq!(pick_now["permissions"], both);

    // Before each release nobody can say it, so the person is asked something
    // else first. The yes to what the release said counts all the same.
    stack.data.lock().unwrap().options_view = json!("down");
    pick(&stack, json!({})).await;
    let unsure = asked(&stack);
    pick(&stack, json!({"confirmed": unsure})).await;
    stays(&stack, &send(&stack).await.unwrap_err());
    let told = asked(&stack);
    assert_ne!(told, unsure);
    // Sent again without a yes, it stays the same question.
    assert_eq!(needs_yes(send(&stack).await, &both), told);
    pick(&stack, json!({"confirmed": told})).await;
    send(&stack).await.unwrap();
    assert_eq!(
        (mode_of(&stack), harness_of(&stack)),
        (json!("manual"), json!("acp-two"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_is_read_once_more_right_before_the_move() {
    let mode = |mode: &str| json!({"mode": mode, "always_allow": [], "approved_always": []});
    let changes_to = |stack: &Stack, new: &str| {
        stack.data.lock().unwrap().approvals_after_release = mode(new);
    };
    let stack = on("full").await;
    two_goes_its_own_way(&stack);
    pick(&stack, json!({})).await;
    changes_to(&stack, "manual");
    let refused = send(&stack).await.unwrap_err();
    assert_eq!(refused["needs_yes"]["sentence"], NOT_MANUAL);
    assert_eq!(harness_of(&stack), "acp-fake");
    assert!(stack.calls("session::set-harness").is_empty());
    assert_eq!(lines(&stack, "harness_switch_failed").len(), 1);
    // The pick shows it, and the yes to it counts.
    assert_eq!(asked(&stack), refused["needs_yes"]["id"]);
    pick(&stack, json!({"confirmed": asked(&stack)})).await;
    send(&stack).await.unwrap();
    assert_eq!(harness_of(&stack), "acp-two");

    // One nobody can read keeps the chat.
    let stack = on("full").await;
    changes_to(&stack, "paranoid");
    let refused = move_now(&stack, Value::Null).await.unwrap_err();
    assert_eq!(refused["reason"], "mode_unread");
    assert_eq!(harness_of(&stack), "acp-fake");
    assert!(stack.calls("session::set-harness").is_empty());

    // Stricter is no matter to an agent that follows it, nor is freer, which
    // is the person's own word.
    for (before, after, follows) in [("full", "manual", true), ("auto", "full", false)] {
        let stack = on(before).await;
        let mut yes = Value::Null;
        if !follows {
            two_goes_its_own_way(&stack);
            pick(&stack, json!({})).await;
            yes = asked(&stack);
        }
        changes_to(&stack, after);
        move_now(&stack, yes).await.unwrap();
        assert_eq!(
            (mode_of(&stack), harness_of(&stack)),
            (json!(after), json!("acp-two"))
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_gate_what_asked_or_may_have_needs_a_yes() {
    for view in [json!("down"), json!({"asks": true})] {
        let stack = switch_stack().await;
        finished_turn(&stack).await;
        stack.data.lock().unwrap().options_view = view;
        pick(&stack, json!({})).await;
        // A phone has no place for a yes.
        assert_eq!(send(&stack).await.unwrap_err()["reason"], "needs_yes");
        untouched(&stack);
        pick(&stack, json!({"confirmed": asked(&stack)})).await;
        send(&stack).await.unwrap();
        assert_eq!(harness_of(&stack), "acp-two");
        assert!(stack.calls("approval::set-mode").is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_gate_holds_nobody_to_a_mode() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let key = ("approval_settings".to_string(), "s1".to_string());
    let record = json!({"mode": "full", "always_allow": [], "approved_always": []});
    stack.data.lock().unwrap().state.insert(key, record);
    let refused = move_now(&stack, Value::Null).await.unwrap_err();
    assert_eq!(refused["reason"], "needs_yes");
    stack.data.lock().unwrap().options_view = json!({"asks": true});
    let yes = refused["needs_yes"]["id"].clone();
    let refused = move_now(&stack, yes).await.unwrap_err();
    assert_eq!(
        (&refused["reason"], &refused["message"]),
        (
            &json!("mode_unread"),
            &json!(
                "Fake asked you first in this chat, so the chat goes to Manual when it goes to Two, but the approval-gate worker isn't running. Start approval-gate, then switch."
            )
        )
    );
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mode_that_is_not_said_keeps_the_chat() {
    let stack = on("paranoid").await;
    let refused = move_now(&stack, Value::Null).await.unwrap_err();
    assert_eq!(refused["reason"], "mode_unread");
    untouched(&stack);
}

//! What a chat of iii's own asks after a handover, over the mock of
//! `switch_tests.rs`: `acp-two` is the one it goes to.
use super::*;
use crate::error::HarnessError;
use crate::functions::ext_turn::tests::{Stack, request};
use crate::functions::pending_handover::PENDING_KEY;
use crate::functions::send::handle_call as send_call;
use crate::functions::switch::tests::{iii_stack, moved_line};
use crate::functions::switch::{SwitchRequest, handle as switch};

const NOT_MANUAL: &str =
    "Two doesn't follow this chat's Manual: what it does without asking is up to its own settings.";
/// The gate's settings of a chat on `mode`, as the deployment has it: nobody
/// set it here.
fn on_mode(mode: &str) -> Value {
    json!({"mode": mode, "always_allow": [], "approved_always": []})
}
fn set_mode(stack: &Stack, mode: &str) {
    let mut data = stack.data.lock().unwrap();
    data.move_answer = Value::Null;
    data.approvals = on_mode(mode);
}
/// A chat of iii's own on an engine whose gate answers `approvals`.
async fn with(approvals: Value) -> Stack {
    let stack = iii_stack(json!({})).await;
    super::tests::two_goes_its_own_way(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.approvals = approvals;
        data.side_chats = vec![json!({"session_id": "side", "metadata": {"side_chat_of": "s1"}})];
        data.calls.clear();
    }
    stack
}
async fn on(mode: &str) -> Stack {
    with(on_mode(mode)).await
}
fn body(error: HarnessError) -> Value {
    serde_json::from_str(&error.to_string()).unwrap()
}
/// Moves the chat to `acp-two`; `Err` is the refusal's body.
async fn move_now(stack: &Stack, question: Value) -> Result<(), Value> {
    if !question.is_null() {
        stack.confirm_move("acp-two", &question);
    }
    let req = json!({"session_id": "s1", "harness": "acp-two"});
    let moved = switch(&stack.deps, serde_json::from_value(req).unwrap()).await;
    moved.map(drop).map_err(body)
}
#[track_caller]
fn needs_yes(answer: Result<(), Value>, sentence: &str) -> Value {
    let refused = answer.unwrap_err();
    let q = &refused["needs_yes"];
    assert!(q["id"].is_string(), "{refused}");
    assert_eq!(q["sentence"], sentence);
    assert_eq!(
        refused["message"],
        format!("{sentence} Confirm this move first.")
    );
    assert_eq!(refused["code"], "switch_refused");
    assert_eq!(refused["reason"], "needs_yes");
    assert_eq!(refused["from"], "iii");
    assert_eq!(refused["to"], "acp-two");
    q.clone()
}
#[track_caller]
fn moved(stack: &Stack) {
    assert_eq!(stack.data.lock().unwrap().harness, "acp-two");
    moved_line(stack);
}
/// iii has the chat, and nothing was written anywhere, nor anybody let go.
#[track_caller]
fn untouched(stack: &Stack) {
    let data = stack.data.lock().unwrap();
    assert_eq!(data.harness, "iii");
    for (call, _) in &data.calls {
        let changes = [
            "::set",
            "::delete",
            "::compare-and-set",
            "::append",
            "::update-message",
            "::patch-meta",
            "::set-harness",
            "::clear-grants",
            "::release",
            "::harness::turn",
        ];
        assert!(!changes.iter().any(|end| call.ends_with(end)), "{call}");
    }
}

// Prevents: a chat that asked the person first and goes, without a word, to an
// agent that decides by its own settings; and a question where iii asked nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_iii_for_an_agent_with_its_own_settings_needs_a_yes_on_manual_and_auto() {
    let mut set = on_mode("manual");
    set["mode_set_at"] = json!(1);
    let not_auto = NOT_MANUAL.replace("Manual", "Auto");
    for (approvals, sentence) in [
        (set, NOT_MANUAL),
        // Nobody chose it: the default counts the same.
        (on_mode("manual"), NOT_MANUAL),
        (on_mode("auto"), not_auto.as_str()),
    ] {
        let stack = with(approvals).await;
        let yes = needs_yes(move_now(&stack, Value::Null).await, sentence);
        assert_eq!(yes["valid_for_ms"], 600_000);
        assert_eq!(yes["mode"], stack.data.lock().unwrap().approvals["mode"]);
        assert_eq!(
            needs_yes(move_now(&stack, Value::Null).await, sentence),
            yes
        );
        untouched(&stack);
        move_now(&stack, yes).await.unwrap();
        moved(&stack);
    }
    // Full, and an engine that never had a gate.
    for approvals in [on_mode("full"), Value::Null] {
        let stack = with(approvals).await;
        move_now(&stack, Value::Null).await.unwrap();
        moved(&stack);
    }
}

// Prevents: a stopped gate taken for none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_record_or_configuration_keeps_the_chat_while_the_gate_is_away() {
    let record = |stack: &Stack| {
        let key = (GATE_RECORDS.to_string(), "s1".to_string());
        let mut data = stack.data.lock().unwrap();
        data.state.insert(key, on_mode("full"));
    };
    let entry = |stack: &Stack| {
        let mut data = stack.data.lock().unwrap();
        (data.gate_rules, data.gate_stopped) = (json!([]), true);
    };
    let left_behind: [&dyn Fn(&Stack); 2] = [&record, &entry];
    for leave in left_behind {
        let stack = with(Value::Null).await;
        leave(&stack);
        let refused = move_now(&stack, Value::Null).await.unwrap_err();
        assert_eq!(refused["message"], GATE_STOPPED);
        assert_eq!(
            pick(&stack, json!({})).await.unwrap_err()["message"],
            GATE_STOPPED
        );
        untouched(&stack);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unreadable_configuration_keeps_the_chat() {
    let stack = with(Value::Null).await;
    stack.data.lock().unwrap().gate_rules = json!("down");
    assert_eq!(
        move_now(&stack, Value::Null).await.unwrap_err()["message"],
        GATE_STOPPED
    );
    untouched(&stack);
}

// Prevents: a mode nobody could read taken for Full.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_does_not_say_the_mode_keeps_the_chat() {
    let down = json!("down");
    for (earlier, approvals, reason) in [
        (vec![], down.clone(), "approvals_unread"),
        (vec![], on_mode("paranoid"), "mode_unread"),
        (vec![on_mode("full")], down.clone(), "mode_unread"),
        // The same at the last look, and a gate that went away before it.
        (vec![on_mode("full"); 2], down, "mode_unread"),
        (vec![on_mode("full"); 2], Value::Null, "mode_unread"),
    ] {
        let stack = with(approvals).await;
        stack.data.lock().unwrap().earlier_approvals = earlier.into();
        let refused = move_now(&stack, Value::Null).await.unwrap_err();
        assert_eq!(refused["reason"], reason);
        untouched(&stack);
    }
}

// Prevents: a yes to one mode taken for one to the stricter mode the chat has by
// the time it moves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mode_that_changed_after_the_question_is_asked_about_anew() {
    let not_auto = NOT_MANUAL.replace("Manual", "Auto");
    let stack = on("auto").await;
    let to_auto = needs_yes(move_now(&stack, Value::Null).await, &not_auto);
    set_mode(&stack, "manual");
    let to_manual = needs_yes(move_now(&stack, to_auto).await, NOT_MANUAL);
    untouched(&stack);
    move_now(&stack, to_manual).await.unwrap();
    moved(&stack);

    // Freer is the person's own word.
    let stack = on("manual").await;
    let to_manual = needs_yes(move_now(&stack, Value::Null).await, NOT_MANUAL);
    set_mode(&stack, "full");
    move_now(&stack, to_manual).await.unwrap();
    moved(&stack);
}

// Prevents: a chat the person made stricter while it was looked at, and that
// goes without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_is_read_once_more_right_before_the_move() {
    // What the gate says while the chat is looked at; then the person changes it.
    let looked_at = |stack: &Stack, mode: &str| {
        stack.data.lock().unwrap().earlier_approvals = [on_mode(mode), on_mode(mode)].into();
    };
    let stack = on("manual").await;
    looked_at(&stack, "full");
    let yes = needs_yes(move_now(&stack, Value::Null).await, NOT_MANUAL);
    untouched(&stack);
    move_now(&stack, yes).await.unwrap();
    moved(&stack);

    let stack = on("auto").await;
    let yes = needs_yes(
        move_now(&stack, Value::Null).await,
        &NOT_MANUAL.replace("Manual", "Auto"),
    );
    looked_at(&stack, "auto");
    stack.data.lock().unwrap().approvals = on_mode("full");
    stack.data.lock().unwrap().at_take = Some(Value::Null);
    needs_yes(
        move_now(&stack, yes).await,
        &NOT_MANUAL.replace("Manual", "Auto"),
    );
    untouched(&stack);
    move_now(&stack, Value::Null).await.unwrap();
    moved(&stack);
}

// Prevents: a yes that counts for more than what it was given to.
#[test]
fn a_yes_is_for_one_chat_one_agent_and_one_mode() {
    let rights = |session_id: &str, to: &str, mode| Rights {
        session_id: session_id.into(),
        from: III.into(),
        from_name: III.into(),
        follows: false,
        asks: Asks::NoMore,
        to: to.into(),
        to_name: "Two".into(),
        mode,
        valid_for_ms: 600_000,
    };
    let asked = rights("s1", "acp-two", Mode::Manual);
    let yes = asked.question().unwrap();
    assert_eq!(asked.unanswered(Some(&yes)), None);
    assert!(asked.unanswered(None).is_some());
    let mut other = yes.clone();
    other.sentence.push_str(" More.");
    assert!(asked.unanswered(Some(&other)).is_some());
    for other in [
        rights("s2", "acp-two", Mode::Manual),
        rights("s1", "acp-three", Mode::Manual),
        rights("s1", "acp-two", Mode::Auto),
    ] {
        assert!(other.unanswered(Some(&yes)).is_some(), "{other:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_gate_decides_for_every_invocation() {
    let ctx = iii_sdk::InvocationCtx {
        function_id: "harness::switch".into(),
        invocation_id: "i".into(),
        caller: Some(iii_sdk::Caller {
            function_id: Some("test::move".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    for context in [None, Some(ctx)] {
        let stack = on("manual").await;
        let run = || iii_sdk::scope(context.clone(), move_now(&stack, Value::Null));
        let question = needs_yes(run().await, NOT_MANUAL);
        untouched(&stack);
        stack.confirm_move("acp-two", &question);
        run().await.unwrap();
        moved(&stack);
    }
}

/// Picks `acp-two` for the next message; `Err` is the refusal's body.
async fn pick(stack: &Stack, more: Value) -> Result<(), Value> {
    let picked = switch(&stack.deps, pick_of(more)).await;
    picked.map(drop).map_err(body)
}
fn pick_of(more: Value) -> SwitchRequest {
    let mut req = json!({"session_id": "s1", "harness": "acp-two", "when": "next_message"});
    for (key, value) in more.as_object().unwrap() {
        req[key] = value.clone();
    }
    serde_json::from_value(req).unwrap()
}
/// The pick as every client sees it.
fn shown(stack: &Stack) -> Value {
    stack.data.lock().unwrap().metadata[PENDING_KEY].clone()
}
/// The question the pick shows.
#[track_caller]
fn asked(stack: &Stack, sentence: &str) -> Value {
    let pick = shown(stack);
    assert_eq!(pick["permissions"], sentence);
    assert_eq!(pick["needs_yes"]["sentence"], sentence);
    assert_eq!(pick["needs_yes"]["valid_for_ms"], 86_400_000);
    pick["needs_yes"].clone()
}
/// The person's next message.
async fn send(stack: &Stack) -> Result<(), Value> {
    let req = json!({"session_id": "s1", "message": "go on", "idempotency_key": "k"});
    let sent = send_call(&stack.deps, request(req)).await;
    sent.map(drop).map_err(body)
}
/// iii has the chat, the message is nowhere, and only the pick was written.
#[track_caller]
fn waits(stack: &Stack) {
    let data = stack.data.lock().unwrap();
    assert_eq!(data.harness, "iii");
    assert_eq!(data.metadata[PENDING_KEY]["harness"], "acp-two");
    for (call, input) in &data.calls {
        let own = input["scope"] == crate::functions::pending_handover::SCOPE;
        let changes = ["::set", "::delete", "::compare-and-set"];
        let wrote = changes.iter().any(|end| call.ends_with(end));
        assert!(!wrote || own, "{call} {input}");
        for never in [
            "session::append",
            "session::set-harness",
            "approval::clear-grants",
            "acp-two::harness::turn",
        ] {
            assert_ne!(call, never);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_can_be_confirmed_before_the_next_message() {
    for mode in ["manual", "auto"] {
        let stack = on(mode).await;
        let sentence = NOT_MANUAL.replace("Manual", if mode == "auto" { "Auto" } else { "Manual" });
        pick(&stack, json!({})).await.unwrap();
        let first = shown(&stack);
        let question = asked(&stack, &sentence);
        assert_eq!(needs_yes(send(&stack).await, &sentence), question);
        assert_eq!(shown(&stack), first);
        waits(&stack);
        stack.confirm_move("acp-two", &question);
        if mode == "manual" {
            pick(&stack, json!({"speed":"fast"})).await.unwrap();
            assert!(shown(&stack)["needs_yes"].is_null());
        }
        assert!(
            stack
                .calls("approval::confirmed-move")
                .iter()
                .all(|p| p["end"].is_null())
        );
        send(&stack).await.unwrap();
        assert!(stack.data.lock().unwrap().move_answer.is_null());
        moved(&stack);
    }
    for approvals in [on_mode("full"), Value::Null] {
        let stack = with(approvals).await;
        pick(&stack, json!({})).await.unwrap();
        let pick = shown(&stack);
        assert!(pick["needs_yes"].is_null() && pick["permissions"].is_null());
        send(&stack).await.unwrap();
        moved(&stack);
    }
}

// Prevents: a yes to one mode, or none that was needed, taken for one to the
// stricter mode the chat has by the time the message comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_is_read_again_when_the_message_comes() {
    let not_auto = NOT_MANUAL.replace("Manual", "Auto");
    for before in ["full", "auto"] {
        // Changed before the message, and while the chat is looked at for it.
        for meanwhile in [false, true] {
            let stack = on(before).await;
            pick(&stack, json!({})).await.unwrap();
            if before == "auto" {
                let yes = asked(&stack, &not_auto);
                stack.confirm_move("acp-two", &yes);
                pick(&stack, json!({})).await.unwrap();
            }
            let picked = shown(&stack);
            assert!(picked["needs_yes"].is_null());
            if meanwhile {
                let mut data = stack.data.lock().unwrap();
                data.earlier_approvals = [on_mode(before), on_mode(before)].into();
                data.approvals = on_mode("manual");
                data.at_take = Some(Value::Null);
            } else {
                set_mode(&stack, "manual");
            }
            let id = needs_yes(send(&stack).await, NOT_MANUAL);
            waits(&stack);
            // Every client sees what there is to say yes to; the pick is the same.
            assert_eq!(asked(&stack, NOT_MANUAL), id);
            assert_eq!(shown(&stack)["picked_at"], picked["picked_at"]);
            stack.data.lock().unwrap().at_take = None;
            stack.confirm_move("acp-two", &id);
            send(&stack).await.unwrap();
            moved(&stack);
        }
    }
    // Freer is the person's own word.
    let stack = on("manual").await;
    pick(&stack, json!({})).await.unwrap();
    set_mode(&stack, "full");
    send(&stack).await.unwrap();
    moved(&stack);
}

// Prevents: a mode nobody could read taken for Full, at the pick or later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mode_that_is_not_said_stops_the_pick_and_the_message() {
    let stack = on("paranoid").await;
    let refused = pick(&stack, json!({})).await.unwrap_err();
    assert_eq!(refused["reason"], "mode_unread");
    assert!(shown(&stack).is_null());
    untouched(&stack);

    for looks in [0, 1, 2] {
        let stack = on("full").await;
        pick(&stack, json!({})).await.unwrap();
        let picked = shown(&stack);
        {
            let mut data = stack.data.lock().unwrap();
            data.earlier_approvals = vec![on_mode("full"); looks].into();
            data.approvals = json!("down");
        }
        let refused = send(&stack).await.unwrap_err();
        let reason = ["approvals_unread", "mode_unread", "mode_unread"][looks];
        assert_eq!(refused["reason"], reason);
        assert_eq!(shown(&stack), picked);
        waits(&stack);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_confirmation_field_is_refused_on_a_switch_or_a_pick() {
    let stack = on("manual").await;
    for when in [Value::Null, json!("next_message")] {
        for value in [json!("yes"), Value::Null, json!(false)] {
            let req =
                json!({"session_id":"s1", "harness":"acp-two", "when":when, "confirmed":value});
            let result = switch(&stack.deps, serde_json::from_value(req).unwrap()).await;
            let refused = body(result.unwrap_err());
            assert_eq!(refused["code"], "unknown_field");
            assert_eq!(
                refused["message"],
                "Leave out `confirmed` and confirm the move with approval::confirm-move."
            );
        }
    }
    untouched(&stack);
    assert!(stack.calls("approval::confirmed-move").is_empty());
}

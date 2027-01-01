//! What a chat of iii's own asks after a handover, over the mock of
//! `switch_tests.rs`: `acp-two` is the one it goes to.
use super::*;
use crate::calling_chat::tests::call_by;
use crate::error::HarnessError;
use crate::functions::ext_turn::tests::{Stack, request};
use crate::functions::pending_handover::PENDING_KEY;
use crate::functions::send::handle_call as send_call;
use crate::functions::switch::tests::{iii_stack, lines, moved_line};
use crate::functions::switch::{SwitchRequest, handle as switch, handle_call};

const NOT_MANUAL: &str =
    "Two doesn't follow this chat's Manual: what it does without asking is up to its own settings.";
const GATE_STOPPED: &str = "The approval gate isn't running, so nobody can say which permission mode this chat has or hold Two to it: what it does without asking is up to its own settings.";

/// The gate's settings of a chat on `mode`, as the deployment has it: nobody
/// set it here.
fn on_mode(mode: &str) -> Value {
    json!({"mode": mode, "always_allow": [], "approved_always": []})
}
fn set_mode(stack: &Stack, mode: &str) {
    stack.data.lock().unwrap().approvals = on_mode(mode);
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
fn to_two(confirmed: Value) -> SwitchRequest {
    let req = json!({"session_id": "s1", "harness": "acp-two", "confirmed": confirmed});
    serde_json::from_value(req).unwrap()
}
fn body(error: HarnessError) -> Value {
    serde_json::from_str(&error.to_string()).unwrap()
}
/// Moves the chat to `acp-two`; `Err` is the refusal's body.
async fn move_now(stack: &Stack, confirmed: Value) -> Result<(), Value> {
    let moved = switch(&stack.deps, to_two(confirmed)).await;
    moved.map(drop).map_err(body)
}
/// The id of the yes that `answer` was refused for.
#[track_caller]
fn needs_yes(answer: Result<(), Value>, sentence: &str) -> Value {
    let refused = answer.unwrap_err();
    let id = refused["needs_yes"]["id"].clone();
    assert!(id.is_string(), "{refused}");
    assert_eq!(
        refused,
        json!({"code": "switch_refused", "message": sentence, "reason": "needs_yes",
            "session_id": "s1", "from": "iii", "to": "acp-two",
            "needs_yes": {"id": id, "sentence": sentence}})
    );
    id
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
        // Asked again it is the same question.
        assert_eq!(needs_yes(move_now(&stack, json!("")).await, sentence), yes);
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
async fn a_stopped_gate_needs_a_yes() {
    let record = |stack: &Stack| {
        let key = (GATE_RECORDS.to_string(), "s1".to_string());
        let mut data = stack.data.lock().unwrap();
        data.state.insert(key, on_mode("full"));
    };
    let entry = |stack: &Stack| {
        let mut data = stack.data.lock().unwrap();
        (data.gate_rules, data.gate_stopped) = (json!([]), true);
    };
    let nobody_knows = |stack: &Stack| stack.data.lock().unwrap().gate_rules = json!("down");
    let left_behind: [&dyn Fn(&Stack); 3] = [&record, &entry, &nobody_knows];
    for (case, leave) in left_behind.iter().enumerate() {
        let stack = with(Value::Null).await;
        leave(&stack);
        let yes = needs_yes(move_now(&stack, Value::Null).await, GATE_STOPPED);
        untouched(&stack);
        let went = move_now(&stack, yes).await;
        assert_eq!(went, Ok(()), "{case}");
        moved(&stack);
    }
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
    set_mode(&stack, "full");
    move_now(&stack, yes).await.unwrap();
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
    };
    let asked = rights("s1", "acp-two", Mode::Manual);
    let yes = asked.question().unwrap().id;
    assert_eq!(asked.unanswered(Some(&yes)), None);
    assert!(asked.unanswered(None).is_some());
    assert!(asked.unanswered(Some("yes")).is_some());
    for other in [
        rights("s2", "acp-two", Mode::Manual),
        rights("s1", "acp-three", Mode::Manual),
        rights("s1", "acp-two", Mode::Auto),
        rights("s1", "acp-two", Mode::GateStopped),
    ] {
        assert!(other.unanswered(Some(&yes)).is_some(), "{other:?}");
    }
}

// Prevents: an agent, or a worker that calls for one, that says yes in the
// person's place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_apps_say_yes() {
    let stack = on("manual").await;
    let yes = needs_yes(move_now(&stack, Value::Null).await, NOT_MANUAL);
    let by = async |worker: &str, confirmed: &Value| {
        let call = handle_call(&stack.deps, to_two(confirmed.clone()));
        let answer = iii_sdk::scope(call_by(worker), call).await;
        answer.map(drop).map_err(body)
    };
    for worker in ["harness", "iii-cli:call", "kanban", "acp-client"] {
        let refused = by(worker, &yes).await.unwrap_err();
        assert_eq!(refused["code"], "yes_not_from_person", "{worker}");
        // It may ask, and is told what is missing.
        needs_yes(by(worker, &Value::Null).await, NOT_MANUAL);
    }
    // A caller nobody names.
    let refused = handle_call(&stack.deps, to_two(yes.clone())).await;
    assert_eq!(body(refused.unwrap_err())["code"], "yes_not_from_person");
    untouched(&stack);
    assert!(lines(&stack, "harness_switch_failed").is_empty());
    by("browser:387093df", &yes).await.unwrap();
    moved(&stack);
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
/// The id of the question the pick shows.
#[track_caller]
fn asked(stack: &Stack, sentence: &str) -> Value {
    let pick = shown(stack);
    assert_eq!(pick["permissions"], sentence);
    assert_eq!(pick["needs_yes"]["sentence"], sentence);
    pick["needs_yes"]["id"].clone()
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

// Prevents: a chat that goes with a message whose writer was never asked, and a
// yes that counts for a later pick.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pick_needs_the_yes_before_the_message_goes() {
    let not_auto = NOT_MANUAL.replace("Manual", "Auto");
    let stopped = json!({"stopped": true});
    for (approvals, sentence) in [
        (on_mode("manual"), NOT_MANUAL),
        (on_mode("auto"), not_auto.as_str()),
        (stopped.clone(), GATE_STOPPED),
    ] {
        let stack = with(Value::Null).await;
        {
            let mut data = stack.data.lock().unwrap();
            if approvals == stopped {
                (data.gate_rules, data.gate_stopped) = (json!([]), true);
            } else {
                data.approvals = approvals;
            }
        }
        pick(&stack, json!({})).await.unwrap();
        let first = shown(&stack);
        let id = asked(&stack, sentence);
        assert_eq!(needs_yes(send(&stack).await, sentence), id);
        assert_eq!(shown(&stack), first, "the pick stays");
        waits(&stack);

        pick(&stack, json!({"confirmed": id})).await.unwrap();
        assert!(shown(&stack)["needs_yes"].is_null());
        assert_eq!(shown(&stack)["permissions"], sentence);
        // The next pick is not the one the person said yes to.
        pick(&stack, json!({"speed": "fast"})).await.unwrap();
        assert_eq!(needs_yes(send(&stack).await, sentence), id);
        waits(&stack);

        let again = json!({"speed": "fast", "confirmed": id});
        pick(&stack, again).await.unwrap();
        send(&stack).await.unwrap();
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
                pick(&stack, json!({"confirmed": yes})).await.unwrap();
            }
            let picked = shown(&stack);
            assert!(picked["needs_yes"].is_null());
            set_mode(&stack, "manual");
            if meanwhile {
                stack.data.lock().unwrap().earlier_approvals =
                    [on_mode(before), on_mode(before)].into();
            }
            let id = needs_yes(send(&stack).await, NOT_MANUAL);
            waits(&stack);
            // Every client sees what there is to say yes to; the pick is the same.
            assert_eq!(asked(&stack, NOT_MANUAL), id);
            assert_eq!(shown(&stack)["picked_at"], picked["picked_at"]);
            pick(&stack, json!({"confirmed": id})).await.unwrap();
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

// Prevents: an agent that says yes with a pick, for the person's next message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_persons_apps_say_yes_with_a_pick() {
    let stack = on("manual").await;
    pick(&stack, json!({})).await.unwrap();
    let yes = json!({"confirmed": asked(&stack, NOT_MANUAL)});
    let by = async |worker: &str| {
        let call = handle_call(&stack.deps, pick_of(yes.clone()));
        let answer = iii_sdk::scope(call_by(worker), call).await;
        answer.map(drop).map_err(body)
    };
    let refused = by("iii-cli:call").await.unwrap_err();
    assert_eq!(refused["code"], "yes_not_from_person");
    needs_yes(send(&stack).await, NOT_MANUAL);
    waits(&stack);
    by("browser:387093df").await.unwrap();
    send(&stack).await.unwrap();
    moved(&stack);
}

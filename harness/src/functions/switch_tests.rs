//! `harness::switch` over the foreign-turn mock of `ext_turn_tests.rs`:
//! `acp-fake` is the chat's harness, `acp-two` the one it moves to.
use super::*;
use crate::bindings::{Binding, BindingTarget, Lifecycle, OwnerScope};
use crate::functions::ext_turn::tests::{
    SWITCH_REGISTRY, Stack, foreign_session, report_req, request, start, stop_req,
};
use crate::functions::ext_turn::{self, ExtTurnRecord, swap_record};
use crate::types::turn::TurnStatus;
use serde_json::{Value, json};

/// The end of a failure after `acp-fake` released the chat.
const RELEASED_TAIL: &str = "Fake already ended its agent session for this chat. The chat is still in Fake, and its next message starts a new agent session there with the earlier messages as text. Try the switch again.";
/// The mock's `session::set-harness` failure, as the session client reports it.
const SET_HARNESS_ERROR: &str =
    "session::set-harness: remote error (offline_denied): store unavailable";

fn req(to: &str) -> SwitchRequest {
    serde_json::from_value(json!({ "session_id": "s1", "harness": to })).unwrap()
}
async fn refusal(stack: &Stack, to: &str) -> Value {
    let error = handle(&stack.deps, req(to)).await.unwrap_err();
    serde_json::from_str(&error.to_string()).unwrap()
}
fn refused(reason: &str, message: &str) -> Value {
    json!({"code":"switch_refused","message":message,"reason":reason,
           "session_id":"s1","from":"acp-fake","to":"acp-two"})
}
/// Refused after the release ran: the row kept, the harness and the transcript unchanged.
fn not_moved(stack: &Stack) {
    {
        let data = stack.data.lock().unwrap();
        assert!(
            !data
                .calls
                .iter()
                .any(|(f, p)| f == "harness::state::compare-and-set"
                    && p["scope"] == ext_turn::SCOPE
                    && p["value"].is_null()),
            "the turn row was forgotten"
        );
        assert!(data.calls.iter().all(|(f, _)| f != "session::set-harness"));
    }
    assert!(
        !stack
            .appended("s1")
            .iter()
            .any(|e| e["custom"]["custom_type"] == "harness_switch")
    );
}
/// Refused before anything changed: not even a release.
fn untouched(stack: &Stack) {
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|(f, _)| !f.ends_with("::harness::release")),
        "released"
    );
    not_moved(stack);
}
async fn switch_stack() -> Stack {
    let stack = Stack::new().await.with_switch_workers().await;
    foreign_session(&stack);
    stack
}
async fn finished_turn(stack: &Stack) -> String {
    let turn = start(stack, "hello").await;
    ext_turn::report(
        &stack.deps,
        report_req(json!({"session_id":"s1","turn_id":turn,"kind":"completed"})),
    )
    .await
    .unwrap();
    turn
}
pub(crate) fn observer(label: &str, created_at: i64) -> Binding {
    Binding {
        id: format!("sub_{created_at}"),
        observer_id: Some(format!("sub_{created_at}")),
        source: None,
        owner: OwnerScope {
            session_id: "s1".into(),
            root_session_id: None,
        },
        target: BindingTarget::new("harness::send"),
        conditions: vec![],
        lifecycle: Lifecycle {
            once: true,
            max_fires: None,
            expires_at: None,
        },
        capability: None,
        dedup_key: Some(json!({ "label": label })),
        fires: 0,
        claimed_at: None,
        created_at,
    }
}
pub(crate) async fn store_observer(stack: &Stack, binding: &Binding) {
    crate::state::cas_binding(&stack.deps.iii, None, binding, 1000)
        .await
        .unwrap();
}

// Prevents: a chat moved into iii, or into an agent that cannot take a started chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_that_cannot_take_a_started_chat_is_refused() {
    let stack = switch_stack().await;
    assert_eq!(
        refusal(&stack, "iii").await,
        json!({"code":"target_cannot_switch",
        "message":"A chat can't move to iii yet. Start a new chat in iii instead.","session_id":"s1","to":"iii"})
    );
    stack.data.lock().unwrap().describe.insert(
        "acp-two".into(),
        json!({"id":"acp-two","name":"Two","worker":"two","state":"ready"}),
    );
    assert_eq!(
        refusal(&stack, "acp-two").await,
        json!({"code":"target_cannot_switch",
        "message":"Two can't take over a chat that already started. Start a new chat in Two instead.",
        "session_id":"s1","to":"acp-two"})
    );
    assert!(
        stack.calls("session::get").is_empty(),
        "checked before the session is read"
    );
    untouched(&stack);
}

// Prevents: a chat moved to an agent that cannot run its next turn, or to an
// id another namespace describes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_that_is_unknown_not_ready_not_running_or_an_impostor_is_unavailable() {
    let stack = switch_stack().await;
    let unknown = |to: &str| {
        json!({"code":"target_unavailable",
        "message":format!("No harness called \"{to}\" is on this engine. Settings › Harnesses lists the ones you can use."),
        "session_id":"s1","to":to})
    };
    assert_eq!(refusal(&stack, "acp-nope").await, unknown("acp-nope"));
    stack.data.lock().unwrap().describe.insert("acp-two".into(), json!({"id":"acp-two","name":"Two",
        "worker":"two","state":"sign_in","detail":"Run `two login` on this computer, then switch again.",
        "capabilities":{"switch_to":true}}));
    assert_eq!(
        refusal(&stack, "acp-two").await["message"],
        "Two is not ready. Run `two login` on this computer, then switch again."
    );
    stack.data.lock().unwrap().describe.clear();
    let ids: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| *id != "acp-two::harness::turn")
        .collect();
    let stack = stack.with_registry(&ids).await;
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(body["code"], "target_unavailable");
    assert_eq!(
        body["message"],
        "Two is not available: the two worker is not running. Start it, then switch again."
    );
    // Only acp-fake describes acp-two: list-only, never a target.
    let ids: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| *id != "acp-two::harness::describe")
        .collect();
    let stack = stack.with_registry(&ids).await;
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id":"acp-two","name":"Two",
        "worker":"two","state":"ready","capabilities":{"switch_from":true,"switch_to":true}}),
    );
    assert_eq!(refusal(&stack, "acp-two").await, unknown("acp-two"));
    assert!(stack.calls("session::get").is_empty());
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_to_the_chats_own_harness_is_same_harness() {
    let stack = switch_stack().await;
    assert_eq!(
        refusal(&stack, "acp-fake").await,
        json!({"code":"switch_refused",
        "message":"This chat already runs in Fake.","reason":"same_harness",
        "session_id":"s1","from":"acp-fake","to":"acp-fake"})
    );
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_session_is_an_invalid_request() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().gone = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two"))
            .await
            .unwrap_err()
            .code(),
        "harness/invalid_request"
    );
    untouched(&stack);
}

// Prevents: a switch that releases the agent of, or writes into, a chat being deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_being_deleted_is_refused() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().state.insert(
        (
            crate::functions::delete_session_tree::GUARDS.into(),
            "s1".into(),
        ),
        json!("delete_x"),
    );
    let error = handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert!(error.to_string().contains("tombstoned"), "{error}");
    untouched(&stack);
}

// Prevents: an iii, legacy or read-only chat moved to an agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iii_legacy_and_read_only_chats_are_not_switchable() {
    let stack = switch_stack().await;
    for stored in [Value::Null, json!(""), json!("iii")] {
        stack.data.lock().unwrap().harness = stored;
        assert_eq!(
            refusal(&stack, "acp-two").await,
            json!({"code":"switch_refused",
            "message":"This chat runs in iii, which can't switch harness yet. Start a new chat in Two instead.",
            "reason":"not_switchable","session_id":"s1","from":"iii","to":"acp-two"})
        );
    }
    stack.data.lock().unwrap().harness = Value::Null;
    stack.data.lock().unwrap().metadata = json!({"agent": "claude-code"});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        json!({"code":"switch_refused",
        "message":"This chat was started by an older version of claude-code, so its harness can't change. Start a new chat in Two instead.",
        "reason":"not_switchable","session_id":"s1","from":"claude-code","to":"acp-two"})
    );
    foreign_session(&stack);
    stack.data.lock().unwrap().metadata = json!({"read_only": true});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "not_switchable",
            "This chat is read-only, so its harness can't change. Start a new chat in Two instead."
        )
    );
    untouched(&stack);
}

// Prevents: a sub-agent chat moved away from the chat that started it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_chat_is_not_switchable() {
    let stack = switch_stack().await;
    // The mock answers one metadata for every id, so the walk up a parent
    // link reads as a cycle: find s1 live first (memoized for 2 s).
    crate::functions::delete_session_tree::ensure_live(&stack.deps, "s1")
        .await
        .unwrap();
    stack.data.lock().unwrap().metadata = json!({"parent_session_id": "p"});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "not_switchable",
            "This chat belongs to a sub-agent, so its harness can't change. Switch the chat that started it instead."
        )
    );
    untouched(&stack);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_without_switch_from_keeps_its_chats() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().describe.insert(
        "acp-fake".into(),
        json!({"id":"acp-fake","name":"Fake",
        "worker":"fake","state":"ready","capabilities":{"switch_to":true}}),
    );
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "source_cannot_switch",
            "Fake can't hand a chat over to another harness. Start a new chat in Two instead."
        )
    );
    untouched(&stack);
}

// Prevents: the old agent still writing into a chat that moved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_turn_or_a_working_session_is_turn_running() {
    let stack = switch_stack().await;
    let expected = refused(
        "turn_running",
        "Fake is still working on this chat. Wait for the turn to end or stop it, then switch.",
    );
    start(&stack, "hello").await;
    assert_eq!(refusal(&stack, "acp-two").await, expected);
    let live = stack.record("s1").await;
    let ended = ExtTurnRecord {
        status: TurnStatus::Completed,
        ..live.clone()
    };
    assert!(
        swap_record(&stack.deps, Some(&live), Some(&ended))
            .await
            .unwrap()
    );
    stack.data.lock().unwrap().working = true;
    assert_eq!(refusal(&stack, "acp-two").await, expected);
    untouched(&stack);
}

// Prevents: a conversation's limits left behind with the harness that knew
// how to hold it to them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_with_limits_does_not_move() {
    let stack = switch_stack().await;
    let limits = json!({ "allow": ["home::look"], "ask": ["*"], "unheld": true });
    let sent = json!({ "session_id": "s1", "message": "hello",
        "options": { "functions": limits } });
    crate::functions::send::handle(&stack.deps, request(sent))
        .await
        .unwrap();
    let live = stack.record("s1").await;
    let ended = ExtTurnRecord {
        status: TurnStatus::Completed,
        ..live.clone()
    };
    assert!(
        swap_record(&stack.deps, Some(&live), Some(&ended))
            .await
            .unwrap()
    );
    let (code, text) = (
        "not_switchable",
        "What this chat may do was set where it started",
    );
    let refused = format!("{:?}", refusal(&stack, "acp-two").await);
    assert!(
        refused.contains(code) && refused.contains(text),
        "{refused}"
    );
    untouched(&stack);
}

// Prevents: a queued message lost, or run by the wrong agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_messages_refuse_the_switch() {
    let stack = switch_stack().await;
    start(&stack, "first").await;
    crate::functions::send::handle(
        &stack.deps,
        request(json!({"session_id":"s1","message":"later"})),
    )
    .await
    .unwrap();
    let live = stack.record("s1").await;
    let ended = ExtTurnRecord {
        status: TurnStatus::Completed,
        ..live.clone()
    };
    assert!(
        swap_record(&stack.deps, Some(&live), Some(&ended))
            .await
            .unwrap()
    );
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "queued_messages",
            "This chat has queued messages for Fake. Remove them or let them run, then switch."
        )
    );
    untouched(&stack);
}

// Prevents: a chat that can't be switched for a message no client shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notification_a_stop_held_does_not_refuse_it() {
    let stack = switch_stack().await;
    let turn = start(&stack, "first").await;
    let text = AgentMessage::user_text("[notification] fired");
    let origin = json!({ "notification": true, "binding": "sub_1" });
    crate::functions::send::inject(&stack.deps, "s1", text, Some("e_fire_sub_1"), Some(&origin))
        .await
        .unwrap();
    let stopped = crate::functions::stop::handle(&stack.deps, stop_req(None)).await;
    assert!(stopped.unwrap().stopping);
    let ended = json!({ "session_id": "s1", "turn_id": turn, "kind": "completed",
        "status": "cancelled" });
    ext_turn::report(&stack.deps, report_req(ended))
        .await
        .unwrap();

    handle(&stack.deps, req("acp-two")).await.unwrap();

    // Resume finds no turn to go on from yet, and leaves it to the person's next message.
    let request = crate::held_queue::ResumeQueuedRequest {
        session_id: "s1".into(),
    };
    let answer = crate::held_queue::resume(&stack.deps, request).await;
    assert_eq!(answer.unwrap().resumed, 0);
    let held = crate::state::is_queued_held(&stack.deps.iii, "s1", "e_fire_sub_1", 1000).await;
    assert!(held.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_card_refuses_the_switch() {
    let stack = switch_stack().await;
    let turn = finished_turn(&stack).await;
    let ask = serde_json::from_value(json!({"questions":[{"header":"Builds","question":"How?",
        "options":[{"label":"Isolate"},{"label":"Allow-list"}]}]}))
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "open_card",
            "This chat has a question or permission card waiting for an answer. Answer or dismiss it, then switch."
        )
    );
    untouched(&stack);
}

// Prevents: an observer created for the old agent firing into the new one unnoticed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observers_refuse_and_the_first_three_are_named() {
    let stack = switch_stack().await;
    for (n, label) in ["deploy finished", "ci green", "child reviewer", "nightly"]
        .into_iter()
        .enumerate()
    {
        store_observer(&stack, &observer(label, n as i64 + 1)).await;
    }
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "observing",
            "This chat has observers that would notify it: deploy finished, ci green, child reviewer and 1 more. Remove them in the chat's observers panel, then switch."
        )
    );
    untouched(&stack);
}

// Prevents: a chat that can never move because of a half-registered or expired observer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn placeholders_and_expired_observers_do_not_block() {
    let stack = switch_stack().await;
    let mut placeholder = observer("registering", 1);
    placeholder.observer_id = None;
    let mut expired = observer("old", 2);
    expired.lifecycle.expires_at = Some(1);
    for binding in [placeholder, expired] {
        store_observer(&stack, &binding).await;
    }
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: an observer claimed before its deadline, whose delivery waits on the
// lock, landing in the new agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_observer_whose_delivery_is_in_flight_blocks() {
    let stack = switch_stack().await;
    let mut expired = observer("old", 2);
    expired.lifecycle.expires_at = Some(1);
    store_observer(&stack, &expired).await;
    let in_flight = stack.deps.deliveries.enter(&expired.id);
    assert_eq!(refusal(&stack, "acp-two").await["reason"], "observing");
    untouched(&stack);
    drop(in_flight);
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: the checks read before a turn, a delivery or a send holding the
// session lock is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_switch_waits_for_the_session_lock() {
    let stack = switch_stack().await;
    let guard = stack.deps.locks.guard("s1").await;
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            handle(&stack.deps, req("acp-two"))
        )
        .await
        .is_err(),
        "the switch ran without the session lock"
    );
    assert!(stack.calls("session::get").is_empty());
    untouched(&stack);
    drop(guard);
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: a claimed observer whose delivery waits on the lock, or a recurring
// observer, landing in the new agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spent_but_stored_observer_and_a_recurring_observer_block() {
    for (once, fires) in [(true, 1), (false, 0)] {
        let stack = switch_stack().await;
        let mut binding = observer("nightly", 1);
        (binding.lifecycle.once, binding.fires) = (once, fires);
        store_observer(&stack, &binding).await;
        assert_eq!(refusal(&stack, "acp-two").await["reason"], "observing");
        untouched(&stack);
    }
}

// Prevents: a sub-agent's work cut off by a switch, and a dead agent's
// read-only child blocking the chat forever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_sub_agent_refuses_but_a_read_only_one_does_not() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().children = vec![
        json!({"session_id":"c2","status":"working","metadata":{"parent_session_id":"s1","read_only":true}}),
        json!({"session_id":"c1","status":"idle","metadata":{"parent_session_id":"s1"}}),
        json!({"session_id":"g1","status":"working","metadata":{"parent_session_id":"c1"}}),
    ];
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "subagent_working",
            "A sub-agent of this chat is still working. Wait for it to finish or stop it, then switch."
        )
    );
    untouched(&stack);
    stack.data.lock().unwrap().children.truncate(1);
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: two harnesses' turn state on one chat after a switch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_releases_forgets_moves_and_marks_the_chat() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let answer = handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(
        answer,
        SwitchResponse {
            session_id: "s1".into(),
            from: "acp-fake".into(),
            to: "acp-two".into()
        }
    );
    assert_eq!(
        stack.calls("acp-fake::harness::release"),
        vec![json!({"session_id":"s1"})]
    );
    assert!(
        ext_turn::get_record(&stack.deps, "s1")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        stack.calls("session::set-harness"),
        vec![json!({"session_id":"s1","harness":"acp-two",
        "unset":["model","thinking_level","speed","account_in_use"]})]
    );
    let entry = stack
        .appended("s1")
        .into_iter()
        .find(|e| e["custom"]["custom_type"] == "harness_switch")
        .expect("switch entry");
    assert_eq!(
        entry["custom"]["data"],
        json!({"from":"acp-fake","to":"acp-two"})
    );
    let order: Vec<&str> = stack
        .data
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter_map(|(f, p)| match f.as_str() {
            "acp-fake::harness::release" => Some("release"),
            "harness::state::compare-and-set"
                if p["scope"] == ext_turn::SCOPE && p["value"].is_null() =>
            {
                Some("forget")
            }
            "session::set-harness" => Some("set-harness"),
            "session::append" if p["custom"]["custom_type"] == "harness_switch" => Some("entry"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["release", "forget", "set-harness", "entry"]);
}

// Prevents: a run that whoever follows it waits for in vain, because the chat went to
// another agent while it stood at its usage limit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_while_the_chat_waits_for_its_limit_ends_the_run() {
    // Nothing goes wrong, the wait can't be read, or the turn can't be cleared.
    for (unread, stuck) in [(false, false), (true, false), (false, true)] {
        switch_at_a_limit(unread, stuck).await;
    }
}

async fn switch_at_a_limit(unread: bool, stuck: bool) {
    let stack = switch_stack().await;
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.limits.carry_on = true;
    *stack.deps.config.write().await = std::sync::Arc::new(cfg);
    start(&stack, "hello").await;
    let live = stack.record("s1").await;
    let resets_at_ms = crate::types::message::AgentMessage::now_ms() + 3_600_000;
    let failure = json!({ "code": crate::accounts::USAGE_LIMIT_CODE, "retryable": false,
        "details": { "usage_limit": true, "resets_at_ms": resets_at_ms } });
    let failed = ExtTurnRecord {
        status: TurnStatus::Failed,
        failure: Some(serde_json::from_value(failure).unwrap()),
        retry: true,
        ended_at: Some(crate::types::message::AgentMessage::now_ms()),
        ..live.clone()
    };
    let swapped = swap_record(&stack.deps, Some(&live), Some(&failed)).await;
    assert!(swapped.unwrap());
    crate::limit_wait::foreign_turn_ended(&stack.deps, &failed).await;
    let waits = crate::limit_wait::holds_report(&stack.deps, "s1").await;
    assert!(waits.unwrap());

    {
        let mut data = stack.data.lock().unwrap();
        data.fail_scope = unread.then_some(crate::limit_wait::SCOPE);
        data.fail_record_swap = stuck;
    }
    let switched = handle(&stack.deps, req("acp-two")).await;
    assert_eq!(switched.is_err(), unread || stuck);
    stack.data.lock().unwrap().fail_scope = None;
    // An event gets no answer. These calls do, and only after the event before them.
    let last = ext_turn::get_record(&stack.deps, "s1").await.unwrap();
    assert_eq!(last.is_some(), unread || stuck);
    let waits = crate::limit_wait::holds_report(&stack.deps, "s1").await;
    assert_eq!(waits.unwrap(), unread, "refused, it waits on");
    let ends = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    let told = |end: &&Value| end["turn_id"] == failed.turn_id && end["terminal"] == true;
    assert_eq!(ends.iter().filter(told).count(), usize::from(!unread));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_agent_refuses_and_nothing_changes() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    for (reason, message) in [
        (
            "turn",
            "Fake is still finishing its last turn. Try again in a moment.",
        ),
        (
            "subagent",
            "Fake still has a sub-agent working in the background. Wait for it to finish or stop it, then switch.",
        ),
        (
            "background",
            "Fake still runs a command in the background. Wait for it to finish or stop it, then switch.",
        ),
        (
            "card",
            "Fake waits for your answer. Answer or dismiss it, then switch.",
        ),
        (
            "message",
            "A message for Fake still waits in this chat. Let it through or remove it, then switch.",
        ),
    ] {
        stack.data.lock().unwrap().release = json!({"status":"busy","reason":reason});
        assert_eq!(
            refusal(&stack, "acp-two").await,
            refused("agent_busy", message)
        );
    }
    assert!(
        ext_turn::get_record(&stack.deps, "s1")
            .await
            .unwrap()
            .is_some()
    );
    not_moved(&stack);
}

// Crash prefix: nothing done. Prevents: a chat moved while its old agent may still run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_that_fails_refuses_and_the_chat_stays() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().fail_release = true;
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(body["reason"], "release_failed");
    let message = body["message"].as_str().unwrap();
    assert!(
        message.starts_with("Fake did not let go of this chat (")
            && message.contains("release crashed")
            && message.ends_with(
                "). It may already have ended its agent session for this chat; the chat is still in Fake. Try the switch again."
            ),
        "{message}"
    );
    not_moved(&stack);
    start(&stack, "again").await;
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
}

// Crash prefix: released, row kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_that_dies_after_the_release_leaves_the_chat_on_the_old_harness() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().fail_record_swap = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two"))
            .await
            .unwrap_err()
            .to_string(),
        format!(
            "harness/state: The switch to Two did not finish: the harness could not clear its record of the chat's last turn. {RELEASED_TAIL}"
        )
    );
    assert_eq!(stack.calls("acp-fake::harness::release").len(), 1);
    assert!(
        ext_turn::get_record(&stack.deps, "s1")
            .await
            .unwrap()
            .is_some()
    );
    assert!(stack.calls("session::set-harness").is_empty());
    stack.data.lock().unwrap().fail_record_swap = false;
    start(&stack, "again").await;
    assert_eq!(stack.record("s1").await.harness, "acp-fake");
}

// Crash prefix: released and forgotten, harness unchanged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_that_dies_after_forget_leaves_the_chat_on_the_old_harness() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().fail_set_harness = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two"))
            .await
            .unwrap_err()
            .to_string(),
        format!(
            "harness/dependency: The switch to Two did not finish: the new harness could not be saved ({SET_HARNESS_ERROR}). {RELEASED_TAIL}"
        )
    );
    assert!(
        ext_turn::get_record(&stack.deps, "s1")
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(stack.data.lock().unwrap().harness, json!("acp-fake"));
    assert!(
        !stack
            .appended("s1")
            .iter()
            .any(|e| e["custom"]["custom_type"] == "harness_switch")
    );
    stack.data.lock().unwrap().fail_set_harness = false;
    start(&stack, "again").await;
    assert_eq!(stack.record("s1").await.harness, "acp-fake");
}

// Prevents: a person told an agent session ended when no release was called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_move_from_an_unlisted_agent_says_nothing_was_released() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().harness = json!("acp-gone");
    stack.data.lock().unwrap().fail_set_harness = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two"))
            .await
            .unwrap_err()
            .to_string(),
        format!(
            "harness/dependency: The switch to Two did not finish: the new harness could not be saved ({SET_HARNESS_ERROR}). The chat is still in acp-gone. Try the switch again."
        )
    );
    assert_eq!(stack.data.lock().unwrap().harness, json!("acp-gone"));
    assert!(stack.calls("acp-gone::harness::release").is_empty());
}

// Crash prefix: moved, divider lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_switch_whose_entry_is_lost_still_moved_the_chat() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().fail_append = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two")).await.unwrap().to,
        "acp-two"
    );
    assert_eq!(stack.data.lock().unwrap().harness, json!("acp-two"));
    stack.data.lock().unwrap().fail_append = false;
    start(&stack, "after").await;
    assert_eq!(stack.record("s1").await.harness, "acp-two");
}

// Prevents: a Stop or a status that still reaches the old agent's turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_and_status_after_a_switch_reach_the_new_agent() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let status_req = crate::functions::status::StatusRequest {
        session_id: "s1".into(),
        verbose: true,
    };
    assert!(
        !crate::functions::stop::handle(&stack.deps, stop_req(None))
            .await
            .unwrap()
            .stopping
    );
    assert!(
        crate::functions::status::handle(&stack.deps, status_req.clone())
            .await
            .unwrap()
            .is_none()
    );
    let turn = start(&stack, "after").await;
    assert_eq!(stack.record("s1").await.harness, "acp-two");
    assert!(
        crate::functions::stop::handle(&stack.deps, stop_req(None))
            .await
            .unwrap()
            .stopping
    );
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        stack.calls("acp-two::harness::cancel"),
        vec![json!({"session_id":"s1","turn_id":turn})]
    );
    assert!(stack.calls("acp-fake::harness::cancel").is_empty());
    let report = crate::functions::status::handle(&stack.deps, status_req)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.turn_id.as_deref(), Some(turn.as_str()));
}

// Prevents: a chat stuck on an agent whose entry was removed or whose worker is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_leaves_an_unlisted_agent_without_a_release() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().harness = json!("acp-gone");
    assert_eq!(
        handle(&stack.deps, req("acp-two")).await.unwrap().from,
        "acp-gone"
    );
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .all(|(f, _)| !f.ends_with("::harness::release"))
    );
    assert_eq!(stack.data.lock().unwrap().harness, json!("acp-two"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unlisted_agent_that_still_registers_release_is_released() {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("acp-gone::harness::release");
    let stack = Stack::new().await.with_registry(&ids).await;
    stack.data.lock().unwrap().harness = json!("acp-gone");
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(
        stack.calls("acp-gone::harness::release"),
        vec![json!({"session_id":"s1"})]
    );
}

// Prevents: an old agent released for nothing on a session-manager that cannot store the switch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_session_manager_refuses_before_the_release() {
    let ids: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| *id != "session::set-harness")
        .collect();
    let stack = Stack::new().await.with_registry(&ids).await;
    foreign_session(&stack);
    let error = handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert_eq!(error.code(), "harness/dependency");
    assert!(
        error.to_string().contains("session::set-harness"),
        "{error}"
    );
    untouched(&stack);
}

//! `harness::switch` over the foreign-turn mock of `ext_turn_tests.rs`:
//! `acp-fake` is the chat's harness, `acp-two` the one it moves to.
use super::*;
use crate::bindings::{Binding, BindingTarget, Lifecycle, OwnerScope};
use crate::functions::ext_turn::tests::{
    SWITCH_REGISTRY, Stack, foreign_session, report_req, request, start,
};
use crate::functions::ext_turn::{self, ExtTurnRecord, swap_record};
use crate::types::turn::TurnStatus;
use serde_json::{Value, json};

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
fn wake(label: &str, created_at: i64) -> Binding {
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
async fn arm(stack: &Stack, binding: &Binding) {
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

// Prevents: a wake armed for the old agent firing into the new one unnoticed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn armed_wakes_refuse_and_the_first_three_are_named() {
    let stack = switch_stack().await;
    for (n, label) in ["deploy finished", "ci green", "child reviewer", "nightly"]
        .into_iter()
        .enumerate()
    {
        arm(&stack, &wake(label, n as i64 + 1)).await;
    }
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "armed_wake",
            "This chat has observers that would wake it: deploy finished, ci green, child reviewer and 1 more. Remove them in the chat's observers panel, then switch."
        )
    );
    untouched(&stack);
}

// Prevents: a chat that can never move because of a half-registered or expired observer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn placeholders_and_expired_wakes_do_not_block() {
    let stack = switch_stack().await;
    let mut placeholder = wake("registering", 1);
    placeholder.observer_id = None;
    let mut expired = wake("old", 2);
    expired.lifecycle.expires_at = Some(1);
    for binding in [placeholder, expired] {
        arm(&stack, &binding).await;
    }
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: a claimed wake whose delivery waits on the lock, or a recurring
// observer, landing in the new agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spent_but_stored_wake_and_a_recurring_observer_block() {
    for (once, fires) in [(true, 1), (false, 0)] {
        let stack = switch_stack().await;
        let mut binding = wake("nightly", 1);
        (binding.lifecycle.once, binding.fires) = (once, fires);
        arm(&stack, &binding).await;
        assert_eq!(refusal(&stack, "acp-two").await["reason"], "armed_wake");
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

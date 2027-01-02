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
fn with(mut body: Value, key: &str, value: &str) -> Value {
    body[key] = json!(value);
    body
}
fn not_switchable(why: &str, message: &str) -> Value {
    with(refused("not_switchable", message), "why", why)
}
/// The chat's lines about a move, of one type.
pub(crate) fn lines(stack: &Stack, custom_type: &str) -> Vec<Value> {
    let entries = stack.appended("s1").into_iter();
    entries
        .filter(|e| e["message"]["custom_type"] == custom_type)
        .map(|e| {
            let message = &e["message"];
            assert_eq!(message["content"][0]["text"], message["details"]["message"]);
            message["details"].clone()
        })
        .collect()
}
/// The one line of the chat's move.
pub(crate) fn moved_line(stack: &Stack) -> Value {
    let mut lines = lines(stack, "harness_switch");
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
}
/// The one line of a move that left the chat with Fake.
fn failed_line(stack: &Stack) -> Value {
    let mut lines = lines(stack, "harness_switch_failed");
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
}
fn stored_move(stack: &Stack) -> Value {
    let key = (crate::handover::SCOPE.to_string(), "s1".to_string());
    let data = stack.data.lock().unwrap();
    data.state.get(&key).cloned().unwrap_or_default()
}
async fn tell(stack: &Stack, turn: &str, more: Value) {
    let mut report = json!({"session_id":"s1","turn_id":turn,"kind":"completed"});
    for (key, value) in more.as_object().unwrap() {
        report[key] = value.clone();
    }
    ext_turn::report(&stack.deps, report_req(report))
        .await
        .unwrap();
}
/// The worker that runs acp-two's turns, as the engine names it.
fn two() -> crate::ask_store::RelayCaller {
    crate::ask_store::RelayCaller {
        worker_id: Some("conn-two".into()),
        worker_name: Some("two".into()),
        activation: false,
    }
}
/// The new agent's worker asks for the earlier part, before the turn's message.
async fn render(stack: &Stack) -> crate::handoff::Handoff {
    render_as(stack, &two()).await
}
async fn render_as(
    stack: &Stack,
    caller: &crate::ask_store::RelayCaller,
) -> crate::handoff::Handoff {
    let before_entry_id = stack.record("s1").await.user_entry_id;
    assert!(before_entry_id.is_some());
    let req = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id,
    };
    crate::handoff::render(&stack.deps, req, caller)
        .await
        .unwrap()
        .unwrap()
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
            .any(|e| e["message"]["custom_type"] == "harness_switch")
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
pub(crate) async fn switch_stack() -> Stack {
    let stack = Stack::new().await.with_switch_workers().await;
    foreign_session(&stack);
    {
        let mut data = stack.data.lock().unwrap();
        data.patch_meta = true;
        data.metadata = json!({});
    }
    stack
}
pub(crate) async fn finished_turn(stack: &Stack) -> String {
    let turn = start(stack, "hello").await;
    ext_turn::report(
        &stack.deps,
        report_req(json!({"session_id":"s1","turn_id":turn,"kind":"completed"})),
    )
    .await
    .unwrap();
    turn
}
fn observer(label: &str, created_at: i64) -> Binding {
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
async fn store_observer(stack: &Stack, binding: &Binding) {
    crate::state::cas_binding(&stack.deps.iii, None, binding, 1000)
        .await
        .unwrap();
}

// Prevents: a chat moved into an agent that cannot take a started chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_that_cannot_take_a_started_chat_is_refused() {
    let stack = switch_stack().await;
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

// Prevents: a legacy, read-only or archived chat moved to an agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn legacy_read_only_and_archived_chats_are_not_switchable() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().harness = Value::Null;
    stack.data.lock().unwrap().metadata = json!({"agent": "claude-code"});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        json!({"code":"switch_refused",
        "message":"This chat was started by an older version of claude-code, so its harness can't change. Start a new chat in Two instead.",
        "reason":"not_switchable","why":"old_version","session_id":"s1","from":"claude-code","to":"acp-two"})
    );
    foreign_session(&stack);
    stack.data.lock().unwrap().metadata = json!({"read_only": true});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        not_switchable(
            "read_only",
            "This chat is read-only, so its harness can't change. Start a new chat in Two instead."
        )
    );
    stack.data.lock().unwrap().metadata = json!({"archived_at": 7});
    assert_eq!(
        refusal(&stack, "acp-two").await,
        not_switchable(
            "archived",
            "This chat is archived, so its harness can't change. Take it out of the archive, then switch."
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
        not_switchable(
            "sub_agent",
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
    // iii's own agent doesn't take it over either.
    for target in ["acp-two", "iii"] {
        let refused = format!("{:?}", refusal(&stack, target).await);
        assert!(
            refused.contains(code) && refused.contains(text),
            "{target}: {refused}"
        );
    }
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

// Prevents: a person told that the agent works while it waits for them, or not
// told what it waits for.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_open_card_refuses_the_switch_and_is_named() {
    let stack = switch_stack().await;
    let turn = start(&stack, "hello").await;
    let open: ext_turn::AskOpenRequest = serde_json::from_value(json!({
        "session_id": "s1", "turn_id": turn, "question_id": "p1",
        "request": {"questions": [{"header": "Permission", "question": "Run rm -rf build",
            "options": [{"label": "Allow once"}, {"label": "Reject"}]}]},
    }))
    .unwrap();
    ext_turn::ask_open(&stack.deps, open).await.unwrap();
    assert_eq!(
        refusal(&stack, "acp-two").await,
        with(
            refused(
                "open_card",
                "Fake is waiting for your permission on a card in this chat. Allow or decline it, then switch."
            ),
            "card",
            "permission"
        )
    );
    untouched(&stack);

    let stack = switch_stack().await;
    let turn = finished_turn(&stack).await;
    // The header alone does not make a question of the harness's own a permission.
    let ask = serde_json::from_value(
        json!({"questions":[{"header":"Permission","question":"How?",
        "options":[{"label":"Isolate"},{"label":"Allow-list"}]}]}),
    )
    .unwrap();
    crate::ask_store::accept(&stack.deps, "s1", &turn, "q1", &ask)
        .await
        .unwrap();
    assert_eq!(
        refusal(&stack, "acp-two").await,
        with(
            refused(
                "open_card",
                "Fake asked you a question in this chat that is still open. Answer or dismiss it, then switch."
            ),
            "card",
            "question"
        )
    );
    untouched(&stack);
}

// Prevents: a person sent to the observers panel to remove what brings them
// their sub-agent's result.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_that_has_not_reported_is_no_observer_to_remove() {
    let stack = switch_stack().await;
    let mut report = observer("child Reader", 1);
    let mode = crate::child_report::Mode::All;
    report.source = Some(crate::child_report::source("c1", "s1", "Reader", mode));
    store_observer(&stack, &report).await;
    store_observer(&stack, &observer("ci green", 2)).await;
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "subagent_working",
            "Reader, a sub-agent of this chat, has not reported back yet, and its result comes to this chat. Wait for it or stop it, then switch."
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
            to: "acp-two".into(),
            pending: None,
            earlier: None,
        }
    );
    assert_eq!(
        stack.calls("acp-fake::harness::release"),
        vec![json!({"session_id":"s1","moves":true})]
    );
    assert!(
        ext_turn::get_record(&stack.deps, "s1")
            .await
            .unwrap()
            .is_none()
    );
    let history = stack.data.lock().unwrap().metadata[handover::PAST_KEY].clone();
    assert_eq!(history[0]["to"], "acp-two");
    assert_eq!(
        stack.calls(SET_HARNESS_FN),
        vec![
            json!({"session_id":"s1","harness":"acp-two","set":{"earlier_harnesses":history},
        "unset":["model","thinking_level","speed","model_options","account_in_use","pending_handover"]})
        ]
    );
    let said = "Handing over from Fake to Two.";
    assert_eq!(
        moved_line(&stack),
        json!({"message":said,"from":"acp-fake","to":"acp-two","state":"handing_over",
            "now":"acp-two","old_agent":{"name":"Fake"},"new_agent":{"name":"Two"}})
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
            "harness::state::compare-and-set"
                if p["scope"] == crate::handover::SCOPE && p["value"]["written"] == false =>
            {
                Some("store")
            }
            "session::append" if p["message"]["custom_type"] == "harness_switch" => Some("entry"),
            _ => None,
        })
        .collect();
    assert_eq!(
        order,
        ["release", "forget", "store", "set-harness", "entry"]
    );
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
    ] {
        stack.data.lock().unwrap().release = json!({"status":"busy","reason":reason});
        assert_eq!(
            refusal(&stack, "acp-two").await,
            refused("agent_busy", message)
        );
    }
    // A worker that knows what runs says it, on one line.
    let runs = json!({"status":"busy","reason":"background","what":"npm run dev,\nWatch CI"});
    stack.data.lock().unwrap().release = runs;
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "agent_busy",
            "Fake still runs a command in the background: npm run dev, Watch CI. Wait for it to finish or stop it, then switch."
        )
    );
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
    let line = failed_line(&stack);
    assert_eq!(
        (&line["state"], &line["now"]),
        (&json!("failed"), &json!("acp-fake"))
    );
    let said = line["message"].as_str().unwrap();
    assert!(
        said.starts_with(
            "Handing over from Fake to Two failed: Fake did not let go of this chat ("
        ) && said.ends_with(" The chat is still with Fake."),
        "{said}"
    );
    // The worker runs, so its refusal stands.
    assert!(body["worker_gone"].is_null());
    let anyway = SwitchRequest {
        anyway: true,
        ..req("acp-two")
    };
    let error = handle(&stack.deps, anyway).await.unwrap_err();
    assert!(error.to_string().contains("release_failed"), "{error}");
    not_moved(&stack);
    // Tried twice with nothing in between, told once.
    assert_eq!(failed_line(&stack), line);
    start(&stack, "again").await;
    assert_eq!(stack.calls("acp-fake::harness::turn").len(), 2);
}

// Prevents: a chat that leaves an agent whose worker is away without a word, or
// one held for ever by it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_leaves_a_worker_that_is_gone_when_the_person_says_so() {
    let without_fake: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| !id.starts_with("acp-fake::"))
        .collect();
    for registry_knows in [true, false] {
        let mut stack = switch_stack().await;
        finished_turn(&stack).await;
        if registry_knows {
            stack = stack.with_registry(&without_fake).await;
        } else {
            stack.data.lock().unwrap().release_gone = true;
        }
        let mut expected = refused(
            "release_failed",
            "Fake can't let go of this chat: its worker is not running. The chat is still in Fake. Start it and try again, or hand the chat over anyway: what Fake remembers of it is then lost.",
        );
        expected["worker_gone"] = json!(true);
        assert_eq!(refusal(&stack, "acp-two").await, expected);
        not_moved(&stack);
        assert!(lines(&stack, "harness_switch_failed").is_empty());
        let anyway = SwitchRequest {
            anyway: true,
            ..req("acp-two")
        };
        assert_eq!(handle(&stack.deps, anyway).await.unwrap().to, "acp-two");
        let line = moved_line(&stack);
        assert_eq!(line["state"], "handing_over");
        assert_eq!(line["old_agent"]["name"], "Fake");
    }
}

// Prevents: an agent whose worker goes away before its first turn in the chat
// shown by its id, right under the line that names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_that_is_gone_before_its_first_turn_keeps_its_name() {
    let without_two: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| !id.starts_with("acp-two::"))
        .collect();
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    assert_eq!(
        handle(&stack.deps, req("acp-two")).await.unwrap().to,
        "acp-two"
    );
    let stack = stack.with_registry(&without_two).await;
    let body = refusal(&stack, "acp-fake").await;
    assert_eq!(body["worker_gone"], true);
    let message = body["message"].as_str().unwrap();
    assert!(
        message.starts_with("Two can't let go of this chat: its worker is not running."),
        "{message}"
    );
    let anyway = SwitchRequest {
        anyway: true,
        ..req("acp-fake")
    };
    handle(&stack.deps, anyway).await.unwrap();
    let mut back = lines(&stack, "harness_switch");
    back.retain(|line| line["to"] == "acp-fake");
    assert_eq!(back.len(), 1, "{back:?}");
    assert_eq!(back[0]["old_agent"]["name"], "Two");
}

// Prevents: a person asked about a worker that is gone when it runs and only the
// agent was removed from its settings, and that agent shown by its id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_leaves_a_removed_agent_and_says_what_may_change() {
    let mut ids: Vec<&str> = SWITCH_REGISTRY
        .into_iter()
        .filter(|id| !id.starts_with("acp-fake::"))
        .collect();
    ids.push("fake::agents::list");
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let stack = stack.with_registry(&ids).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert!(stack.calls("acp-fake::harness::release").is_empty());
    let line = moved_line(&stack);
    assert!(
        line["message"]
            .as_str()
            .unwrap()
            .starts_with("Handing over from Fake to Two.")
    );
    assert!(
        line["permissions"]
            .as_str()
            .unwrap()
            .contains("without an approval gate")
    );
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
    assert!(lines(&stack, "harness_switch").is_empty());
    assert_eq!(
        failed_line(&stack)["reason"],
        format!("The new harness could not be saved ({SET_HARNESS_ERROR}).")
    );
    assert_eq!(stored_move(&stack), Value::Null);
    stack.data.lock().unwrap().fail_set_harness = false;
    start(&stack, "again").await;
    assert_eq!(stack.record("s1").await.harness, "acp-fake");
}

// Prevents: the line of the move before a failed one left at "handing over".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_that_fails_gives_the_one_before_it_back() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let before = stored_move(&stack);
    stack.data.lock().unwrap().fail_set_harness = true;
    handle(&stack.deps, req("acp-fake")).await.unwrap_err();
    assert_eq!(stored_move(&stack), before);
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({"earlier":"taken"})).await;
    assert_eq!(moved_line(&stack)["state"], "done");
}

// Prevents: a chat that moved told as one that did not, and its old agent named
// as the one that has it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_whose_answer_was_lost_is_a_move() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().lose_set_harness_answer = true;
    assert_eq!(
        handle(&stack.deps, req("acp-two")).await.unwrap().to,
        "acp-two"
    );
    assert_eq!(moved_line(&stack)["now"], "acp-two");
    assert!(lines(&stack, "harness_switch_failed").is_empty());
}

// Prevents: a person told that the chat is with one agent when nobody can say.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_nobody_can_confirm_says_so_until_the_next_message() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    stack.data.lock().unwrap().lose_session_at_set_harness = true;
    let error = handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert!(
        error.to_string().ends_with(
            "It is not known whether the chat is in Fake or Two now: its next message shows it."
        ),
        "{error}"
    );
    let line = failed_line(&stack);
    assert!(line["now"].is_null(), "{line}");
    assert!(lines(&stack, "harness_switch").is_empty());
    stack.data.lock().unwrap().fail_session_get = false;
    start(&stack, "go on").await;
    assert_eq!(stack.record("s1").await.harness, "acp-two");
    assert_eq!(moved_line(&stack)["now"], "acp-two");
}

// Prevents: a person told an agent session ended when no release was called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_move_from_an_unlisted_agent_says_nothing_was_released() {
    let stack = switch_stack().await;
    stack.data.lock().unwrap().harness = json!("acp-gone");
    stack.data.lock().unwrap().fail_set_harness = true;
    let anyway = SwitchRequest {
        anyway: true,
        ..req("acp-two")
    };
    assert_eq!(
        handle(&stack.deps, anyway).await.unwrap_err().to_string(),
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
    assert!(lines(&stack, "harness_switch").is_empty());
    stack.data.lock().unwrap().fail_append = false;
    start(&stack, "after").await;
    assert_eq!(stack.record("s1").await.harness, "acp-two");
    // The line comes with the next turn, before the person's message.
    moved_line(&stack);
    let last: Vec<Value> = stack.appended("s1").into_iter().rev().take(2).collect();
    assert_eq!(last[1]["message"]["custom_type"], "harness_switch");
    assert_eq!(last[0]["message"]["role"], "user");
}

// Prevents: "done" before the new agent has read the chat, and a line that
// does not say what ran and how much was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_line_is_done_once_the_new_agent_has_read_the_chat() {
    let stack = switch_stack().await;
    let turn = start(&stack, "hello").await;
    let astra = json!({"id":"gpt-6-astra","name":"GPT-6 Astra"});
    tell(&stack, &turn, json!({"model":astra})).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(moved_line(&stack)["old_agent"]["model"], astra);

    // The first turn could not carry the earlier part.
    let turn = start(&stack, "one").await;
    tell(&stack, &turn, json!({"earlier":"owed"})).await;
    assert_eq!(moved_line(&stack)["state"], "handing_over");

    let turn = start(&stack, "two").await;
    let given = render(&stack).await;
    assert_eq!((given.messages, given.calls), (2, 0));
    assert_eq!(moved_line(&stack)["state"], "handing_over");
    let large = json!({"id":"two-large"});
    let first_word = json!({"kind":"progress","earlier":"taken","model":large});
    tell(&stack, &turn, first_word).await;
    let done = moved_line(&stack);
    assert_eq!(
        done["message"],
        "Handed over from Fake (GPT-6 Astra) to Two (two-large). Two got 2 earlier messages."
    );
    assert_eq!(
        (&done["state"], &done["now"]),
        (&json!("done"), &json!("acp-two"))
    );
    let before = stack.record("s1").await.user_entry_id.unwrap();
    assert_eq!(
        done["earlier"],
        json!({"messages":2,"calls":0,"left_out":0,"before_entry_id":before})
    );
    // The first turn completed even though the earlier messages came later.
    assert_eq!(stored_move(&stack), Value::Null);

    // What comes later changes nothing any more.
    tell(
        &stack,
        &turn,
        json!({"status":"failed","reason":"boom","earlier":"taken"}),
    )
    .await;
    assert_eq!(moved_line(&stack), done);
}

// Prevents: a chat with an older worker that never gets past "handing over".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_that_says_nothing_is_done_once_it_asked_and_completed() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "/review").await;
    tell(&stack, &turn, json!({})).await;
    assert_eq!(moved_line(&stack)["state"], "handing_over");
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({})).await;
    assert_eq!(moved_line(&stack)["state"], "done");
}

// Prevents: a failed handover shown as done, or still as failed once a later
// message brought the chat across.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_first_turn_shows_on_the_line_until_one_succeeds() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    let signed_out = json!({"status":"failed","reason":"Two is signed out.","earlier":"owed"});
    tell(&stack, &turn, signed_out).await;
    let failed = moved_line(&stack);
    assert_eq!(
        (&failed["state"], &failed["now"], &failed["reason"]),
        (
            &json!("failed"),
            &json!("acp-two"),
            &json!("Two is signed out.")
        )
    );
    let turn = start(&stack, "again").await;
    let again = moved_line(&stack);
    assert_eq!(again["state"], "handing_over");
    assert!(again["reason"].is_null());
    render(&stack).await;
    tell(&stack, &turn, json!({"earlier":"taken"})).await;
    assert_eq!(moved_line(&stack)["state"], "done");
}

// Prevents: "handing over" for ever after an agent turned the chat down, which
// is not sent to it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_the_new_agent_turned_down_stays_failed() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    let too_long = json!({"status":"failed","reason":"prompt is too long","earlier":"refused"});
    tell(&stack, &turn, too_long).await;
    let failed = moved_line(&stack);
    assert_eq!(
        failed["message"],
        "Handing over from Fake to Two failed: prompt is too long. The chat is with Two now, without the earlier messages."
    );
    let turn = start(&stack, "again").await;
    tell(&stack, &turn, json!({})).await;
    assert_eq!(moved_line(&stack), failed);
}

// Prevents: the line of a move nobody finished saying "handing over" for ever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_goes_on_before_its_agent_read_it_ends_that_line() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    handle(&stack.deps, req("acp-fake")).await.unwrap();
    let both = lines(&stack, "harness_switch");
    assert_eq!(both.len(), 2);
    assert_eq!(
        (&both[0]["state"], &both[0]["now"], &both[0]["reason"]),
        (
            &json!("failed"),
            &json!("acp-fake"),
            &json!("The chat went on to another agent before Two got the earlier messages.")
        )
    );
    assert_eq!(
        (&both[1]["state"], &both[1]["from"], &both[1]["to"]),
        (
            &json!("handing_over"),
            &json!("acp-two"),
            &json!("acp-fake")
        )
    );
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unlisted_agent_that_still_registers_release_is_released() {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("acp-gone::harness::release");
    let stack = Stack::new().await.with_registry(&ids).await;
    stack.data.lock().unwrap().harness = json!("acp-gone");
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(
        stack.calls("acp-gone::harness::release"),
        vec![json!({"session_id":"s1","moves":true})]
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

// Prevents: a queued message that runs under a line that still says "failed".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_message_takes_the_handover_up_again() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "one").await;
    start(&stack, "two").await;
    let limit = json!({"status":"failed","reason":"The limit is reached.","earlier":"owed"});
    tell(&stack, &turn, limit).await;
    assert_ne!(
        stack.record("s1").await.turn_id,
        turn,
        "the queued one runs"
    );
    assert_eq!(moved_line(&stack)["state"], "handing_over");
}

// Prevents: with a worker that does not say what was read, a command after a
// failed turn counting as read, and a chat that says "handing over" for ever
// because that worker does not ask again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_workers_failed_turn_is_settled_by_the_next_message() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({"status":"failed","reason":"boom"})).await;
    assert!(
        moved_line(&stack)["message"]
            .as_str()
            .unwrap()
            .ends_with("failed: boom. The chat is with Two now.")
    );
    let turn = start(&stack, "/review").await;
    tell(&stack, &turn, json!({})).await;
    assert_eq!(moved_line(&stack)["state"], "handing_over");
    let turn = start(&stack, "and now").await;
    tell(&stack, &turn, json!({})).await;
    let line = moved_line(&stack);
    assert_eq!(line["state"], "done");
    assert_eq!(line["earlier"]["messages"], 1);
}

// Prevents: a chat whose first turn the person stopped saying "handing over" for
// ever, as a worker that says nothing of the earlier part does not ask again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_workers_stopped_turn_is_settled_by_the_next_message() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({"status": "cancelled"})).await;
    let line = moved_line(&stack);
    assert_eq!(line["state"], "handing_over");
    assert!(line["reason"].is_null(), "{line}");
    let turn = start(&stack, "and now").await;
    tell(&stack, &turn, json!({})).await;
    let line = moved_line(&stack);
    assert_eq!(line["state"], "done");
    assert_eq!(line["earlier"]["messages"], 1);
}

// Prevents: a client that opens the line, or anybody else who reads the same
// text, counted as the new agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_new_agents_worker_counts_as_having_asked() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    let console = crate::ask_store::RelayCaller {
        worker_id: Some("conn-ade".into()),
        worker_name: Some("ade".into()),
        activation: false,
    };
    render_as(&stack, &console).await;
    tell(&stack, &turn, json!({})).await;
    let line = moved_line(&stack);
    assert_eq!(line["state"], "handing_over");
    assert!(line["earlier"].is_null());
    // An engine that does not say who calls.
    let turn = start(&stack, "again").await;
    render_as(&stack, &Default::default()).await;
    tell(&stack, &turn, json!({})).await;
    assert_eq!(moved_line(&stack)["state"], "done");
}

// Prevents: a move that never happened, left behind by a crash, told in the chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_that_never_happened_leaves_no_trace() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    // Stored, and then the harness stopped.
    let old = crate::handover::Agent {
        name: "Fake".into(),
        ..Default::default()
    };
    let planned = crate::handover::planned("acp-fake", "acp-three", old, "Three");
    crate::handover::open(&stack.deps, "s1", planned, true)
        .await
        .unwrap();
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(moved_line(&stack)["to"], "acp-two");
}

// Prevents: "handing over" for ever, because a later move that was stored and
// never made took the place of the one that brought the chat here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_that_never_happened_keeps_the_one_before_it() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    // Stored, and then the harness stopped.
    let old = crate::handover::Agent {
        name: "Two".into(),
        ..Default::default()
    };
    let planned = crate::handover::planned("acp-two", "acp-three", old, "Three");
    crate::handover::open(&stack.deps, "s1", planned, true)
        .await
        .unwrap();
    let name = crate::handover::name_of(&stack.deps, "s1", "acp-two").await;
    assert_eq!(name.as_deref(), Some("Two"));
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({"earlier":"taken"})).await;
    let line = moved_line(&stack);
    assert_eq!(
        (&line["to"], &line["state"]),
        (&json!("acp-two"), &json!("done"))
    );
}

// Prevents: the end of one move lost because the next came before its line was
// written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quick_second_move_writes_the_first_ones_end() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let turn = start(&stack, "go on").await;
    render(&stack).await;
    stack.data.lock().unwrap().fail_append = true;
    tell(&stack, &turn, json!({"earlier":"taken"})).await;
    assert_eq!(moved_line(&stack)["state"], "handing_over");
    stack.data.lock().unwrap().fail_append = false;
    handle(&stack.deps, req("acp-fake")).await.unwrap();
    let both = lines(&stack, "harness_switch");
    assert_eq!(
        (&both[0]["state"], &both[1]["state"]),
        (&json!("done"), &json!("handing_over"))
    );
}

// Prevents: a client that asks for the text behind a line of another chat, or
// of a copy, shown this whole chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_earlier_part_of_an_entry_the_chat_never_had_is_an_error() {
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let req = crate::handoff::HandoffRequest {
        session_id: "s1".into(),
        before_entry_id: Some("e_elsewhere".into()),
    };
    let error = crate::handoff::render(&stack.deps, req, &two())
        .await
        .unwrap_err();
    assert_eq!(error.code(), "harness/invalid_request");
    assert!(error.to_string().contains("e_elsewhere"), "{error}");
}

/// The gate's settings of a chat in which the person approved one function.
pub(crate) fn approved_always() -> Value {
    json!({"mode": "manual", "always_allow": [], "mode_set_at": 1, "approved_always":
        [{"function_id": "shell::run", "granted_at": 1, "granted_by": "user_click"}]})
}
pub(crate) async fn switch_stack_with_gate(clears: bool) -> Stack {
    let mut ids = SWITCH_REGISTRY.to_vec();
    ids.push("approval::get-settings");
    if clears {
        ids.push("approval::clear-grants");
    }
    let stack = switch_stack().await.with_registry(&ids).await;
    finished_turn(&stack).await;
    stack
}
async fn folders(stack: &Stack) -> Vec<String> {
    crate::filesystem_grants::roots(&stack.deps.iii, "s1", 1000)
        .await
        .unwrap()
}

// Prevents: approvals that outlast the agent they were given to, and a chat
// that loses its permission mode or its folder with them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standing_approvals_end_before_the_chat_moves() {
    let stack = switch_stack_with_gate(true).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.approvals = approved_always();
        data.metadata = json!({"fs_scope": {"root": "/work"}});
    }
    crate::filesystem_grants::grant(&stack.deps.iii, "s1", "/other".into(), 1000)
        .await
        .unwrap();
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert!(folders(&stack).await.is_empty());
    {
        let data = stack.data.lock().unwrap();
        assert_eq!(data.approvals["approved_always"], json!([]));
        assert_eq!(data.approvals["mode"], "manual");
        assert_eq!(data.metadata["fs_scope"]["root"], "/work");
        let at = |id: &str| data.calls.iter().position(|(f, _)| f == id).unwrap();
        assert!(at("acp-fake::harness::release") < at("approval::clear-grants"));
        assert!(at("approval::clear-grants") < at("session::set-harness"));
        assert!(
            !data
                .calls
                .iter()
                .any(|(f, _)| f == "approval::clear-settings" || f == "approval::set-mode")
        );
    }
    let line = moved_line(&stack);
    assert_eq!(line["approvals_ended"], true);
    assert_eq!(
        line["message"],
        "Handing over from Fake to Two. What you had always allowed Fake in this chat has ended."
    );
}

// Prevents: a chat with nothing to end held back by a gate too old to end it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_without_standing_approvals_never_asks_to_end_them() {
    let stack = switch_stack_with_gate(false).await;
    stack.data.lock().unwrap().approvals = json!({"mode": "auto", "approved_always": [],
        "always_allow": [{"function_id": "state::get", "granted_at": 0, "granted_by": "seed"}]});
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert!(stack.calls("approval::clear-grants").is_empty());
    assert!(moved_line(&stack)["approvals_ended"].is_null());
}

// Prevents: a chat let go although its approvals cannot end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gate_that_cannot_end_the_approvals_keeps_the_chat_where_it_is() {
    let stack = switch_stack_with_gate(false).await;
    stack.data.lock().unwrap().approvals = approved_always();
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "approvals_outdated_gate",
            "What you always allowed in this chat was allowed to Fake and ends when the chat goes to Two, but this engine's approval-gate worker is too old to end it. Update approval-gate, or remove these approvals by hand, then switch."
        )
    );
    untouched(&stack);
    stack.data.lock().unwrap().approvals = json!("down");
    assert_eq!(
        refusal(&stack, "acp-two").await,
        refused(
            "approvals_unread",
            "The approval gate did not say what you always allowed in this chat, which ends when the chat goes to Two. Try again in a moment."
        )
    );
    untouched(&stack);
}

// Prevents: a gate that is only stopped taken for none, whose approvals would
// count again once it is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stopped_gate_is_asked_through_its_record_of_the_chat() {
    let seeded = json!({"mode": "auto", "approved_always": [], "mode_set_at": 1, "always_allow":
        [{"function_id": "state::get", "granted_at": 0, "granted_by": "seed"}]});
    let stack = switch_stack().await;
    finished_turn(&stack).await;
    let key = ("approval_settings".to_string(), "s1".to_string());
    let record = |value: Value| {
        let mut data = stack.data.lock().unwrap();
        data.state.insert(key.clone(), value);
    };
    for held in [
        approved_always(),
        json!("not settings"),
        json!({"mode": "auto", "always_allow": "?"}),
    ] {
        record(held.clone());
        assert_eq!(
            refusal(&stack, "acp-two").await,
            refused("approvals_unread", GATE_STOPPED),
            "{held}"
        );
        untouched(&stack);
        assert_eq!(stack.data.lock().unwrap().state[&key], held, "read only");
    }
    record(seeded.clone());
    assert_eq!(refusal(&stack, "acp-two").await["message"], GATE_STOPPED);
    untouched(&stack);
    assert_eq!(stack.data.lock().unwrap().state[&key], seeded, "read only");
}

// Prevents: approvals ended for nothing because the rest could not be read, a
// lost answer taken for a failure, and a line that does not say what ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_line_says_what_really_ended() {
    let allowed = |stack: &Stack| stack.data.lock().unwrap().approvals["approved_always"].clone();
    let stack_with_both = || async {
        let stack = switch_stack_with_gate(true).await;
        stack.data.lock().unwrap().approvals = approved_always();
        crate::filesystem_grants::grant(&stack.deps.iii, "s1", "/other".into(), 1000)
            .await
            .unwrap();
        stack
    };
    // The folders cannot be read: nothing ends.
    let stack = stack_with_both().await;
    stack.data.lock().unwrap().fail_folder_reads = true;
    handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert!(stack.calls("approval::clear-grants").is_empty());
    assert_eq!(allowed(&stack), approved_always()["approved_always"]);
    assert!(
        failed_line(&stack)["reason"]
            .as_str()
            .unwrap()
            .starts_with("What you always allowed in this chat could not be ended (")
    );
    assert_eq!(stored_move(&stack), Value::Null);
    // The gate ended them, and the folders stay.
    let stack = stack_with_both().await;
    stack.data.lock().unwrap().fail_folder_purge = true;
    handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert_eq!(allowed(&stack), json!([]));
    assert_eq!(folders(&stack).await, ["/other"]);
    let line = failed_line(&stack);
    assert!(
        line["reason"]
            .as_str()
            .unwrap()
            .starts_with("Only a part of what you always allowed in this chat has ended (")
    );
    assert!(line["approvals_ended"].is_null());
    assert!(stack.calls("session::set-harness").is_empty());
    // Only the gate's answer is lost.
    let stack = stack_with_both().await;
    stack.data.lock().unwrap().lose_clear_grants_answer = true;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(moved_line(&stack)["approvals_ended"], true);
    assert!(folders(&stack).await.is_empty());
    // Nobody could say whether the chat moved: its line comes with the next turn.
    let stack = stack_with_both().await;
    stack.data.lock().unwrap().lose_session_at_set_harness = true;
    handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert_eq!(failed_line(&stack)["approvals_ended"], true);
    stack.data.lock().unwrap().fail_session_get = false;
    start(&stack, "go on").await;
    assert_eq!(moved_line(&stack)["approvals_ended"], true);
}

// Prevents: a chat that moves with its approvals because the gate stopped after
// the old agent let go.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approvals_that_do_not_end_keep_the_chat_with_the_agent_that_got_them() {
    let stack = switch_stack_with_gate(true).await;
    stack.data.lock().unwrap().approvals = approved_always();
    stack.data.lock().unwrap().fail_clear_grants = true;
    let error = handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert_eq!(error.code(), "harness/dependency");
    assert!(error.to_string().ends_with(RELEASED_TAIL), "{error}");
    assert_eq!(stack.data.lock().unwrap().harness, json!("acp-fake"));
    assert!(stack.calls("session::set-harness").is_empty());
    let line = failed_line(&stack);
    assert_eq!(line["now"], "acp-fake");
    assert_eq!(
        line["reason"],
        "What you always allowed in this chat could not be ended (remote error (offline_denied): gate stopped)."
    );
    assert_eq!(stored_move(&stack), Value::Null);
}

/// The options of a plain chat of the console's.
fn console_options() -> Value {
    json!({"model": "opus-5", "max_turns": 16, "system_prompt": crate::prompt::DEFAULT,
        "skill_context": {"baseline": "- review: reviews a change"},
        "functions": {"allow": ["*"], "expose": "agent_call", "deny": ["approval::*",
            "configuration::ensure", "configuration::register", "shell::workspace::*"]}})
}
/// The console's options with `more` over them.
fn options_with(more: Value) -> Value {
    let mut options = console_options();
    for (key, value) in more.as_object().unwrap() {
        options[key] = value.clone();
    }
    json!({ "options": options })
}

/// A chat of iii's own loop whose last turn is `turn` over a finished one, as
/// the console's plain chat has it: iii's prompt, the list of skills, and what
/// the console denies every chat.
pub(crate) async fn iii_stack(turn: Value) -> Stack {
    let stack = switch_stack().await;
    {
        let mut row = json!({"turn_id": "t_iii", "session_id": "s1", "status": "completed",
            "step": 1, "turn_count": 1, "depth": 0, "created_at": 1, "updated_at": 1,
            "options": console_options()});
        for (key, value) in turn.as_object().unwrap() {
            row[key] = value.clone();
        }
        let mut data = stack.data.lock().unwrap();
        data.harness = json!("iii");
        let key = (crate::state::TURN_SCOPE.to_string(), "s1".to_string());
        data.state.insert(key, row);
    }
    stack
}
fn has_iii_turn(stack: &Stack) -> bool {
    let key = (crate::state::TURN_SCOPE.to_string(), "s1".to_string());
    stack.data.lock().unwrap().state.contains_key(&key)
}

// Prevents: a chat of iii's own that cannot leave, or that leaves without a word
// on what only iii's agent had.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_of_iiis_own_moves_and_says_what_stays() {
    let options = options_with(json!({"system_prompt": "You review.",
        "skill_context": {"filter": ["review"]}, "agent": {"id": "reviewer", "name": "Reviewer"}}));
    let stack = iii_stack(options).await;
    let answer = handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(
        (answer.from.as_str(), answer.to.as_str()),
        ("iii", "acp-two")
    );
    let line = moved_line(&stack);
    assert_eq!(
        line["old_agent"],
        json!({"name": "iii", "model": {"id": "opus-5"}, "profile": "Reviewer"})
    );
    assert_eq!(line["left_behind"], json!(["profile", "skills"]));
    assert_eq!(
        line["message"],
        "Handing over from iii (opus-5) to Two. Not taken along from iii: the profile Reviewer and the skills."
    );
    assert!(!has_iii_turn(&stack), "its turn is no longer the chat's");
    let past = stack.data.lock().unwrap().metadata["earlier_harnesses"].clone();
    assert_eq!(past[0]["harness"], "iii");

    let turn = start(&stack, "go on").await;
    render(&stack).await;
    tell(&stack, &turn, json!({"earlier": "taken"})).await;
    assert_eq!(moved_line(&stack)["state"], "done");
    assert_eq!(stack.calls("acp-two::harness::turn").len(), 1);
}

// Prevents: a person told that "claude-opus-5-6" had the chat, a name only
// iii's model list knows better.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_leaves_iii_names_its_model_as_the_list_does() {
    let options = options_with(json!({"provider": "anthropic"}));
    let stack = iii_stack(options).await;
    stack.data.lock().unwrap().router_model = json!({"id": "opus-5", "provider": "anthropic",
        "display_name": "Opus 5", "context_window": 1000, "max_output_tokens": 100});
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(
        stack.calls("router::models::get"),
        vec![json!({"id": "opus-5", "provider": "anthropic"})]
    );
    let line = moved_line(&stack);
    assert_eq!(
        line["old_agent"]["model"],
        json!({"id": "opus-5", "name": "Opus 5"})
    );
    assert_eq!(line["message"], "Handing over from iii (Opus 5) to Two.");
}

// Prevents: a chat from before sessions named their harness held back, and a
// chat with nothing of its own told that something stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_names_no_harness_is_iiis_and_moves() {
    for stored in [Value::Null, json!("")] {
        let stack = iii_stack(json!({})).await;
        stack.data.lock().unwrap().harness = stored;
        handle(&stack.deps, req("acp-two")).await.unwrap();
        let line = moved_line(&stack);
        assert_eq!(line["message"], "Handing over from iii (opus-5) to Two.");
        assert!(line["left_behind"].is_null());
    }
}

// Prevents: a chat with instructions of its own that leaves without a word on them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn instructions_of_its_own_are_named() {
    let options = options_with(json!({"system_prompt": "Answer in rhymes."}));
    let stack = iii_stack(options).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert_eq!(moved_line(&stack)["left_behind"], json!(["instructions"]));
}

// Prevents: the prompt every chat of a deployment has called this chat's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deployments_own_default_prompt_is_nobodys_choice() {
    for (prompt, stays) in [
        ("We answer briefly.", Value::Null),
        ("Rhyme.", json!(["instructions"])),
    ] {
        let stack = iii_stack(options_with(json!({"system_prompt": prompt}))).await;
        stack.data.lock().unwrap().stored_prompt = Some("We answer briefly.");
        handle(&stack.deps, req("acp-two")).await.unwrap();
        assert_eq!(moved_line(&stack)["left_behind"], stays, "{prompt}");
    }
}

// Prevents: a hook that runs in every chat told as one this chat loses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_hooks_of_this_chat_or_its_profile_are_its_own() {
    let hook = |more: Value| {
        let mut hook = json!({"id": "h", "target": "test::hook", "args": {}, "filters": {}});
        for (key, value) in more.as_object().unwrap() {
            hook[key] = value.clone();
        }
        hook
    };
    let of_reviewer = json!({"input.agent_id": {"$eq": "reviewer"}});
    for (hook, profile, own) in [
        (hook(json!({})), Some("reviewer"), false),
        (hook(json!({"args": {"sessions": ["s*"]}})), None, false),
        (hook(json!({"args": {"sessions": ["s2"]}})), None, false),
        (hook(json!({"args": {"sessions": ["s1"]}})), None, true),
        (hook(json!({"filters": of_reviewer})), None, false),
        (hook(json!({"filters": of_reviewer})), Some("writer"), false),
        (
            hook(json!({"filters": of_reviewer})),
            Some("reviewer"),
            true,
        ),
    ] {
        let stack = Stack::with_hooks(json!([hook])).await;
        let bound = stack.deps.hooks.any_bound_to("s1", profile);
        assert_eq!(bound, own, "{hook} {profile:?}");
    }
}

// Prevents: a turn of iii's loop that goes on, or ends, in a chat that has left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_working_chat_of_iiis_own_stays() {
    let from_iii = |reason: &str, message: &str| {
        let mut body = refused(reason, message);
        body["from"] = json!("iii");
        body
    };
    let working = from_iii(
        "turn_running",
        "iii is still working on this chat. Wait for the turn to end or stop it, then switch.",
    );
    for turn in [
        json!({"status": "running"}),
        json!({"status": "awaiting_functions"}),
        json!({"continues": true}),
    ] {
        let stack = iii_stack(turn).await;
        assert_eq!(refusal(&stack, "acp-two").await, working);
        // One that waits for a yes says so.
        stack.data.lock().unwrap().held_calls = json!([{"function_call_id": "c1"}]);
        assert_eq!(refusal(&stack, "acp-two").await["card"], "permission");
        untouched(&stack);
    }
    // The turn has ended, and somebody still waits to hear so.
    let finishing = from_iii(
        "agent_busy",
        "iii is still finishing its last turn. Try again in a moment.",
    );
    let stack = iii_stack(json!({"owes_completion": true})).await;
    assert_eq!(refusal(&stack, "acp-two").await, finishing);
    untouched(&stack);
    let stack = iii_stack(json!({})).await;
    let compaction = stack.deps.compactions.begin("s1", "c1").expect("free");
    assert_eq!(
        refusal(&stack, "acp-two").await,
        from_iii(
            "agent_busy",
            "iii is compacting this chat. Wait until it is done, then switch."
        )
    );
    untouched(&stack);
    drop(compaction);
    // The turn has ended, its last step has not.
    let step = stack.deps.turn_activity.guard("s1").await;
    assert_eq!(refusal(&stack, "acp-two").await, finishing);
    untouched(&stack);
    assert!(has_iii_turn(&stack));
    drop(step);
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_chat_and_a_side_chat_of_iiis_own_stay() {
    let held = json!({"options": {"model": "m", "max_turns": 16,
        "metadata": {"fs_scope": {"root": "/work", "boundary": "workspace"}}}});
    for (turn, metadata, why) in [
        (held, json!({}), "held"),
        (json!({}), json!({"held_to_reads": "s1"}), "held"),
        (json!({}), json!({"side_chat_of": "p"}), "side_chat"),
    ] {
        let stack = iii_stack(turn).await;
        stack.data.lock().unwrap().metadata = metadata;
        let body = refusal(&stack, "acp-two").await;
        assert_eq!(
            (&body["reason"], &body["why"]),
            (&json!("not_switchable"), &json!(why))
        );
        untouched(&stack);
        assert!(has_iii_turn(&stack));
    }
}

// Prevents: a chat with a limit of its own handed to an agent that would not
// keep to it, and every chat taken for limited by what all of them are denied.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_with_a_limit_of_its_own_stays() {
    let clients = json!([
        "approval::*",
        "configuration::register",
        "configuration::ensure",
        "shell::workspace::*"
    ]);
    let with_rules = |more: &[&str]| {
        let mut deny = clients.as_array().unwrap().clone();
        deny.extend(more.iter().map(|pattern| json!(pattern)));
        json!({"allow": ["*"], "deny": deny, "expose": "agent_call"})
    };
    let rules = json!(["!shell::exec", "state::get", {"function": "secrets::*", "action": "deny"},
        {"function": "web::fetch", "action": "allow"}]);
    let deployment = with_rules(&["secrets::*", "shell::exec"]);
    for (functions, rules, limited) in [
        // The console's with and without an approval gate, and a sender's that
        // names no deny.
        (with_rules(&[]), Value::Null, false),
        (deployment.clone(), rules.clone(), false),
        (json!({"allow": ["*"]}), Value::Null, false),
        // A profile's, a worker's own, one that names nothing, and none.
        (json!({"allow": ["coder::*"]}), rules.clone(), true),
        (with_rules(&["harness::send"]), rules.clone(), true),
        (with_rules(&["web::fetch"]), rules.clone(), true),
        (json!({"allow": []}), Value::Null, true),
        (Value::Null, Value::Null, true),
        // Deny rules on a deployment that has no gate are nobody's.
        (deployment.clone(), Value::Null, true),
    ] {
        let stack = iii_stack(options_with(json!({"functions": functions.clone()}))).await;
        stack.data.lock().unwrap().gate_rules = rules;
        if limited {
            let mut expected = not_switchable(
                "limited",
                "This chat could only call some functions, and Two doesn't keep to a limit of iii's. Start a new chat in Two instead.",
            );
            expected["from"] = json!("iii");
            assert_eq!(refusal(&stack, "acp-two").await, expected, "{functions}");
            untouched(&stack);
            assert!(has_iii_turn(&stack));
        } else {
            handle(&stack.deps, req("acp-two")).await.unwrap();
            assert!(moved_line(&stack)["left_behind"].is_null(), "{functions}");
        }
    }
}

// Prevents: a chat that asks the person before some calls handed to an agent
// that would not ask, although it may call everything else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_asks_first_stays() {
    for functions in [
        json!({"allow": ["*"], "ask": ["shell::exec"]}),
        json!({"allow": ["*"], "ask": []}),
        json!({"allow": ["*"], "ask_each": ["shell::exec"]}),
    ] {
        let stack = iii_stack(options_with(json!({"functions": functions.clone()}))).await;
        let mut expected = not_switchable(
            "limited",
            "This chat asks you first about some functions, and Two doesn't keep to a limit of iii's. Start a new chat in Two instead.",
        );
        expected["from"] = json!("iii");
        assert_eq!(refusal(&stack, "acp-two").await, expected, "{functions}");
        untouched(&stack);
        assert!(has_iii_turn(&stack));
    }
}

// Prevents: a copy nobody wrote in yet that loses the limit of the chat it was
// made from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unwritten_copy_has_the_limit_of_its_source() {
    let turn_of = |session: &str| (crate::state::TURN_SCOPE.to_string(), session.to_string());
    let session = |id: &str, from: Value| {
        json!({"session_id": id, "status": "idle", "harness": "iii", "metadata": {},
            "forked_from": from})
    };
    let limited = json!({"functions": {"allow": ["coder::*"]}});
    // `s1` is a copy of `middle`, a copy of `source`; only that one ran.
    let copy_of = |options: Value| async move {
        let stack = iii_stack(options_with(options)).await;
        {
            let mut data = stack.data.lock().unwrap();
            let mut turn = data.state.remove(&turn_of("s1")).unwrap();
            turn["session_id"] = json!("source");
            data.state.insert(turn_of("source"), turn);
            for (id, from) in [
                ("s1", json!("middle")),
                ("middle", json!("source")),
                ("source", Value::Null),
            ] {
                data.sessions.insert(id.into(), session(id, from));
            }
        }
        stack
    };
    let stack = copy_of(limited.clone()).await;
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(
        (&body["reason"], &body["why"]),
        (&json!("not_switchable"), &json!("limited"))
    );
    untouched(&stack);
    // Nobody can say: the chat it comes from is deleted, or not read.
    let stack = copy_of(limited.clone()).await;
    {
        let mut data = stack.data.lock().unwrap();
        data.state.remove(&turn_of("source"));
        data.sessions.insert("source".into(), Value::Null);
    }
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(body["reason"], "limits_unread");
    assert_eq!(
        body["message"],
        "This chat is a copy of one that is deleted, so the harness can't check what it may call. Send it a message in iii first, then switch."
    );
    let stack = copy_of(limited).await;
    let unreadable = json!({"session_id": 1});
    stack
        .data
        .lock()
        .unwrap()
        .sessions
        .insert("middle".into(), unreadable);
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(body["reason"], "limits_unread");
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .ends_with("Try again in a moment.")
    );
    untouched(&stack);
    // A source without a limit holds nothing back.
    let stack = copy_of(json!({})).await;
    handle(&stack.deps, req("acp-two")).await.unwrap();
}

// Prevents: a compaction that starts while the chat moves and writes iii's
// summary into another agent's chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_compaction_starts_while_a_chat_moves() {
    let stack = iii_stack(json!({})).await;
    let (tell, seen) = std::sync::mpsc::channel();
    let compactions = stack.deps.compactions.clone();
    let look = move || tell.send(compactions.begin("s1", "c1").is_none()).unwrap();
    stack.data.lock().unwrap().during = Some(("session::set-harness", Box::new(look)));
    handle(&stack.deps, req("acp-two")).await.unwrap();
    assert!(seen.try_recv().unwrap(), "claimed until the chat has moved");
    assert!(!stack.deps.compactions.is_running("s1"), "and not after");

    // One asked for meanwhile waits for the move, and then has no chat of iii's.
    let stack = iii_stack(json!({})).await;
    let lock = stack.deps.locks.guard("s1").await;
    let moving = stack.deps.compactions.begin_move("s1").unwrap();
    let deps = stack.deps.clone();
    let asked = tokio::spawn(async move {
        let claimed = crate::compaction::claim(&deps, "s1", "c1").await;
        claimed.map(|running| running.is_some())
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(!asked.is_finished());
    stack.data.lock().unwrap().harness = json!("acp-two");
    drop(moving);
    drop(lock);
    let error = asked.await.unwrap().unwrap_err();
    assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
    assert!(!stack.deps.compactions.is_running("s1"));
}

// Prevents: a chat called limited because nobody could be asked, or because the
// gate that denies the same to every chat is stopped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_limit_that_cannot_be_checked_is_not_claimed() {
    let denied = json!({"functions": {"allow": ["*"], "deny": ["approval::*", "shell::exec"]}});
    let stack = iii_stack(options_with(denied.clone())).await;
    stack.data.lock().unwrap().gate_rules = json!("down");
    let mut expected = refused(
        "limits_unread",
        "The harness couldn't check what this chat may call. Try again in a moment.",
    );
    expected["from"] = json!("iii");
    assert_eq!(refusal(&stack, "acp-two").await, expected);
    untouched(&stack);
    let stack = iii_stack(options_with(denied)).await;
    stack.data.lock().unwrap().gate_rules = json!(["!shell::exec"]);
    stack.data.lock().unwrap().gate_stopped = true;
    assert_eq!(refusal(&stack, "acp-two").await["message"], GATE_STOPPED);
    untouched(&stack);
}

// Prevents: a cap on a chat's tokens or cost that ends without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_with_a_cap_stays() {
    for cap in [
        json!({"max_total_tokens": 1000}),
        json!({"max_cost_usd": 1.5}),
        json!({"budget_ledger": {"id": "run-1"}}),
    ] {
        let stack = iii_stack(options_with(cap.clone())).await;
        let mut expected = not_switchable(
            "limited",
            "This chat has a limit on its tokens or its cost, and Two doesn't keep to a limit of iii's. Start a new chat in Two instead.",
        );
        expected["from"] = json!("iii");
        assert_eq!(refusal(&stack, "acp-two").await, expected, "{cap}");
        untouched(&stack);
    }
}

// Prevents: a side chat that has not been written in yet left without the
// options of its conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_keeps_its_conversations_options() {
    let stack = iii_stack(json!({})).await;
    stack.data.lock().unwrap().side_chats =
        vec![json!({"session_id": "side", "metadata": {"side_chat_of": "s1"}})];
    let busy = stack.deps.locks.guard("side").await;
    let body = refusal(&stack, "acp-two").await;
    assert_eq!(body["reason"], "agent_busy");
    assert_eq!(
        body["message"],
        "A side chat of this chat is busy. Try again in a moment."
    );
    drop(busy);
    handle(&stack.deps, req("acp-two")).await.unwrap();
    let lock = crate::side_chat::load_lock(&stack.deps, "side")
        .await
        .unwrap();
    assert!(lock.is_some());
    let turn = crate::state::get_turn(&stack.deps.iii, "side", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.options.model, "opus-5");
}

// Prevents: iii's record of the turn before, left behind by a failed removal,
// that speaks for the new agent's turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_leftover_turn_of_iiis_never_speaks_for_the_new_agent() {
    let stack = iii_stack(json!({"status": "failed"})).await;
    stack.data.lock().unwrap().fail_turn_delete = true;
    handle(&stack.deps, req("acp-two")).await.unwrap();
    start(&stack, "go on").await;
    assert!(has_iii_turn(&stack), "still not removed");
    let before = stack.calls("session::set-status").len();
    crate::session_status::repair(&stack.deps, "s1")
        .await
        .unwrap();
    assert_eq!(
        stack.calls("session::set-status").len(),
        before,
        "the new agent's running turn owns the status"
    );
    let turn = stack.record("s1").await.turn_id;
    tell(&stack, &turn, json!({"earlier": "owed"})).await;
    stack.data.lock().unwrap().fail_turn_delete = false;
    start(&stack, "and on").await;
    assert!(!has_iii_turn(&stack), "gone with the next turn");
}

// Prevents: a chat of iii's own that did not move and forgot its profile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_move_leaves_iiis_turn_as_it_was() {
    let stack = iii_stack(json!({})).await;
    stack.data.lock().unwrap().fail_set_harness = true;
    let error = handle(&stack.deps, req("acp-two")).await.unwrap_err();
    assert!(
        error
            .to_string()
            .ends_with("The chat is still in iii. Try the switch again."),
        "{error}"
    );
    assert!(has_iii_turn(&stack));
}

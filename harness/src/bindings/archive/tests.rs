//! Over the isolated SDK transport of `ext_turn_tests.rs`: `s1` is a root
//! conversation, `sub` its sub-agent and `side` a side chat of the sub-agent.
use super::*;
use crate::bindings::{BindingTarget, Lifecycle, OwnerScope, SourceSpec};
use crate::functions::ext_turn::tests::Stack;
use crate::state::{BINDING_SCOPE, TURN_SCOPE};

const CRON: &str = "cron::on-tick";

mod back;
mod cut_off;
mod held;
mod pause;
mod undo;
mod unreadable;

fn observer(id: &str, owner: &str) -> Binding {
    Binding {
        id: id.into(),
        observer_id: None,
        source: Some(SourceSpec {
            function_id: CRON.into(),
            namespace: None,
            args: None,
            filters: None,
        }),
        owner: OwnerScope {
            session_id: owner.into(),
            root_session_id: None,
        },
        target: BindingTarget {
            function_id: crate::functions::SEND_ID.into(),
            payload: Some(json!({ "session_id": owner, "label": "every hour" })),
            event_into: None,
        },
        conditions: vec![],
        lifecycle: Lifecycle::default(),
        capability: None,
        dedup_key: None,
        fires: 0,
        claimed_at: None,
        paused_at: None,
        gap: None,
        created_at: 0,
    }
}

fn once(id: &str, owner: &str) -> Binding {
    let mut binding = observer(id, owner);
    binding.lifecycle.once = true;
    binding
}

/// The three sessions, archived long ago or not, each with a finished turn.
async fn stack(archived: bool) -> Stack {
    let stack = Stack::new().await;
    {
        let mut data = stack.data.lock().unwrap();
        for (id, metadata) in [
            ("s1", json!({})),
            ("sub", json!({ "parent_session_id": "s1" })),
            (
                "side",
                json!({ "parent_session_id": "", "side_chat_of": "sub" }),
            ),
        ] {
            data.sessions
                .insert(id.into(), json!({ "session_id": id, "metadata": metadata }));
        }
    }
    for id in ["s1", "sub", "side"] {
        put_turn(&stack, id, "completed");
    }
    if archived {
        set_archived(&stack, json!({ "archived_at": 5 }));
    }
    stack
}

fn set_archived(stack: &Stack, metadata: Value) {
    let mut data = stack.data.lock().unwrap();
    data.sessions.get_mut("s1").unwrap()["metadata"] = metadata;
}

/// Archived so long ago that `left_ms` of the undo time are left.
fn archive_with(stack: &Stack, left_ms: i64) {
    let at = AgentMessage::now_ms() - mark::UNDO_MS + left_ms;
    set_archived(stack, json!({ "archived_at": at }));
}

/// The undo time is over now: said here, not waited for.
fn undo_time_ends(stack: &Stack) {
    set_archived(stack, json!({ "archived_at": 5 }));
    stack.deps.archive.undone.send_replace(());
}

fn put_turn(stack: &Stack, session_id: &str, status: &str) {
    stack.data.lock().unwrap().state.insert(
        (TURN_SCOPE.into(), session_id.into()),
        json!({
            "session_id": session_id, "turn_id": "t_last", "status": status,
            "step": 1, "turn_count": 1, "depth": 0,
            "options": { "model": "fake", "max_turns": 16, "functions": { "allow": ["*"] } },
            "created_at": 1, "updated_at": 1
        }),
    );
}

fn store(stack: &Stack, binding: &Binding) {
    stack.data.lock().unwrap().state.insert(
        (BINDING_SCOPE.into(), binding.id.clone()),
        serde_json::to_value(binding).unwrap(),
    );
}

async fn stored(stack: &Stack) -> Vec<String> {
    let mut ids: Vec<String> = stack
        .deps
        .bindings()
        .await
        .list()
        .await
        .unwrap()
        .into_iter()
        .map(|binding| binding.id)
        .collect();
    ids.sort();
    ids
}

async fn read(stack: &Stack, id: &str) -> Binding {
    let bindings = stack.deps.bindings().await;
    bindings.get(id).await.unwrap().expect("the record stays")
}

/// `binding` as an archive leaves it.
fn paused(mut binding: Binding) -> Binding {
    binding.observer_id = None;
    binding.paused_at = Some(7);
    binding
}

/// `binding` with events that were lost and not told yet.
fn with_lost_events(mut binding: Binding) -> Binding {
    binding.gap = Some(Gap {
        since: 7,
        lost: true,
        dropped: 0,
    });
    binding
}

/// `s1`'s meta update, as `session::archive` and `session::unarchive` send it.
async fn meta_updated(stack: &Stack) {
    let event = json!({ "session_id": "s1" });
    let delivered = crate::observed::envelope("session::on-meta-updated", event);
    on_session_meta_updated(&stack.deps, serde_json::from_value(delivered).unwrap())
        .await
        .unwrap();
}

async fn unarchive(stack: &Stack) {
    set_archived(stack, json!({}));
    meta_updated(stack).await;
}

async fn sweep(stack: &Stack) {
    crate::bindings::expiry::sweep(&stack.deps).await;
}

async fn deliver(stack: &Stack, binding: &str) -> DeliverResult {
    deliver_event(stack, binding, json!({ "tick": 1 })).await
}

async fn deliver_event(stack: &Stack, binding: &str, event: Value) -> DeliverResult {
    let metadata = Some(json!({ "__binding": binding }));
    observer_deliver::handle(&stack.deps, event, metadata, None)
        .await
        .unwrap()
}

/// Whether `session_id` was told about a gap with these words.
fn told_of_gap(stack: &Stack, session_id: &str, words: &str) -> bool {
    stack.appended(session_id).iter().any(|entry| {
        entry["entry_id"].as_str().unwrap().starts_with("e_gap_")
            && entry["message"].to_string().contains(words)
    })
}

fn turn(stack: &Stack, session_id: &str) -> Value {
    stack.data.lock().unwrap().state[&(TURN_SCOPE.to_string(), session_id.to_string())].clone()
}

/// The reason the last completion of `s1` gives.
fn completion(stack: &Stack) -> Value {
    let completions = stack.calls(crate::events::ON_TURN_COMPLETED_FN);
    completions.last().cloned().unwrap_or_default()["reason"].clone()
}

/// The entry ids of the messages (not the records) appended to `session_id`.
fn messages(stack: &Stack, session_id: &str) -> Vec<String> {
    stack
        .appended(session_id)
        .iter()
        .filter(|entry| !entry["message"].is_null())
        .map(|entry| entry["entry_id"].as_str().unwrap().to_string())
        .collect()
}

fn recorded(stack: &Stack, session_id: &str, entry_id: &str) -> bool {
    stack
        .appended(session_id)
        .iter()
        .any(|entry| entry["entry_id"] == entry_id)
}

async fn wait_for(what: &str, done: impl Fn() -> bool) {
    for _ in 0..3_000 {
        if done() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_to_an_active_conversation_still_starts_its_turn() {
    let stack = stack(false).await;
    store(&stack, &observer("sub_1", "s1"));

    let result = deliver(&stack, "sub_1").await;

    assert!(result.delivered, "{result:?}");
    assert_eq!(stored(&stack).await, ["sub_1"]);
    assert_ne!(turn(&stack, "s1")["turn_id"], "t_last");
}

// Prevents: a notice about an observer starting a turn in the archived
// conversation, and one left out leaving what waited on the observer open.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_notice_is_not_sent_to_an_archived_conversation() {
    for (archived, sent) in [(true, false), (false, true)] {
        let stack = stack(archived).await;
        inject_notice(
            &stack.deps,
            &once("sub_1", "s1"),
            AgentMessage::user_text("[notification] binding sub_1 was RETIRED"),
            "e_stalespawn_sub_1",
        )
        .await
        .unwrap();
        assert_eq!(messages(&stack, "s1").len(), usize::from(sent));
        assert_eq!(turn(&stack, "s1")["turn_id"] != "t_last", sent);
        assert_eq!(turn(&stack, "s1")["exchange_finished"] == true, archived);
    }
}

// Prevents: an agent told it observes, and its observer paused right after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_archived_conversation_cannot_observe_to_notify_itself() {
    let stack = stack(true).await;
    let request = serde_json::from_value(json!({
        "session_id": "s1", "function_id": "state::on-changed",
    }))
    .unwrap();

    let error = crate::functions::observe::direct_observe(&stack.deps, request)
        .await
        .unwrap_err()
        .to_string();

    assert!(error.contains("this conversation is archived"), "{error}");
    assert!(stored(&stack).await.is_empty());
}

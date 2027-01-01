//! Which chat stopped a run (`crate::calling_chat`): the turn, its status
//! and one transcript entry keep the first one's name.
use super::after_a_stop::{FIRST, arrives_late, step, turn};
use super::sender::{OWN, call_of, invoke, registered, stack, through_function_call};
use super::*;
use crate::functions::stop::{self, StopRequest};
use crate::turn_stopped::TURN_STOPPED;

async fn running() -> Stack {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Running).await;
    stack
}

/// `harness::stop` of `session` as the engine would hand it in: by the agent
/// of a chat, or by a person.
async fn stop_as(stack: &Stack, session: &str, chat: Option<&str>) -> bool {
    let req = StopRequest {
        session_id: session.into(),
        ..Default::default()
    };
    let ctx = match chat {
        Some(chat) => call_of(chat, OWN),
        None => invocation_from("iii-app"),
    };
    let stopped = iii_sdk::scope(ctx, Box::pin(stop::handle_call(&stack.deps, req))).await;
    stopped.unwrap().stopping
}

fn other() -> Value {
    json!({ "kind": "session", "session_id": "other", "title": "Fix login bug" })
}

async fn stopped_by(stack: &Stack, session: &str) -> Value {
    let record = crate::state::get_turn_unhydrated(&stack.deps.iii, session, 1000).await;
    json!(record.unwrap().unwrap().stopped_by)
}

/// What the `stopped` notice in `session` says.
fn notice(stack: &Stack, session: &str) -> String {
    let data = stack.data.lock().unwrap();
    let mut appends = data.calls.iter().filter(|(id, _)| id == "session::append");
    let notice = appends
        .find(|(_, p)| p["session_id"] == session && p["custom"]["data"]["reason"] == "stopped");
    let (_, notice) = notice.expect("the notice");
    notice["custom"]["data"]["message"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The `turn_stopped` entries written to `session`, by entry id.
fn entries(stack: &Stack, session: &str) -> BTreeMap<String, Value> {
    let data = stack.data.lock().unwrap();
    let appends = data.calls.iter().filter(|(id, _)| id == "session::append");
    let of_session = appends
        .filter(|(_, p)| p["session_id"] == session && p["custom"]["custom_type"] == TURN_STOPPED);
    of_session
        .map(|(_, p)| {
            let id = p["entry_id"].as_str().unwrap().to_string();
            (id, p["custom"]["data"].clone())
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chats_stop_is_on_the_turn_its_status_and_one_entry() {
    let stack = running().await;
    assert!(stop_as(&stack, "s", Some("other")).await);
    // Already while it stops.
    assert_eq!(stopped_by(&stack, "s").await, other());
    step(&stack, FIRST).await;
    let ended = turn(&stack).await;
    assert_eq!(ended.status, TurnStatus::Cancelled);
    assert_eq!(json!(ended.stopped_by), other());
    for verbose in [false, true] {
        let req = crate::functions::status::StatusRequest {
            session_id: "s".into(),
            verbose,
        };
        let status = Box::pin(crate::functions::status::handle(&stack.deps, req)).await;
        let status = serde_json::to_value(status.unwrap()).unwrap();
        assert_eq!(status["stopped_by"], other(), "verbose: {verbose}");
    }
    let entries = entries(&stack, "s");
    let data = json!({ "turn_id": FIRST, "stopped_by": other() });
    let id = format!("e_{FIRST}_stopped_by");
    assert_eq!(entries, BTreeMap::from([(id, data)]));
    assert_eq!(notice(&stack, "s"), "stopped by another chat.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_stop_names_nobody_and_writes_no_entry() {
    let stack = running().await;
    assert!(stop_as(&stack, "s", None).await);
    step(&stack, FIRST).await;
    assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
    assert_eq!(stopped_by(&stack, "s").await, Value::Null);
    assert!(entries(&stack, "s").is_empty());
    assert_eq!(notice(&stack, "s"), "stopped by user.");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_stop_wins_whoever_comes_later() {
    for (first, later, expected) in [
        (Some("other"), None, other()),
        (Some("other"), Some("third"), other()),
        (None, Some("other"), Value::Null),
    ] {
        let stack = running().await;
        assert!(stop_as(&stack, "s", first).await);
        assert!(stop_as(&stack, "s", later).await);
        assert_eq!(stopped_by(&stack, "s").await, expected);
        step(&stack, FIRST).await;
        assert_eq!(stopped_by(&stack, "s").await, expected);
        let written = usize::from(!expected.is_null());
        assert_eq!(entries(&stack, "s").len(), written);
    }
}

/// The turn ends on the signal, before the stop could write its record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_ends_before_the_stop_is_written_keeps_the_name() {
    let stack = running().await;
    let by = crate::calling_chat::Sender::session("other", None);
    let cancels = &stack.deps.cancels;
    cancels.stop(FIRST, cancels.tick(None), Some(&by));
    let mut record = turn(&stack).await;
    let session = stack.deps.session().await;
    let ended = crate::turn_loop::finalize_cancelled(&stack.deps, &session, &mut record, "x");
    Box::pin(ended).await.unwrap();
    assert_eq!(stopped_by(&stack, "s").await, json!(by));
}

/// The stop is answered while a step still holds the session, and the harness
/// starts again before it is written on the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_a_restart_finishes_still_names_the_chat() {
    let stack = running().await;
    let _step = stack.deps.locks.guard("s").await;
    assert!(stop_as(&stack, "s", Some("other")).await);
    assert_eq!(stopped_by(&stack, "s").await, Value::Null);

    let next = Deps {
        locks: Default::default(),
        cancels: Default::default(),
        ..stack.deps.clone()
    };
    let notes = stop::flag_cut_at_boot(&next).await;
    assert_eq!(stopped_by(&stack, "s").await, other());
    stop::finish_cut(&next, notes).await;
    assert_eq!(stopped_by(&stack, "s").await, other());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_names_the_same_chat_on_the_whole_tree() {
    let stack = running().await;
    for session in ["child", "grandchild"] {
        stack.reset(session, TurnStatus::Running).await;
    }
    {
        let mut data = stack.data.lock().unwrap();
        data.children.insert("s".into(), vec!["child".into()]);
        data.children
            .insert("child".into(), vec!["grandchild".into()]);
    }
    assert!(stop_as(&stack, "s", Some("other")).await);
    for session in ["s", "child", "grandchild"] {
        assert_eq!(stopped_by(&stack, session).await, other(), "{session}");
    }
}

/// A stop can overtake a message on its way: the turn it starts is stopped
/// from the outset, by that chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_starts_stopped_knows_who_stopped_it() {
    let stack = stack().await;
    stack.reset("s", TurnStatus::Completed).await;
    let written_at = stack.deps.cancels.tick(None);
    stop_as(&stack, "s", Some("other")).await;
    arrives_late(&stack, "hello", written_at).await;
    let started = turn(&stack).await;
    assert_ne!(started.turn_id, FIRST);
    assert!(started.abort);
    assert_eq!(json!(started.stopped_by), other());

    // What a person sends after it is not stopped, and names nobody.
    step(&stack, &started.turn_id).await;
    super::after_a_stop::person_says(&stack, "go on").await;
    let next = turn(&stack).await;
    assert!(!next.abort);
    assert_eq!(next.stopped_by, None);
}

async fn with_stop(stack: &Stack) {
    let deps = stack.deps.clone();
    let stop = iii_sdk::RegisterFunction::new_async(move |req: StopRequest| {
        let deps = deps.clone();
        async move {
            let stopped = Box::pin(stop::handle_call(&deps, req)).await;
            stopped.map_err(iii_sdk::errors::Error::from)
        }
    });
    registered(stack, crate::functions::STOP_ID, stop).await;
}

/// The whole way, as `an_agents_call_in_its_turn_names_its_chat` for a send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agents_stop_in_its_turn_names_its_chat() {
    let stack = running().await;
    with_stop(&stack).await;
    stack.reset("other", TurnStatus::Running).await;
    let engine = stack.deps.engine().await.for_agent_call();
    let stop = json!({ "session_id": "s" });
    invoke(&stack, &engine, "other", crate::functions::STOP_ID, stop).await;
    assert!(turn(&stack).await.abort);
    assert_eq!(stopped_by(&stack, "s").await, other());
}

/// Prevents: any client of the engine blaming a chat for its own stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_made_through_function_call_names_nobody() {
    for activation in [false, true] {
        let stack = running().await;
        with_stop(&stack).await;
        stack.reset("other", TurnStatus::Completed).await;
        let stop = json!({ "session_id": "s" });
        let function = crate::functions::STOP_ID;
        through_function_call(&stack, activation, "other", function, stop).await;
        assert!(turn(&stack).await.abort);
        let by = stopped_by(&stack, "s").await;
        assert_eq!(by, Value::Null, "observer: {activation}");
    }
}

/// An engine or a session-manager that does not answer costs the name, not
/// the stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_lookup_does_not_hold_the_stop() {
    let unnamed = json!({ "kind": "session", "session_id": "other" });
    for (slow, expected) in [
        (("engine::workers::info", ""), Value::Null),
        (("session::get", "other"), unnamed),
    ] {
        let stack = running().await;
        stack.data.lock().unwrap().hang.push(slow);
        let started = std::time::Instant::now();
        assert!(stop_as(&stack, "s", Some("other")).await, "{slow:?}");
        assert!(started.elapsed().as_secs() < 4, "{slow:?}");
        assert_eq!(stopped_by(&stack, "s").await, expected, "{slow:?}");
    }
}

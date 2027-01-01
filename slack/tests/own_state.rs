//! Where the watches are kept: what the worker asks of `state`, and what it
//! does when that says no. A fake engine answers for `state`.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;
mod support;

use std::sync::{Arc, Mutex};

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use slack::WorkerConfig;
use slack::clients::state::Own;
use slack::deps::Deps;
use slack::watches::types::{WatchId, WatchRequest};
use slack::watches::{self, settle, unwatch, watch, watch_status};
use support::own_state::{CLAIM, LIST, State, WRITE};
use support::pages::{cfg, page, slack};
use support::standin::{self, Response, StandIn};
use tokio::sync::RwLock;

type Kept = Arc<Mutex<State>>;

/// A Slack whose channel `C1` the bot is in.
async fn releases() -> StandIn {
    let (slack, _) = slack(|request| match request.path.as_str() {
        "/api/conversations.info" => {
            let channel = json!({ "id": "C1", "name": "releases", "is_member": true });
            Response::json(json!({ "ok": true, "channel": channel }))
        }
        _ => page(vec![]),
    })
    .await;
    slack
}

/// The worker as it starts, on this `state`.
async fn worker(cfg: WorkerConfig, state: &Kept) -> (Deps, fake_engine::FakeEngine) {
    let state = state.clone();
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return Vec::new();
        }
        let function = message["function_id"].as_str().unwrap();
        let mut reply = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function });
        // The SDK's own.
        if function.starts_with("engine::") {
            reply["result"] = Value::Null;
            return vec![reply];
        }
        match state.lock().unwrap().answer(function, &message["data"]) {
            Ok(result) => reply["result"] = result,
            Err((code, why)) => reply["error"] = json!({ "code": code, "message": why }),
        }
        vec![reply]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = Arc::new(RwLock::new(Arc::new(cfg)));
    let deps = Deps::with_secret_fetch(iii, cfg, standin::fetch(Arc::default()));
    (deps, engine)
}

fn channel(id: &str) -> WatchRequest {
    let request = json!({ "watch_id": id, "channel": "C1", "expires_at": "2099-01-01T00:00:00Z" });
    serde_json::from_value(request).unwrap()
}

fn id(id: &str) -> WatchId {
    WatchId {
        watch_id: id.into(),
    }
}

fn asked(state: &Kept) -> Vec<String> {
    state.lock().unwrap().asked()
}

fn stored(state: &Kept) -> Vec<String> {
    state.lock().unwrap().stored.keys().cloned().collect()
}

// Prevents: a call of a function that the namespace does not have, or one that
// goes to another scope.
#[tokio::test]
async fn it_claims_its_namespace_and_calls_nothing_else_of_state() {
    let slack = releases().await;
    let state = Kept::default();
    let (deps, _engine) = worker(cfg(&slack), &state).await;
    watches::load(&deps).await.unwrap();
    assert_eq!(asked(&state), [CLAIM, LIST]);
    watch(&deps, channel("w1")).await.unwrap();
    watch(&deps, channel("w2")).await.unwrap();
    assert_eq!(asked(&state), [WRITE, WRITE]);
    unwatch(&deps, id("w1")).await.unwrap();
    assert_eq!(asked(&state), [WRITE, WRITE], "over what is there");

    let (deps, _engine) = worker(cfg(&slack), &state).await;
    let known = watch_status(&deps, id("w1")).await.unwrap();
    assert!(known.stopped_because.is_some());
    let runs = watch_status(&deps, id("w2")).await.unwrap();
    assert!(runs.stopped_because.is_none());
    assert_eq!(asked(&state), [CLAIM, LIST]);

    // Seven days after the end nobody asks about it any more.
    let later = chrono::Utc::now().timestamp_millis() + 8 * 24 * 3_600_000;
    settle(&deps, later).await;
    assert_eq!(stored(&state), ["w2"]);
    assert!(watch_status(&deps, id("w1")).await.is_err());
    let asked = asked(&state);
    assert!(asked.iter().all(|function| function == WRITE), "{asked:?}");
}

// Prevents: a watch that starts without a place to be kept, and one that never
// starts again once `state` was updated.
#[tokio::test]
async fn without_the_claim_no_watch_starts_and_nothing_is_written() {
    let slack = releases().await;
    for (old, why) in [(true, "older than 0.21.5"), (false, "FORBIDDEN")] {
        let state = Kept::default();
        state.lock().unwrap().old = old;
        state.lock().unwrap().refuses = !old;
        let (deps, _engine) = worker(cfg(&slack), &state).await;
        assert!(watches::load(&deps).await.is_err());
        let refused = watch(&deps, channel("w1")).await.unwrap_err().to_string();
        let kept = "watches are kept in the `state` worker, which";
        assert!(refused.contains(kept) && refused.contains(why), "{refused}");
        assert_eq!(asked(&state), [CLAIM, CLAIM]);
        assert!(stored(&state).is_empty());

        // Once it can, without a restart of this worker.
        state.lock().unwrap().old = false;
        state.lock().unwrap().refuses = false;
        watch(&deps, channel("w1")).await.unwrap();
        assert_eq!(asked(&state), [CLAIM, LIST, WRITE]);
        assert_eq!(stored(&state), ["w1"]);
    }
}

// Prevents: a removed watch of an older `state` read back as a broken one.
#[tokio::test]
async fn a_record_that_was_left_as_null_is_none() {
    let state = Kept::default();
    let left = ("w1".to_string(), Value::Null);
    state.lock().unwrap().stored.extend([left]);
    let (deps, _engine) = worker(WorkerConfig::default(), &state).await;
    let records = Own::default().list(&deps.iii, 5_000).await.unwrap();
    assert!(records.is_empty(), "{records:?}");
}

// Prevents: every later save failing after a restart of `state`.
#[tokio::test]
async fn a_state_that_starts_again_without_the_claim_gets_it_again() {
    let slack = releases().await;
    let state = Kept::default();
    let (deps, _engine) = worker(cfg(&slack), &state).await;
    watch(&deps, channel("w1")).await.unwrap();
    asked(&state);
    state.lock().unwrap().claimed = false;
    watch(&deps, channel("w2")).await.unwrap();
    assert_eq!(asked(&state), [WRITE, CLAIM, WRITE]);
    assert_eq!(stored(&state), ["w1", "w2"]);

    // While it is away a call fails, and the next one is stored.
    state.lock().unwrap().old = true;
    assert!(unwatch(&deps, id("w2")).await.is_err());
    state.lock().unwrap().old = false;
    unwatch(&deps, id("w2")).await.unwrap();
    let kept = state.lock().unwrap().stored["w2"].clone();
    assert_eq!(kept["stopped_because"], "unwatched");
}

//! What a tap on the buttons of a held call decides. A fake engine keeps the
//! state and answers for the approval gate; nothing reaches Telegram.

#[path = "../../judge-typesafe/tests/support/fake_engine.rs"]
mod fake_engine;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use telegram_bot::approval_gate::ApprovalGateStatus;
use telegram_bot::config::WorkerConfig;
use telegram_bot::deps::Deps;
use telegram_bot::functions::{bindings::pending_created, webhook};
use telegram_bot::types::ResolveDecision;

struct World {
    deps: Deps,
    state: Arc<Mutex<BTreeMap<String, Value>>>,
    /// What the gate was asked, as `(function, payload)`.
    asked: Arc<Mutex<Vec<(String, Value)>>>,
    _engine: fake_engine::FakeEngine,
}

/// The gate holds `c1` at `held_at` only. With `runs`, the call it let run is
/// not over: it marks the record and does not answer.
async fn world(held_at: i64, runs: bool) -> World {
    let state = Arc::new(Mutex::new(BTreeMap::from([(
        "session:s1:chat".to_string(),
        json!(7),
    )])));
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let (kept, seen) = (state.clone(), asked.clone());
    let engine = fake_engine::start(move |message| {
        if message["type"] != "invokefunction" {
            return Vec::new();
        }
        let function = message["function_id"].as_str().unwrap().to_string();
        let data = message["data"].clone();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let mut state = kept.lock().unwrap();
        let result = match function.as_str() {
            "state::get" => state.get(&key).cloned().unwrap_or(Value::Null),
            "state::set" => state.insert(key, data["value"].clone()).unwrap_or_default(),
            "state::delete" => state.remove(&key).unwrap_or_default(),
            "approval::resolve" => json!({ "resolved": data["pending_at"] == held_at }),
            "approval::list-pending" => json!({ "pending": [{ "session_id": "s1",
                "function_call_id": "c1", "function_id": "shell::exec",
                "pending_at": held_at, "approved": runs }] }),
            _ => Value::Null,
        };
        if function.starts_with("approval::") {
            seen.lock().unwrap().push((function.clone(), data));
        }
        if runs && function == "approval::resolve" {
            return Vec::new();
        }
        vec![
            json!({ "type": "invocationresult", "invocation_id": message["invocation_id"],
            "function_id": function, "result": result }),
        ]
    })
    .await;
    let iii = Arc::new(register_worker(&engine.url, InitOptions::default()));
    let cfg = WorkerConfig {
        timeout_ms: 300,
        ..WorkerConfig::default()
    };
    let gate = ApprovalGateStatus::new();
    gate.set_present(true);
    gate.finish_loading();
    let mut deps = Deps::new(iii, Arc::new(RwLock::new(Arc::new(cfg))), Arc::new(gate));
    // Nothing listens on the discard port: a message fails to send right away.
    let nowhere = reqwest::Proxy::all("http://127.0.0.1:9").unwrap();
    Arc::get_mut(&mut deps.runtime).unwrap().http =
        reqwest::Client::builder().proxy(nowhere).build().unwrap();
    World {
        deps,
        state,
        asked,
        _engine: engine,
    }
}

impl World {
    /// The gate holds `c1`: the token its message's buttons carry.
    async fn hold(&self, pending_at: i64) -> String {
        let before = self.buttons();
        let record = json!({ "session_id": "s1", "function_call_id": "c1",
            "function_id": "shell::exec", "pending_at": pending_at });
        // The message itself is not sent.
        let record = serde_json::from_value(record).unwrap();
        let _ = pending_created::handle_internal(&self.deps, record).await;
        let new = self.buttons().into_iter().find(|b| !before.contains(b));
        new.expect("the message has buttons of its own")
    }

    fn buttons(&self) -> Vec<String> {
        let state = self.state.lock().unwrap();
        let tokens = state.keys().filter_map(|key| key.strip_prefix("cb:"));
        tokens.map(str::to_string).collect()
    }

    /// Tap Approve, or Approve always: what the person is told.
    async fn approve(&self, token: &str, always: bool) -> String {
        let cfg = self.deps.cfg().await;
        webhook::resolve_callback(&self.deps, token, ResolveDecision::Allow, always, &cfg)
            .await
            .unwrap()
            .to_string()
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn answering_the_first_hold_leaves_the_buttons_of_the_second() {
    let world = world(2, false).await;
    let first = world.hold(1).await;
    let second = world.hold(2).await;

    let told = world.approve(&first, false).await;
    assert!(told.starts_with("Nothing was decided"), "{told}");
    assert_eq!(world.buttons(), [second.as_str()]);

    assert_eq!(world.approve(&second, false).await, "Approved");
    let named: Vec<Value> = world
        .asked()
        .iter()
        .map(|(_, asked)| asked["pending_at"].clone())
        .collect();
    assert_eq!(named, [1, 2]);
    assert!(world.buttons().is_empty());
}

#[tokio::test]
async fn approve_always_stores_a_rule_only_when_the_answer_counted() {
    let world = world(2, false).await;
    let stale = world.hold(1).await;
    for token in [stale.as_str(), "no-such-button"] {
        let told = world.approve(token, true).await;
        assert!(told.starts_with("Nothing was decided"), "{told}");
    }
    let asked = world.asked();
    assert!(
        asked.iter().all(|(f, _)| f != "approval::approve-always"),
        "{asked:?}"
    );

    let current = world.hold(2).await;
    assert_eq!(world.approve(&current, true).await, "Approved always");
    let asked = world.asked();
    let [.., (first, _), (then, rule)] = &asked[..] else {
        panic!("{asked:?}");
    };
    assert_eq!(
        (first.as_str(), then.as_str()),
        ("approval::resolve", "approval::approve-always")
    );
    assert_eq!(rule["function_id"], "shell::exec");
}

#[tokio::test]
async fn approve_always_counts_while_the_call_still_runs() {
    let world = world(1, true).await;
    let token = world.hold(1).await;
    assert_eq!(world.approve(&token, true).await, "Approved always");
    let asked = world.asked();
    assert_eq!(asked.last().unwrap().0, "approval::approve-always");
    assert!(world.buttons().is_empty());
}

#[tokio::test]
async fn an_answer_that_ran_out_of_time_for_another_hold_stores_no_rule() {
    let world = world(2, true).await;
    let token = world.hold(1).await;
    let cfg = world.deps.cfg().await;
    let allow = ResolveDecision::Allow;
    let answer = webhook::resolve_callback(&world.deps, &token, allow, true, &cfg).await;
    assert!(answer.is_err(), "{answer:?}");
    assert_eq!(world.asked().last().unwrap().0, "approval::list-pending");
    assert_eq!(world.buttons(), [token], "the person can tap again");
}

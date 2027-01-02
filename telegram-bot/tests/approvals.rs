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

/// The gate holds `c1` at `held_at` only. With `runs`, it answers once the call
/// it let run is over ([`World::over`]).
async fn world(held_at: i64, runs: bool) -> World {
    let state = Arc::new(Mutex::new(BTreeMap::from([(
        "session:s1:chat".to_string(),
        json!(7),
    )])));
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let (kept, seen) = (state.clone(), asked.clone());
    let mut late = Vec::new();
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
            // A request for a folder is never marked as approved.
            "approval::list-pending" => json!({ "pending": [{ "session_id": "s1",
                "function_call_id": "c1", "function_id": "shell::exec",
                "pending_at": held_at }] }),
            _ => Value::Null,
        };
        if function.starts_with("approval::") {
            seen.lock().unwrap().push((function.clone(), data));
        }
        let reply = json!({ "type": "invocationresult",
            "invocation_id": message["invocation_id"], "function_id": function, "result": result });
        if runs && function == "approval::resolve" {
            late.push(reply);
            return Vec::new();
        }
        let mut replies = vec![reply];
        if function == "test::over" {
            replies.append(&mut late);
        }
        replies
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

    fn rules(&self) -> usize {
        let asked = self.asked();
        let rules = asked
            .iter()
            .filter(|(f, _)| f == "approval::approve-always");
        rules.count()
    }

    /// The call is over: the gate answers, and the bot is done with the buttons.
    async fn over(&self) {
        let over = iii_sdk::CallRequest {
            function_id: "test::over".into(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(2_000),
        };
        self.deps.iii.call(over).await.unwrap();
        for _ in 0..200 {
            if self.buttons().is_empty() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the buttons stayed");
    }
}

#[tokio::test]
async fn answering_the_first_hold_leaves_the_buttons_of_the_second() {
    let world = world(2, false).await;
    let first = world.hold(1).await;
    let second = world.hold(2).await;

    let told = world.approve(&first, false).await;
    assert_eq!(told, "Already answered, or not waiting any more");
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
        assert_eq!(told, "Already answered, or not waiting any more");
    }
    assert_eq!(world.rules(), 0);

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

/// The call runs longer than a tap may wait.
#[tokio::test]
async fn approve_always_stores_its_rule_when_a_long_call_is_over() {
    let world = world(1, true).await;
    let token = world.hold(1).await;
    let told = world.approve(&token, true).await;
    assert!(told.starts_with("Sent"), "{told}");
    assert_eq!(world.rules(), 0);
    world.over().await;
    for _ in 0..200 {
        if world.rules() == 1 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no rule: {:?}", world.asked());
}

#[tokio::test]
async fn a_late_answer_for_another_hold_stores_no_rule() {
    let world = world(2, true).await;
    let token = world.hold(1).await;
    let told = world.approve(&token, true).await;
    assert!(told.starts_with("Sent"), "{told}");
    world.over().await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(world.rules(), 0);
}

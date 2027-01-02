//! `harness::stop` ends a turn whose approved call never returns. The release of
//! a held call runs its target under the session lock the stop waits on: without
//! the race against the stop, the turn went on until the call came back. Drives
//! the production handlers over an isolated mock SDK transport.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::functions::stop;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, oneshot};
use tokio_tungstenite::tungstenite::Message;

mod support;
use support::host;

/// The function that is held, approved, and never returns.
const SLOW: &str = "test::slow";

#[derive(Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    messages: Vec<Value>,
    calls: Vec<(String, Value)>,
}

impl Store {
    fn respond(&mut self, function: &str, data: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), data.clone()));
        let scope = data["scope"].as_str().unwrap_or_default().to_string();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        match function {
            "state::set" | "harness::state::set" => {
                self.state.insert((scope, key), data["value"].clone());
                Ok(json!({}))
            }
            "state::get" | "harness::state::get" => Ok(self
                .state
                .get(&(scope, key))
                .cloned()
                .unwrap_or(Value::Null)),
            "state::delete" | "harness::state::delete" => {
                self.state.remove(&(scope, key));
                Ok(json!({}))
            }
            "state::list" | "harness::state::list" => Ok(json!([])),
            "state::list_keys" => Ok(json!({"keys": []})),
            "harness::state::compare-and-set" => {
                let old = self
                    .state
                    .get(&(scope.clone(), key.clone()))
                    .cloned()
                    .unwrap_or(Value::Null);
                let swapped = old == data["expected"];
                if swapped {
                    self.state.insert((scope, key), data["value"].clone());
                }
                Ok(json!({"swapped": swapped, "current": old}))
            }
            "session::get" => Ok(json!({"meta": {"session_id": "s", "metadata": {}}})),
            "session::ensure" => {
                Ok(json!({"meta": {"session_id": "s", "metadata": {}}, "created": false}))
            }
            "session::messages" => Ok(json!({"messages": self.messages})),
            "session::append" => {
                let entry_id = match &data["entry_id"] {
                    Value::Null => json!(format!("e{}", self.messages.len())),
                    id => id.clone(),
                };
                self.messages.push(json!({
                    "entry_id": entry_id,
                    "message": data["message"],
                    "custom": data["custom"],
                }));
                Ok(json!({"entry_id": entry_id}))
            }
            SLOW => Ok(Value::Null),
            "session::list" => Ok(json!({"sessions": [], "next_cursor": null})),
            "session::set-status" => Ok(json!({"ok": true})),
            // The step is driven by hand instead.
            "harness::turn" => Ok(json!({"message_receipt_id": "receipt"})),
            _ => Err(format!("unexpected mock RPC {function}")),
        }
    }
}

struct Stack {
    deps: Deps,
    store: Arc<Mutex<Store>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(Store::default()));
        let (ready_tx, ready_rx) = oneshot::channel();
        let state = store.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let mut engine = host::Host::default();
            socket
                .send(Message::Text(host::hello().to_string().into()))
                .await
                .unwrap();
            let _ = ready_tx.send(());
            loop {
                let Some(Ok(frame)) = socket.next().await else {
                    break;
                };
                let Ok(message) = serde_json::from_str::<Value>(frame.to_text().unwrap_or(""))
                else {
                    continue;
                };
                if let Some(answer) = engine.answer(&message) {
                    socket
                        .send(Message::Text(answer.to_string().into()))
                        .await
                        .unwrap();
                    continue;
                }
                if message["type"] != "invokefunction" {
                    continue;
                }
                let function = message["function_id"].as_str().unwrap();
                let result = state.lock().unwrap().respond(function, &message["data"]);
                // It never answers.
                if function == SLOW {
                    continue;
                }
                if message["invocation_id"].is_null() {
                    continue;
                }
                let mut reply = json!({"type": "invocationresult",
                    "invocation_id": message["invocation_id"], "function_id": function});
                match result {
                    Ok(value) => reply["result"] = value,
                    Err(error) => reply["error"] = json!({"code": "test_error", "message": error}),
                }
                if socket
                    .send(Message::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        ready_rx.await.unwrap();
        let cfg = WorkerConfig {
            session_timeout_ms: 2_000,
            ..WorkerConfig::default()
        };
        let deps = Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            harness::events::TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        );
        Self {
            deps,
            store,
            server,
        }
    }

    fn turn(&self) -> Value {
        let store = self.store.lock().unwrap();
        store.state[&("harness_turn".to_string(), "s".to_string())].clone()
    }

    /// A turn parked on calls the approval gate holds; the turn's id.
    async fn parked_on(&self, calls: &[&str]) -> String {
        let request = serde_json::from_value(json!({ "session_id": "s", "message": "go",
            "model": "fake", "options": { "functions": { "allow": ["*"] } } }));
        harness::functions::send::start(&self.deps, request.unwrap())
            .await
            .expect("send seeds a turn");
        let mut turn = self.turn();
        turn["status"] = json!("awaiting_functions");
        for call in calls {
            turn["calls"][*call] = json!({ "state": "pending", "function_id": SLOW,
                "held_by": "approval-gate", "held_arguments": {} });
        }
        let id = turn["turn_id"].as_str().unwrap().to_string();
        let key = ("harness_turn".to_string(), "s".to_string());
        self.store.lock().unwrap().state.insert(key, turn);
        id
    }

    /// Approve `call`, and come back once its target runs.
    async fn approve(&self, turn_id: &str, call: &str) -> tokio::task::JoinHandle<Value> {
        let deps = self.deps.clone();
        let request = serde_json::from_value(json!({ "session_id": "s", "turn_id": turn_id,
            "function_call_id": call, "action": "execute" }));
        let released = tokio::spawn(async move {
            let done = harness::deferred::resolve(&deps, request.unwrap()).await;
            serde_json::to_value(done.expect("the release answers")).unwrap()
        });
        let runs = async {
            while !self.called(SLOW) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), runs)
            .await
            .expect("the approved call runs");
        released
    }

    fn called(&self, function: &str) -> bool {
        let store = self.store.lock().unwrap();
        store.calls.iter().any(|(called, _)| called == function)
    }

    /// The function results in the transcript.
    fn results(&self) -> Vec<Value> {
        let store = self.store.lock().unwrap();
        let messages = store.messages.iter().map(|entry| entry["message"].clone());
        messages
            .filter(|m| m["role"] == "function_result")
            .collect()
    }

    async fn stop(&self) -> Value {
        let request = serde_json::from_value(json!({ "session_id": "s" })).unwrap();
        let stopped =
            tokio::time::timeout(Duration::from_secs(5), stop::handle(&self.deps, request))
                .await
                .expect("the stop does not wait for the call");
        serde_json::to_value(stopped.unwrap()).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_cuts_off_an_approved_call_that_never_returns() {
    let stack = Stack::new().await;
    let turn_id = stack.parked_on(&["c1"]).await;
    let released = stack.approve(&turn_id, "c1").await;

    assert_eq!(stack.stop().await["stopping"], true);
    let released = tokio::time::timeout(Duration::from_secs(5), released).await;
    assert_eq!(released.unwrap().unwrap()["resolved"], true);
    let turn = stack.turn();
    assert_eq!(turn["abort"], true);
    assert_eq!(turn["calls"]["c1"]["state"], "done");
    let results = stack.results();
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["details"]["cancelled_by"], "user");
    assert_eq!(results[0]["details"]["effect_unknown"], true);

    // The step the release queued ends the turn, before any model call.
    let step = serde_json::from_value(json!({ "session_id": "s", "turn_id": turn_id,
        "step": turn["step"], "depth": 0 }));
    let ended = harness::turn_loop::run_step(&stack.deps, step.unwrap()).await;
    ended.expect("the step runs");
    assert_eq!(stack.turn()["status"], "cancelled");
}

/// Another call still waits for its approval: no step is queued, so the stop
/// itself ends the turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_a_turn_with_another_call_still_held() {
    let stack = Stack::new().await;
    let turn_id = stack.parked_on(&["c1", "c2"]).await;
    let released = stack.approve(&turn_id, "c1").await;

    assert_eq!(stack.stop().await["stopping"], true);
    let released = tokio::time::timeout(Duration::from_secs(5), released).await;
    assert_eq!(released.unwrap().unwrap()["turn_resumed"], false);
    assert_eq!(stack.turn()["status"], "cancelled");
}

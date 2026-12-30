//! The foreign-turn contract over the wire, against a fake harness worker.
//!
//! The mock engine is also `acp-fake`, an owning worker as the spec's Part 2
//! describes one: the registry lists `acp-fake::harness::{describe,turn,
//! cancel}` (internal, so only the `include_internal` list has them), the
//! fake answers them, and it reports its turns back through
//! `harness::turn::report` the way the engine delivers a worker's call: an
//! `invokefunction` carrying `_caller_worker_id`. The harness runs the
//! functions it registers (`register_all`); clients' `harness::send` and
//! `harness::stop` arrive the same way, and the turn events reach the mock's
//! observers.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::{ON_MESSAGE_QUEUED_FN, ON_TURN_COMPLETED_FN, ON_TURN_STARTED_FN};
use harness::functions::ext_turn::REPORT_ID;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

mod support;
use support::host;

const DESCRIBE: &str = "acp-fake::harness::describe";
const TURN: &str = "acp-fake::harness::turn";
const CANCEL: &str = "acp-fake::harness::cancel";

/// The connection id the engine stamps on the fake worker's calls.
const FAKE_CONNECTION: &str = "conn-acp-fake";

#[derive(Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    /// Session id to its stored harness.
    sessions: BTreeMap<String, Value>,
    /// Every harness -> engine call: `(function_id, data)`.
    calls: Vec<(String, Value)>,
    /// What the registry lists with `include_internal`.
    registry: Vec<&'static str>,
    /// The fake reports `completed` as soon as it took a turn.
    complete_on_turn: bool,
    /// Observer id to the event function it observes.
    observers: HashMap<String, String>,
    /// What the observers received: `(function_id, payload)`.
    events: Vec<(String, Value)>,
    /// The harness's answers to calls the engine delivered to it.
    answers: HashMap<String, Value>,
}

impl Store {
    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn put(&mut self, scope: &str, key: &str, value: Value) {
        if value.is_null() {
            self.state.remove(&(scope.into(), key.into()));
        } else {
            self.state.insert((scope.into(), key.into()), value);
        }
    }

    fn meta(&self, session_id: &str) -> Value {
        json!({
            "session_id": session_id,
            "metadata": {},
            "harness": self.sessions.get(session_id).cloned().unwrap_or(Value::Null),
        })
    }

    /// The engine's (and the fake worker's) answer, and a call the fake
    /// makes back to the harness right after it.
    fn respond(&mut self, function: &str, data: &Value) -> (Result<Value, String>, Option<Value>) {
        self.calls.push((function.into(), data.clone()));
        let scope = data["scope"].as_str().unwrap_or_default();
        let key = data["key"].as_str().unwrap_or_default();
        let session_id = data["session_id"].as_str().unwrap_or_default();
        let answer = match function {
            "engine::functions::list" if data["include_internal"] == true => {
                Ok(json!({ "functions": self.registry.iter()
                    .map(|id| json!({ "function_id": id })).collect::<Vec<_>>() }))
            }
            "engine::functions::list" => Ok(json!({ "functions": [] })),
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            "state::set" | "harness::state::set" => {
                self.put(scope, key, data["value"].clone());
                Ok(json!({}))
            }
            "state::delete" | "harness::state::delete" => {
                self.put(scope, key, Value::Null);
                Ok(json!({}))
            }
            "state::list" | "harness::state::list" => Ok(Value::Array(
                self.state
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v.clone())
                    .collect(),
            )),
            "harness::state::compare-and-set" => {
                let current = self.get(scope, key);
                let swapped = current == data["expected"];
                if swapped {
                    self.put(scope, key, data["value"].clone());
                }
                Ok(json!({ "swapped": swapped, "current": current }))
            }
            "session::create" => {
                let id = "s-fake";
                self.sessions.insert(id.into(), data["harness"].clone());
                Ok(json!({ "session_id": id }))
            }
            "session::get" if self.sessions.contains_key(session_id) => {
                Ok(json!({ "meta": self.meta(session_id) }))
            }
            "session::get" => Ok(Value::Null),
            "session::ensure" => Ok(json!({ "created": false, "meta": self.meta(session_id) })),
            "session::append" => Ok(json!({ "entry_id": data["entry_id"] })),
            "session::set-status" => Ok(json!({})),
            "session::list" => Ok(json!({ "sessions": [] })),
            DESCRIBE => Ok(json!({
                "id": "acp-fake", "name": "Fake", "worker": "fake", "state": "ready",
                "capabilities": { "stop": true },
            })),
            TURN => {
                let then = self
                    .complete_on_turn
                    .then(|| report(session_id, &data["turn_id"], "completed"));
                return (Ok(json!({ "accepted": true })), then);
            }
            CANCEL => {
                let then = report(session_id, &data["turn_id"], "cancelled");
                return (Ok(json!({ "cancelling": true })), Some(then));
            }
            "engine::workers::register" => Ok(json!({ "success": true })),
            "sandbox::adapter::info" => Err("no sandbox router on this engine".into()),
            _ => Err(format!("unexpected mock RPC {function}: {data}")),
        };
        (answer, None)
    }
}

/// The engine delivering `function_id` to the harness, as a worker's call.
fn invocation(function_id: &str, data: Value) -> Value {
    json!({
        "type": "invokefunction",
        "invocation_id": uuid::Uuid::new_v4().to_string(),
        "function_id": function_id,
        "data": data,
    })
}

/// The fake worker's `completed` report of `turn_id`, stamped by the engine.
fn report_data(session_id: &str, turn_id: &Value, status: &str) -> Value {
    json!({ "session_id": session_id, "turn_id": turn_id, "kind": "completed",
        "status": status, "_caller_worker_id": FAKE_CONNECTION })
}

fn report(session_id: &str, turn_id: &Value, status: &str) -> Value {
    invocation(REPORT_ID, report_data(session_id, turn_id, status))
}

struct Stack {
    deps: Arc<Deps>,
    store: Arc<Mutex<Store>>,
    /// Engine -> harness frames.
    push: mpsc::UnboundedSender<Value>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    async fn new(registry: Vec<&'static str>, complete_on_turn: bool) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(Store {
            registry,
            complete_on_turn,
            ..Store::default()
        }));
        let (ready_tx, ready_rx) = oneshot::channel();
        let (push, mut pushed) = mpsc::unbounded_channel::<Value>();
        let state = store.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let text = |value: Value| Message::Text(value.to_string().into());
            let mut engine = host::Host::default();
            socket.send(text(host::hello())).await.unwrap();
            let _ = ready_tx.send(());
            loop {
                let frame = tokio::select! {
                    Some(message) = pushed.recv() => {
                        if let Some(message) = engine.announce(message) {
                            socket.send(text(message)).await.unwrap();
                        }
                        continue;
                    }
                    frame = socket.next() => match frame {
                        Some(Ok(frame)) => frame,
                        _ => break,
                    },
                };
                let Ok(raw) = frame.to_text() else { continue };
                let Ok(message) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if let Some(answer) = engine.answer(&message) {
                    socket.send(text(answer)).await.unwrap();
                    continue;
                }
                if message["type"] == "invocationresult" {
                    let id = message["invocation_id"].as_str().unwrap_or_default();
                    state.lock().unwrap().answers.insert(id.into(), message);
                    continue;
                }
                let activations = host::activations(&message);
                if !activations.is_empty() {
                    let mut store = state.lock().unwrap();
                    for (id, observed) in activations {
                        if let Some(function) = store.observers.get(&id).cloned() {
                            store.events.push((function, observed));
                        }
                    }
                    continue;
                }
                if message["type"] != "invokefunction" {
                    continue;
                }
                let function = message["function_id"].as_str().unwrap_or_default();
                let (result, then) = state.lock().unwrap().respond(function, &message["data"]);
                if !message["invocation_id"].is_null() {
                    let mut reply = json!({ "type": "invocationresult",
                        "invocation_id": message["invocation_id"], "function_id": function });
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err(error) => {
                            reply["error"] = json!({ "code": "test_error", "message": error })
                        }
                    }
                    if socket.send(text(reply)).await.is_err() {
                        break;
                    }
                }
                if let Some(then) = then
                    && socket.send(text(then)).await.is_err()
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
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            harness::events::TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        ));
        harness::functions::register_all(&iii, &deps);
        harness::discovery::seed(&iii, &deps.functions, 2_000, &tokio::sync::Notify::new()).await;
        let stack = Self {
            deps,
            store,
            push,
            server,
        };
        // A client observing the turn events.
        for function in [
            ON_TURN_STARTED_FN,
            ON_TURN_COMPLETED_FN,
            ON_MESSAGE_QUEUED_FN,
        ] {
            stack.observe(function).await;
        }
        stack
    }

    /// A client observes `function` from now on.
    async fn observe(&self, function: &str) {
        let id = format!("client:{function}");
        let observers = |store: &mut Store| store.observers.insert(id.clone(), function.into());
        observers(&mut self.store.lock().unwrap());
        let added = host::observer_added(&id, function, "test::client", json!({}), json!({}));
        self.push.send(added).unwrap();
        let iii = self.deps.iii.clone();
        eventually(&format!("the client observes {function}"), || {
            iii.is_observed(function)
        })
        .await;
    }

    /// Deliver `function_id` to the harness through the engine, and wait for
    /// its answer: the result, or the error body.
    async fn call(&self, function_id: &str, data: Value) -> Result<Value, Value> {
        let frame = invocation(function_id, data);
        let id = frame["invocation_id"].as_str().unwrap().to_string();
        self.push.send(frame).unwrap();
        let store = self.store.clone();
        eventually(&format!("{function_id} answers"), || {
            store.lock().unwrap().answers.contains_key(&id)
        })
        .await;
        let answer = self.store.lock().unwrap().answers.remove(&id).unwrap();
        match answer.get("error") {
            Some(error) => Err(error.clone()),
            None => Ok(answer["result"].clone()),
        }
    }

    /// The fake worker reports `turn_id` ended with `status`, and the
    /// harness's answer.
    async fn report(&self, session_id: &str, turn_id: &str, status: &str) -> Value {
        self.call(REPORT_ID, report_data(session_id, &json!(turn_id), status))
            .await
            .expect("the report answers")
    }

    fn sent(&self, function: &str) -> Vec<Value> {
        self.store
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, data)| data.clone())
            .collect()
    }

    /// The turn events of `session_id`, as `(event, turn_id)`, with the
    /// payload.
    fn events(&self, session_id: &str) -> Vec<(&'static str, Value)> {
        self.store
            .lock()
            .unwrap()
            .events
            .iter()
            .filter(|(_, payload)| payload["session_id"] == session_id)
            .map(|(function, payload)| {
                let name = match function.as_str() {
                    ON_TURN_STARTED_FN => "started",
                    ON_TURN_COMPLETED_FN => "completed",
                    _ => "queued",
                };
                (name, payload.clone())
            })
            .collect()
    }

    async fn events_until(&self, session_id: &str, count: usize) -> Vec<(&'static str, Value)> {
        let store = self.store.clone();
        let sid = session_id.to_string();
        eventually(&format!("{count} turn events"), || {
            store
                .lock()
                .unwrap()
                .events
                .iter()
                .filter(|(_, payload)| payload["session_id"] == sid)
                .count()
                >= count
        })
        .await;
        self.events(session_id)
    }
}

async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

const ROUTABLE: [&str; 3] = [DESCRIBE, TURN, CANCEL];

async fn first_send(stack: &Stack) -> (String, String) {
    let sent = stack
        .call(
            "harness::send",
            json!({ "harness": "acp-fake", "message": "hello" }),
        )
        .await
        .expect("the send is accepted");
    assert_eq!(sent["accepted"], true, "{sent}");
    let session_id = sent["session_id"].as_str().unwrap().to_string();
    let turn_id = sent["turn_id"].as_str().unwrap().to_string();
    (session_id, turn_id)
}

// Prevents: a foreign turn the worker ended that the clients never see end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_foreign_turn_runs_reports_and_ends_the_stream() {
    let stack = Stack::new(ROUTABLE.to_vec(), true).await;

    let (session_id, turn_id) = first_send(&stack).await;

    let events = stack.events_until(&session_id, 2).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0].0, "started");
    assert_eq!(events[0].1["turn_id"], turn_id.as_str());
    assert_eq!(events[1].0, "completed");
    assert_eq!(events[1].1["turn_id"], turn_id.as_str());
    assert_eq!(events[1].1["status"], "completed");
    assert_eq!(events[1].1["terminal"], true);
    let turns = stack.sent(TURN);
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["turn_id"], turn_id.as_str());
    assert_eq!(turns[0]["harness"], "acp-fake");
    // The fake's report was taken: its answer, sent after the event, is the
    // only one not read yet.
    let store = stack.store.clone();
    eventually("the report's answer", || {
        !store.lock().unwrap().answers.is_empty()
    })
    .await;
    let answers: Vec<Value> = stack
        .store
        .lock()
        .unwrap()
        .answers
        .values()
        .map(|answer| answer["result"].clone())
        .collect();
    assert_eq!(answers, vec![json!({ "ok": true })]);
}

// Prevents: a file that a fix changed in another harness missing from the
// history of its activity, or told by a report that says nothing of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_tells_a_file_that_a_fix_changed() {
    let stack = Stack::new(ROUTABLE.to_vec(), false).await;
    let (session_id, turn_id) = first_send(&stack).await;
    let changed = "harness::activities::on-changed";
    stack.observe(changed).await;
    for by_the_fix in [json!(true), json!(false), Value::Null] {
        let mut data = json!({ "session_id": session_id, "turn_id": turn_id, "kind": "progress" });
        if !by_the_fix.is_null() {
            data["file_changed_by_the_fix"] = by_the_fix;
        }
        assert_eq!(stack.call(REPORT_ID, data).await, Ok(json!({ "ok": true })));
    }
    let events = || -> Vec<Value> {
        let events = stack.store.lock().unwrap().events.clone();
        let of_a_fix = |event: &Value| event["op"] == "file_changed_by_the_fix";
        let activity = events
            .into_iter()
            .filter(|(function, _)| function == changed);
        activity.map(|(_, event)| event).filter(of_a_fix).collect()
    };
    eventually("the history hears of the file", || !events().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let told = events();
    assert_eq!(told.len(), 1, "{told:?}");
    let activity = format!("default:harness:agent.session:{session_id}");
    assert_eq!(told[0]["activity_id"], json!(activity));

    // One sub-agent's card ends the turn, and another goes on with the fix.
    let card = json!({ "session_id": session_id, "turn_id": turn_id, "question_id": "q1",
        "request": { "questions": [{ "header": "Permission", "question": "Run ls",
            "options": [{ "label": "Allow once" }, { "label": "Reject" }] }] } });
    let opened = stack.call("harness::ask::open", card).await;
    assert!(opened.is_ok(), "{opened:?}");
    stack.report(&session_id, &turn_id, "completed").await;
    let its_file = json!({ "session_id": session_id, "turn_id": turn_id, "kind": "progress",
        "file_changed_by_the_fix": true });
    assert_eq!(
        stack.call(REPORT_ID, its_file.clone()).await,
        Ok(json!({ "ok": true }))
    );
    eventually("the history hears of that file too", || events().len() == 2).await;
    // No card waits: the turn is over.
    let gone = json!({ "session_id": session_id, "question_id": "q1" });
    let withdrawn = stack.call("harness::ask::withdraw", gone).await;
    assert!(withdrawn.is_ok(), "{withdrawn:?}");
    assert_eq!(
        stack.call(REPORT_ID, its_file).await,
        Ok(json!({ "ok": false, "stale": true }))
    );
}

// Prevents: a message sent mid-turn appended into the running transcript,
// or never run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_mid_turn_runs_after_the_report() {
    let stack = Stack::new(ROUTABLE.to_vec(), false).await;
    let (session_id, first) = first_send(&stack).await;

    let queued = stack
        .call(
            "harness::send",
            json!({ "session_id": session_id, "message": "the second message" }),
        )
        .await
        .expect("the second send is accepted");
    assert_eq!(queued["queued"], true, "{queued}");
    assert_eq!(queued["turn_id"], first.as_str());
    assert_eq!(stack.sent(TURN).len(), 1, "nothing starts mid-turn");

    assert_eq!(
        stack.report(&session_id, &first, "completed").await,
        json!({ "ok": true })
    );

    let events = stack.events_until(&session_id, 4).await;
    let names: Vec<&str> = events.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["started", "queued", "completed", "started"]);
    assert_eq!(events[2].1["turn_id"], first.as_str());
    assert_eq!(events[2].1["terminal"], false);
    let second = events[3].1["turn_id"].as_str().unwrap().to_string();
    assert_ne!(second, first);
    let turns = stack.sent(TURN);
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["turn_id"], second.as_str());
    assert!(
        turns[1]["message"]
            .to_string()
            .contains("the second message"),
        "{}",
        turns[1]
    );

    assert_eq!(
        stack.report(&session_id, &second, "completed").await,
        json!({ "ok": true })
    );
    let events = stack.events_until(&session_id, 5).await;
    assert_eq!(events[4].0, "completed");
    assert_eq!(events[4].1["turn_id"], second.as_str());
    assert_eq!(events[4].1["terminal"], true);
}

// Prevents: a Stop that never reaches the agent, or a turn its cancelled
// report does not end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_reaches_the_worker_and_its_cancelled_report_ends_it() {
    let stack = Stack::new(ROUTABLE.to_vec(), false).await;
    let (session_id, turn_id) = first_send(&stack).await;

    let stopped = stack
        .call("harness::stop", json!({ "session_id": session_id }))
        .await
        .expect("stop answers");
    assert_eq!(stopped, json!({ "stopping": true }));

    // Well inside the 15 s Stop deadline: the worker's report ended it.
    let events = stack.events_until(&session_id, 2).await;
    assert_eq!(
        stack.sent(CANCEL),
        vec![json!({ "session_id": session_id, "turn_id": turn_id })]
    );
    assert_eq!(events[1].0, "completed");
    assert_eq!(events[1].1["turn_id"], turn_id.as_str());
    assert_eq!(events[1].1["status"], "cancelled");
    assert_eq!(events[1].1["terminal"], true);
}

// Prevents: a send to a harness whose worker is gone failing with text a
// person cannot act on, or writing a session first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unavailable_worker_is_refused_for_a_person() {
    let stack = Stack::new(vec![DESCRIBE, CANCEL], true).await;

    let error = stack
        .call(
            "harness::send",
            json!({ "harness": "acp-fake", "message": "hello" }),
        )
        .await
        .expect_err("the send is refused");

    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("harness_unavailable"), "{error}");
    assert!(
        message.contains("Fake is not available: the fake worker is not running."),
        "{error}"
    );
    assert!(stack.sent(TURN).is_empty());
    assert!(stack.sent("session::create").is_empty());
    assert!(stack.sent("session::append").is_empty());
}

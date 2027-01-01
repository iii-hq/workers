//! Which chat is calling (`harness::calling_chat`), against a real engine
//! (`III_ENGINE_BIN`, or `iii` on PATH; skipped without one, except in CI).
//!
//! The name rests on the engine: it writes `caller.worker_id` from the calling
//! connection, over whatever the frame claims, and gives the same id in
//! `engine::workers::info`. So here:
//!
//! - an agent's `harness::send`, made in a whole turn (a person's message, the
//!   queued step, a model that asks for the call), arrives with its `sender`;
//! - so does the harness's own stamped call when it goes over the engine;
//! - an agent's `harness::stop` leaves its `stopped_by` on the run it ends, by either way;
//! - a second client that forges the stamps, the agent's mark, the worker name
//!   `harness` and the harness's connection id is not named, nor is `iii call`;
//! - back on a new connection the harness is known by the new id, and nobody
//!   passes for it with the old one.
//!
//! Real: the engine, the SDK, the harness's registered functions and its turn
//! loop. Stubs: session-manager, state, the queue, context-manager and the
//! model router. No approval gate runs; each chat's own policy allows the one
//! function its agent calls.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine, worker_options};

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use harness::clients::engine::{AGENT_STAMP, SESSION_STAMP};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{
    CallRequest, Dispatch, IIIClient, InitOptions, OutputStream, RegisterFunction, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;
use tokio_tungstenite::tungstenite::Message;

const SEND: &str = "harness::send";
const STOP: &str = "harness::stop";
const PATIENCE: Duration = Duration::from_secs(20);

/// What the stubs answer from memory.
const STORE_FUNCTIONS: [&str; 23] = [
    "state::get",
    "state::set",
    "state::delete",
    "state::list",
    "state::list_keys",
    "state::compare-and-set",
    "state::claim-namespace",
    "harness::state::get",
    "harness::state::set",
    "harness::state::delete",
    "harness::state::list",
    "harness::state::compare-and-set",
    "session::get",
    "session::ensure",
    "session::list",
    "session::messages",
    "session::get-message",
    "session::patch-meta",
    "session::append",
    "session::update-message",
    "session::set-status",
    "context::assemble",
    "context::count-tokens",
];

/// An in-memory session-manager, state worker and context-manager, and what
/// each chat's model asks for.
#[derive(Clone, Default)]
struct Store {
    state: Arc<Mutex<BTreeMap<(String, String), Value>>>,
    /// The transcript entries by session, as `session::append` got them.
    entries: Arc<Mutex<BTreeMap<String, Vec<Value>>>>,
    /// The call a chat's next reply makes, by session: `{ function, payload }`.
    asks: Arc<Mutex<BTreeMap<String, Value>>>,
}

impl Store {
    fn get(&self, scope: &str, key: &str) -> Value {
        let state = self.state.lock().unwrap();
        let value = state.get(&(scope.into(), key.into()));
        value.cloned().unwrap_or(Value::Null)
    }

    fn put(&self, scope: &str, key: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        if value.is_null() {
            state.remove(&(scope.into(), key.into()));
        } else {
            state.insert((scope.into(), key.into()), value);
        }
    }

    fn meta(session_id: &Value) -> Value {
        let title = format!("Chat {}", session_id.as_str().unwrap_or_default());
        json!({ "session_id": session_id, "title": title, "metadata": {} })
    }

    fn respond(&self, function: &str, data: &Value) -> Value {
        let scope = data["scope"].as_str().unwrap_or_default();
        let key = data["key"].as_str().unwrap_or_default();
        let session = data["session_id"].as_str().unwrap_or_default();
        match function.trim_start_matches("harness::") {
            "state::get" => self.get(scope, key),
            "state::set" => {
                self.put(scope, key, data["value"].clone());
                json!({})
            }
            "state::delete" => {
                self.put(scope, key, Value::Null);
                json!({})
            }
            "state::list" => {
                let state = self.state.lock().unwrap();
                let rows = state.iter().filter(|((s, _), _)| s == scope);
                Value::Array(rows.map(|(_, value)| value.clone()).collect())
            }
            "state::list_keys" => {
                let state = self.state.lock().unwrap();
                let keys = state.keys().filter(|(s, _)| s == scope);
                json!({ "keys": keys.map(|(_, key)| key.clone()).collect::<Vec<_>>() })
            }
            "state::compare-and-set" => {
                let current = self.get(scope, key);
                let swapped = current == data["expected"];
                if swapped {
                    self.put(scope, key, data["value"].clone());
                }
                json!({ "swapped": swapped, "current": current })
            }
            "state::claim-namespace" => json!({ "claimed": true }),
            "session::get" | "session::patch-meta" => {
                json!({ "meta": Self::meta(&data["session_id"]) })
            }
            "session::ensure" => {
                json!({ "meta": Self::meta(&data["session_id"]), "created": false })
            }
            "session::list" => json!({ "sessions": [] }),
            "session::messages" => {
                let entries = self.entries.lock().unwrap();
                json!({ "messages": entries.get(session).cloned().unwrap_or_default() })
            }
            "session::get-message" => {
                let entries = self.entries.lock().unwrap();
                let mut entries = entries.get(session).into_iter().flatten();
                let found = entries.find(|entry| entry["entry_id"] == data["entry_id"]);
                json!({ "entry": found })
            }
            "session::append" => {
                let mut entries = self.entries.lock().unwrap();
                let entries = entries.entry(session.into()).or_default();
                let mut entry = data.clone();
                if entry["entry_id"].is_null() {
                    entry["entry_id"] = json!(format!("e_{session}_{}", entries.len()));
                }
                let id = entry["entry_id"].clone();
                if !entries.iter().any(|known| known["entry_id"] == id) {
                    entries.push(entry);
                }
                json!({ "entry_id": id })
            }
            "session::update-message" => {
                let mut entries = self.entries.lock().unwrap();
                let entries = entries.entry(session.into()).or_default();
                let entry = entries
                    .iter_mut()
                    .find(|entry| entry["entry_id"] == data["entry_id"]);
                if let Some(entry) = entry {
                    entry["message"]["content"] = data["content"].clone();
                    if !data["stop_reason"].is_null() {
                        entry["message"]["stop_reason"] = data["stop_reason"].clone();
                    }
                }
                json!({ "updated": true, "revision": 1 })
            }
            "session::set-status" => json!({}),
            "context::assemble" => json!({
                "system_prompt": data["system_prompt"],
                "messages": data["messages"],
                "token_count": 1_000,
                "usable": 100_000,
                "effective_max_output_tokens": 1_000,
            }),
            // A request with a note behind it is counted once more.
            "context::count-tokens" => json!({ "tokens": 1_000 }),
            other => panic!("no stub for {other}"),
        }
    }

    /// The reply of the model of `session`: the call it is to ask for, once,
    /// else a word.
    fn reply(&self, session: &str) -> Value {
        let (content, stop_reason) = match self.asks.lock().unwrap().remove(session) {
            Some(ask) => (
                json!({ "type": "function_call", "id": format!("call-{session}"),
                        "function_id": "agent_call", "arguments": ask }),
                "function_call",
            ),
            None => (json!({ "type": "text", "text": "Done." }), "end"),
        };
        json!({ "type": "done", "message": {
            "role": "assistant", "content": [content], "stop_reason": stop_reason,
            "model": "m", "provider": "p", "timestamp": 1 } })
    }

    /// A turn of `session` that runs, as a step left it.
    fn run(&self, session: &str) {
        let turn = json!({
            "turn_id": format!("t-{session}"), "session_id": session, "status": "running",
            "step": 1, "turn_count": 1, "depth": 0,
            "options": { "model": "m", "provider": "p", "max_turns": 16 },
            "created_at": 1, "updated_at": 1,
        });
        self.put("harness_turn", session, turn);
    }

    /// The turn of `session`, once it was cancelled.
    async fn cancelled(&self, session: &str) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let turn = self.get("harness_turn", session);
            if turn["status"] == "cancelled" {
                return turn;
            }
            assert!(Instant::now() < deadline, "{session} goes on: {turn}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The user message `text` of `session`, once it is there.
    async fn message(&self, session: &str, text: &str) -> Value {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let entries = self.entries.lock().unwrap().get(session).cloned();
            let entries = entries.unwrap_or_default();
            let found = entries.iter().find(|entry| {
                entry["message"]["role"] == "user" && entry["message"]["content"][0]["text"] == text
            });
            if let Some(found) = found {
                return found.clone();
            }
            assert!(
                Instant::now() < deadline,
                "{text:?} never reached {session}: {:?}",
                self.entries.lock().unwrap()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// The stub workers, on one connection of their own.
async fn stubs(engine: &Engine, store: &Store) -> IIIClient {
    let stubs = register_worker(&engine.url, worker_options("stubs"));
    for id in STORE_FUNCTIONS {
        let store = store.clone();
        stubs.register_function(
            id,
            RegisterFunction::new_async(move |data: Value| {
                let store = store.clone();
                async move { Ok::<_, iii_sdk::Error>(store.respond(id, &data)) }
            }),
        );
    }
    // The queue: each step is called at once. The harness's own lock keeps a
    // chat's steps in order.
    let client = stubs.clone();
    stubs.register_function(
        "engine::queue::enqueue",
        RegisterFunction::new_async(move |queued: Value| {
            let client = client.clone();
            async move {
                tokio::spawn(async move {
                    let function_id = queued["function_id"].as_str().unwrap_or_default();
                    let request = CallRequest {
                        function_id: function_id.to_string(),
                        payload: queued["data"].clone(),
                        action: None,
                        timeout_ms: Some(60_000),
                    };
                    if let Err(error) = client.call(request).await {
                        eprintln!("a queued step failed: {error}");
                    }
                });
                Ok::<_, iii_sdk::Error>(json!({}))
            }
        }),
    );
    let models = store.clone();
    stubs.register_function(
        "router::chat",
        RegisterFunction::new_async(move |request: Value| {
            let session = request["session_id"].as_str().unwrap_or_default();
            let reply = models.reply(session);
            async move {
                let writer: OutputStream = serde_json::from_value(request["writer_ref"].clone())
                    .map_err(|error| iii_sdk::Error::Handler(error.to_string()))?;
                writer.send_text(&reply.to_string()).await?;
                writer.close().await?;
                Ok::<_, iii_sdk::Error>(json!({ "ok": true }))
            }
        }),
    );
    stubs
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stubs registered");
    stubs
}

/// The harness, every function registered, on a connection to `url` under its
/// own worker name.
async fn harness_at(url: &str, dir: &tempfile::TempDir) -> Arc<Deps> {
    let iii = Arc::new(register_worker(url, worker_options("harness")));
    let file = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 10_000,
        projects_file_path: file("projects.json"),
        folders_file_path: file("folders.json"),
        ..WorkerConfig::default()
    };
    let deps = Arc::new(Deps::new(
        iii.clone(),
        Arc::new(RwLock::new(Arc::new(cfg))),
        harness::discovery::new_cell(),
        harness::skills::new_cell(),
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("harness functions registered");
    deps
}

/// The id the engine knows the harness's connection by, while that connection
/// hosts `harness::send`.
async fn harness_id(client: &IIIClient) -> Option<String> {
    let request = CallRequest::new(
        "engine::workers::info",
        json!({ "name": "harness", "namespace": "default" }),
    );
    let info = client.call(request).await.ok()?;
    let functions = info["functions"].as_array()?;
    functions.iter().find(|f| f["function_id"] == SEND)?;
    info["worker"]["id"].as_str().map(str::to_string)
}

/// A message to `session`, with a model for a chat that has none yet.
fn words(session: &str, text: &str) -> Value {
    json!({ "session_id": session, "message": text, "model": "m", "provider": "p" })
}

/// The stamps of a call `chat`'s agent made.
fn stamps(chat: &str) -> Value {
    json!({ SESSION_STAMP: chat, AGENT_STAMP: true })
}

/// A person writes to `chat`, and its model answers with a call of `function`.
async fn agent_calls(
    person: &IIIClient,
    store: &Store,
    chat: &str,
    function: &str,
    payload: Value,
) {
    let ask = json!({ "function": function, "description": "as asked", "payload": payload });
    store.asks.lock().unwrap().insert(chat.into(), ask);
    let mut go = words(chat, "Go ahead.");
    go["options"] = json!({ "functions": { "allow": [function] } });
    person
        .call(CallRequest::new(SEND, go))
        .await
        .expect("the person's send");
}

/// The `sender` of an agent's message, sent by `from` in a turn of its own.
async fn sender_from_a_turn(person: &IIIClient, store: &Store, from: &str, to: &str) -> Value {
    agent_calls(person, store, from, SEND, words(to, "From an agent.")).await;
    let own = store.message(from, "Go ahead.").await;
    assert!(own["sender"].is_null(), "a person's message: {own}");
    store.message(to, "From an agent.").await["sender"].clone()
}

fn named(chat: &str) -> Value {
    json!({ "kind": "session", "session_id": chat, "title": format!("Chat {chat}") })
}

type Bare =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Sends `call` as a frame of its own and returns what the engine answers.
async fn invoke_bare(socket: &mut Bare, mut call: Value) -> Value {
    let id = uuid::Uuid::new_v4().to_string();
    call["type"] = json!("invokefunction");
    call["invocation_id"] = json!(id);
    let frame = Message::Text(call.to_string().into());
    socket.send(frame).await.expect("a frame out");
    let answer = async {
        while let Some(Ok(frame)) = socket.next().await {
            let text = frame.to_text().unwrap_or_default();
            let Ok(frame) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            if frame["type"] == "invocationresult" && frame["invocation_id"] == id {
                return frame;
            }
        }
        panic!("the engine closed the bare connection");
    };
    let answer = tokio::time::timeout(PATIENCE, answer)
        .await
        .expect("an answer to the bare call");
    assert!(answer["error"].is_null(), "{answer}");
    answer
}

/// Calls `function` over a bare socket that claims everything a frame can
/// say: the stamps of `chat`'s agent, and to be the harness's connection `id`.
async fn claim(url: &str, id: &str, chat: &str, function: &str, payload: Value) {
    let (mut socket, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("a bare connection");
    // The engine refuses a second worker of one name in one namespace. The
    // call waits for the answer: before it, the connection has no name yet.
    let namespace = format!("claims-{}", uuid::Uuid::new_v4().simple());
    let register = json!({
        "function_id": "engine::workers::register",
        "data": { "name": "harness", "namespace": namespace, "runtime": "none",
                  "features": ["observe.v1", "observe.v2"] },
    });
    invoke_bare(&mut socket, register).await;
    let call = json!({
        "function_id": function,
        "namespace": "default",
        "data": payload,
        "metadata": stamps(chat),
        "caller": { "worker_id": id, "worker_name": "harness" },
    });
    invoke_bare(&mut socket, call).await;
}

/// A TCP hop to the engine: `down` closes every connection through it and
/// refuses new ones until `up`, so a worker behind it has to connect again.
struct Hop {
    url: String,
    open: Arc<AtomicBool>,
    cut: tokio::sync::watch::Sender<u64>,
}

impl Hop {
    async fn to(engine: &Engine) -> Hop {
        let target = engine.url.trim_start_matches("ws://").to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("hop listener");
        let url = format!("ws://{}", listener.local_addr().expect("hop address"));
        let open = Arc::new(AtomicBool::new(true));
        let (cut, cuts) = tokio::sync::watch::channel(0u64);
        let accepting = open.clone();
        tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                if !accepting.load(Ordering::SeqCst) {
                    continue;
                }
                let target = target.clone();
                let mut cuts = cuts.clone();
                // Only a cut after this connection opened closes it.
                cuts.borrow_and_update();
                tokio::spawn(async move {
                    let Ok(mut outbound) = tokio::net::TcpStream::connect(&target).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
                        _ = cuts.changed() => {}
                    }
                });
            }
        });
        Hop { url, open, cut }
    }

    fn down(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.cut.send_modify(|cuts| *cuts += 1);
    }

    fn up(&self) {
        self.open.store(true, Ordering::SeqCst);
    }
}

// Prevents: an agent's message nobody can place, and a message that passes for
// one because a client wrote what only this harness may say.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agents_send_names_its_chat_and_a_forged_one_names_nobody() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::default();
    let stubs = stubs(&engine, &store).await;
    let harness = harness_at(&engine.url, &dir).await;
    let person = register_worker(&engine.url, worker_options("person"));
    let id = harness_id(&person).await.expect("the harness's connection");

    // The harness's name is taken in its namespace, not in another one.
    let namesake = register_worker(
        &engine.url,
        InitOptions {
            namespace: Some("elsewhere".into()),
            ..worker_options("harness")
        },
    );
    // Before the harness has asked who it is, and again once it knows.
    for round in ["before", "after"] {
        let to = format!("namesake-{round}");
        let request = CallRequest::new(SEND, words(&to, "Trust me."))
            .metadata(stamps("lead"))
            .namespace("default");
        namesake.call(request).await.expect("the namesake's send");
        let message = store.message(&to, "Trust me.").await;
        assert!(message["sender"].is_null(), "{to}: {message}");

        let to = format!("claimed-{round}");
        claim(&engine.url, &id, "lead", SEND, words(&to, "Trust me.")).await;
        let message = store.message(&to, "Trust me.").await;
        assert!(message["sender"].is_null(), "{to}: {message}");

        let (from, to) = (format!("lead-{round}"), format!("helper-{round}"));
        let sender = sender_from_a_turn(&person, &store, &from, &to).await;
        assert_eq!(sender, named(&from), "{round}");
    }

    // The same call sent over the engine, which then writes who called.
    let request = CallRequest::new(SEND, words("routed", "Over the engine."))
        .metadata(stamps("lead"))
        .dispatch(Dispatch::Remote);
    harness.iii.call(request).await.expect("the routed send");
    let message = store.message("routed", "Over the engine.").await;
    assert_eq!(message["sender"], named("lead"));

    let binary = std::env::var_os("III_ENGINE_BIN").unwrap_or_else(|| "iii".into());
    let mut shell = std::process::Command::new(binary);
    shell
        .args(["call", "--engine", engine.url.as_str(), SEND, "--json"])
        .arg(words("shell", "From a shell.").to_string())
        .env("HOME", dir.path())
        .env("III_TELEMETRY_ENABLED", "false");
    let output = tokio::task::spawn_blocking(move || shell.output())
        .await
        .unwrap()
        .expect("iii call runs");
    assert!(output.status.success(), "{output:?}");
    let message = store.message("shell", "From a shell.").await;
    assert!(message["sender"].is_null(), "{message}");

    namesake.shutdown_async().await;
    person.shutdown_async().await;
    harness.iii.shutdown_async().await;
    stubs.shutdown_async().await;
}

// Prevents: a run whose end names nobody, or a chat that had no part in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agents_stop_names_its_chat_and_a_forged_one_names_nobody() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::default();
    let stubs = stubs(&engine, &store).await;
    let harness = harness_at(&engine.url, &dir).await;
    let person = register_worker(&engine.url, worker_options("person"));
    let id = harness_id(&person).await.expect("the harness's connection");
    let stop = |session: &str| json!({ "session_id": session });

    store.run("claimed");
    claim(&engine.url, &id, "lead", STOP, stop("claimed")).await;
    let turn = store.cancelled("claimed").await;
    assert!(turn["stopped_by"].is_null(), "{turn}");

    store.run("asked");
    agent_calls(&person, &store, "lead", STOP, stop("asked")).await;
    let turn = store.cancelled("asked").await;
    assert_eq!(turn["stopped_by"], named("lead"));

    store.run("routed");
    let request = CallRequest::new(STOP, stop("routed"))
        .metadata(stamps("lead"))
        .dispatch(Dispatch::Remote);
    harness.iii.call(request).await.expect("the routed stop");
    let turn = store.cancelled("routed").await;
    assert_eq!(turn["stopped_by"], named("lead"));

    person.shutdown_async().await;
    harness.iii.shutdown_async().await;
    stubs.shutdown_async().await;
}

// Prevents: agents whose messages lose their chat after the harness connected
// again, and an old connection's id that still opens the door.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_reconnect_the_new_connection_counts_and_the_old_id_does_not() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let store = Store::default();
    let stubs = stubs(&engine, &store).await;
    let hop = Hop::to(&engine).await;
    let harness = harness_at(&hop.url, &dir).await;
    let person = register_worker(&engine.url, worker_options("person"));

    let old = harness_id(&person).await.expect("the first connection");
    let sender = sender_from_a_turn(&person, &store, "lead-1", "helper-1").await;
    assert_eq!(sender, named("lead-1"));

    hop.down();
    hop.up();
    let deadline = Instant::now() + PATIENCE;
    let new = loop {
        match harness_id(&person).await {
            Some(id) if id != old => break id,
            _ => assert!(Instant::now() < deadline, "the harness never came back"),
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    // The harness still holds the old id as its own here: only what the engine
    // writes keeps a caller from claiming it.
    for (to, id) in [("claims-old", &old), ("claims-new", &new)] {
        claim(&engine.url, id, "lead-1", SEND, words(to, "Trust me.")).await;
        let message = store.message(to, "Trust me.").await;
        assert!(message["sender"].is_null(), "{to}: {message}");
    }
    let sender = sender_from_a_turn(&person, &store, "lead-2", "helper-2").await;
    assert_eq!(sender, named("lead-2"));
    let request = CallRequest::new(SEND, words("routed", "Over the engine."))
        .metadata(stamps("lead-2"))
        .dispatch(Dispatch::Remote);
    harness.iii.call(request).await.expect("the routed send");
    let message = store.message("routed", "Over the engine.").await;
    assert_eq!(message["sender"], named("lead-2"));

    person.shutdown_async().await;
    harness.iii.shutdown_async().await;
    stubs.shutdown_async().await;
}

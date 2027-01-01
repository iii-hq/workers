//! Autocompact (chat-projects phase 3) through the production step handler,
//! over an isolated mock engine (the `support::host` transport, as in
//! `delete_session_tree.rs`): stub session-manager, state, context-manager,
//! router and tmux answers stand in for the workers, and observers of
//! `harness::on-compaction` and `harness::on-turn-completed` for the clients.
//! A held reply stands for a summariser still working. No engine, model or
//! provider runs.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use harness::autocompact::{self, LogRequest, ModelsRequest};
use harness::config::{AutocompactConfig, AutocompactMode, WorkerConfig};
use harness::deps::Deps;
use harness::events::{ON_COMPACTION_FN, ON_TURN_COMPLETED_FN};
use harness::functions::send;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

mod support;
use support::host;

const S: &str = "s-main";
const SIDE: &str = "s-side";
const CHILD: &str = "s-child";
const TURN: &str = "t-auto";
const MODEL: &str = "claude-code/claude-opus-5-5";
const ACME: &str = "prj_acme";
const INSTRUCTIONS: &str = "keep the ticket ids";
/// The refreshed window after a summary, with [`snapshot`]'s prompt and
/// tools (16k) and `context::count-tokens` answering [`COUNTED`].
const COUNTED: u64 = 18_000;
const AFTER: u64 = 16_000 + COUNTED;

#[derive(Clone, Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    /// `session::get`'s `meta` by session id.
    sessions: BTreeMap<String, Value>,
    messages: BTreeMap<String, Vec<Value>>,
    /// Every worker -> engine invocation: `(function_id, data, action)`.
    calls: Vec<(String, Value, Value)>,
    /// What the observers heard: `(observed function, its event)`.
    events: Vec<(String, Value)>,
    observers: BTreeMap<String, String>,
    compact_reply: Value,
    assemble_reply: Value,
    count_tokens: u64,
    tmux: Option<Value>,
    catalog: BTreeMap<String, Value>,
    /// A function whose replies are held until [`Stack::release`].
    hold: Option<&'static str>,
    held: Vec<(Value, String, Value)>,
    /// An entry another harness adds to the log between this one's read
    /// and its compare-and-swap.
    log_interference: Option<Value>,
    unexpected: Vec<String>,
    /// What `cron::schedules::list` answers.
    schedules: Value,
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

    fn respond(&mut self, function: &str, data: &Value, action: &Value) -> Result<Value, String> {
        self.calls
            .push((function.into(), data.clone(), action.clone()));
        if action["type"] == "enqueue" {
            return Ok(json!({ "message_receipt_id": "receipt" }));
        }
        self.answer(function, data)
    }

    fn answer(&mut self, function: &str, data: &Value) -> Result<Value, String> {
        let scope = data["scope"].as_str().unwrap_or_default().to_string();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let sid = data["session_id"].as_str().unwrap_or_default().to_string();
        match function {
            "state::get" | "harness::state::get" => Ok(self.get(&scope, &key)),
            "state::set" | "harness::state::set" => {
                self.put(&scope, &key, data["value"].clone());
                Ok(json!({}))
            }
            "state::delete" | "harness::state::delete" => {
                self.put(&scope, &key, Value::Null);
                Ok(json!({}))
            }
            // No private value is kept: nothing is cut, and nobody asks again.
            "secrets::form::scrub" => Ok(json!({ "value": data["value"], "cut": 0, "any": false })),
            "state::list" | "harness::state::list" => Ok(Value::Array(
                self.state
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, v)| v.clone())
                    .collect(),
            )),
            "state::list_keys" => Ok(json!({ "keys": self
                .state
                .keys()
                .filter(|(s, _)| *s == scope)
                .map(|(_, k)| k.clone())
                .collect::<Vec<_>>() })),
            // The usage counters (harness_usage) go through the public one.
            "harness::state::compare-and-set" | "state::compare-and-set" => {
                if scope == autocompact::LOG_SCOPE
                    && let Some(entry) = self.log_interference.take()
                {
                    let mut ring = self.get(&scope, &key);
                    if ring.is_null() {
                        ring = json!({ "entries": [] });
                    }
                    ring["entries"].as_array_mut().unwrap().push(entry);
                    self.put(&scope, &key, ring);
                }
                let current = self.get(&scope, &key);
                let swapped = current == data["expected"];
                if swapped {
                    self.put(&scope, &key, data["value"].clone());
                }
                Ok(json!({ "swapped": swapped, "current": current }))
            }
            "state::claim-namespace" => Ok(json!({ "claimed": true })),
            // Registration and the durable topic publishes: nothing to answer.
            "engine::workers::register" | "iii::durable::publish" => Ok(json!({})),
            "session::get" => Ok(self
                .sessions
                .get(&sid)
                .map(|meta| json!({ "meta": meta }))
                .unwrap_or(Value::Null)),
            "session::list" => {
                // session-manager's metadata filter: every key named, equal.
                let filter = data["metadata"].as_object().cloned().unwrap_or_default();
                Ok(json!({ "sessions": self
                    .sessions
                    .values()
                    .filter(|meta| filter.iter().all(|(k, v)| meta["metadata"].get(k) == Some(v)))
                    .cloned()
                    .collect::<Vec<_>>() }))
            }
            "session::ensure" => Ok(json!({
                "meta": self.sessions.get(&sid).cloned().unwrap_or(Value::Null),
                "created": false,
            })),
            "session::messages" => Ok(json!({
                "messages": self.messages.get(&sid).cloned().unwrap_or_default(),
                "next_cursor": null,
            })),
            "session::messages-tail" => Ok(json!({
                "messages": self
                    .messages
                    .get(&sid)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|entry| !entry["message"].is_null())
                    .collect::<Vec<_>>(),
            })),
            "session::append" => {
                let entry_id = data["entry_id"].clone();
                let entries = self.messages.entry(sid).or_default();
                if !entries.iter().any(|entry| entry["entry_id"] == entry_id) {
                    entries.push(json!({
                        "entry_id": entry_id, "message": data["message"], "custom": data["custom"],
                    }));
                }
                Ok(json!({ "entry_id": entry_id }))
            }
            "session::set-status" => Ok(json!({ "ok": true })),
            "session::patch-meta" => Ok(json!({
                "meta": self.sessions.get(&sid).cloned().unwrap_or(Value::Null),
            })),
            "session::fork" => {
                let id = "s-fork";
                self.sessions
                    .insert(id.into(), json!({ "session_id": id, "metadata": {} }));
                Ok(json!({ "session_id": id, "meta": { "message_count": 2 } }))
            }
            "context::compact" => Ok(self.compact_reply.clone()),
            "cron::schedules::list" => Ok(self.schedules.clone()),
            "context::count-tokens" => {
                let tokens = self.count_tokens;
                Ok(json!({
                    "tokens": tokens,
                    "by_role": { "user": tokens / 4, "assistant": tokens / 4,
                                 "function_result": 0, "custom": 0 },
                }))
            }
            "context::assemble" => {
                let mut reply = self.assemble_reply.clone();
                reply["system_prompt"] = json!(data["system_prompt"].as_str().unwrap_or_default());
                reply["messages"] = data["messages"].clone();
                Ok(reply)
            }
            "router::models::get" => Ok(self
                .catalog
                .get(data["id"].as_str().unwrap_or_default())
                .map(|model| json!({ "model": model }))
                .unwrap_or(Value::Null)),
            "tmux::accounts::list" => self
                .tmux
                .clone()
                .ok_or_else(|| "function_not_found: tmux::accounts::list".to_string()),
            // The step's boundary, the stream the provider call opens: what
            // these tests check is decided and stored before it.
            "engine::channels::create" => {
                Err("intentional boundary stop before the provider".into())
            }
            "shell::kill-session-jobs" => Ok(json!({ "killed": [] })),
            "router::abort" => Ok(json!({ "aborted": true })),
            "engine::observers::dispose" => Ok(json!({ "disposed": true })),
            "approval::get-settings" => Ok(json!({ "source": "defaults" })),
            _ => {
                self.unexpected.push(function.to_string());
                Err(format!("unexpected mock RPC {function}"))
            }
        }
    }

    /// What `function` was sent, in order.
    fn sent(&self, function: &str) -> Vec<Value> {
        self.calls
            .iter()
            .filter(|(f, _, _)| f == function)
            .map(|(_, data, _)| data.clone())
            .collect()
    }

    /// The custom rows of `session_id`'s transcript, with their entry ids.
    fn customs(&self, session_id: &str) -> Vec<(String, Value)> {
        self.messages
            .get(session_id)
            .into_iter()
            .flatten()
            .filter(|entry| !entry["custom"].is_null())
            .map(|entry| {
                (
                    entry["entry_id"].as_str().unwrap_or_default().to_string(),
                    entry["custom"].clone(),
                )
            })
            .collect()
    }

    fn custom(&self, session_id: &str, custom_type: &str, reason: Option<&str>) -> Option<Value> {
        self.customs(session_id)
            .into_iter()
            .map(|(_, custom)| custom)
            .find(|custom| {
                custom["custom_type"] == custom_type
                    && reason.is_none_or(|reason| custom["data"]["reason"] == reason)
            })
    }

    fn events_of(&self, function: &str) -> Vec<Value> {
        self.events
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, event)| event.clone())
            .collect()
    }
}

struct Stack {
    deps: Deps,
    store: Arc<Mutex<Store>>,
    push: mpsc::UnboundedSender<Value>,
    server: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    async fn new(store: Store, projects: Value, global: AutocompactConfig) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let projects_file = dir.path().join("harness-projects.json");
        std::fs::write(
            &projects_file,
            serde_json::to_vec(&json!({ "version": 2, "revision": 1, "projects": projects }))
                .unwrap(),
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(store));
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
                        // A held reply, released.
                        let outgoing = if message["type"] == "invocationresult" {
                            Some(message)
                        } else {
                            engine.announce(message)
                        };
                        if let Some(message) = outgoing {
                            socket.send(text(message)).await.unwrap();
                        }
                        continue;
                    }
                    frame = socket.next() => match frame {
                        Some(Ok(frame)) => frame,
                        _ => break,
                    },
                };
                let Ok(raw) = frame.to_text() else {
                    continue;
                };
                let Ok(message) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                if let Some(answer) = engine.answer(&message) {
                    socket.send(text(answer)).await.unwrap();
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
                let function = message["function_id"].as_str().unwrap().to_string();
                let result = {
                    let mut store = state.lock().unwrap();
                    if store.hold == Some(function.as_str()) {
                        store.calls.push((
                            function.clone(),
                            message["data"].clone(),
                            message["action"].clone(),
                        ));
                        store.held.push((
                            message["invocation_id"].clone(),
                            function,
                            message["data"].clone(),
                        ));
                        continue;
                    }
                    store.respond(&function, &message["data"], &message["action"])
                };
                if message["invocation_id"].is_null() {
                    continue;
                }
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
        });
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        ready_rx.await.unwrap();
        let cfg = WorkerConfig {
            session_timeout_ms: 2_000,
            projects_file_path: projects_file.to_str().unwrap().to_string(),
            autocompact: global,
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
        let stack = Self {
            deps,
            store,
            push,
            server,
            _dir: dir,
        };
        // The clients: one observer of each event.
        for (id, function) in [
            ("clients-compaction", ON_COMPACTION_FN),
            ("clients-turn-completed", ON_TURN_COMPLETED_FN),
        ] {
            stack.store().observers.insert(id.into(), function.into());
            stack
                .push
                .send(host::observer_added(
                    id,
                    function,
                    "test::client",
                    json!({}),
                    json!({}),
                ))
                .unwrap();
            let iii = stack.deps.iii.clone();
            wait_until("the clients observe", || iii.is_observed(function)).await;
        }
        stack
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap()
    }

    /// A copy of the store, for assertions with an await in between: a
    /// guard held across it would block the mock engine.
    fn copy(&self) -> Store {
        self.store.lock().unwrap().clone()
    }

    /// Run one `harness::turn` step of `session_id`'s turn.
    async fn run(&self, session_id: &str, step: u64) {
        let turn = self.store().get("harness_turn", session_id);
        let payload = serde_json::from_value(json!({ "session_id": session_id,
            "turn_id": turn["turn_id"], "step": step, "depth": turn["depth"] }))
        .unwrap();
        let _ = tokio::time::timeout(
            Duration::from_secs(20),
            harness::turn_loop::run_step(&self.deps, payload),
        )
        .await
        .expect("the step finishes");
    }

    /// Answer every held call, and stop holding.
    fn release(&self) {
        let held = {
            let mut store = self.store();
            store.hold = None;
            std::mem::take(&mut store.held)
        };
        for (invocation_id, function, data) in held {
            let result = self.store().answer(&function, &data);
            let mut reply = json!({ "type": "invocationresult",
                "invocation_id": invocation_id, "function_id": function });
            match result {
                Ok(value) => reply["result"] = value,
                Err(error) => reply["error"] = json!({ "code": "test_error", "message": error }),
            }
            self.push.send(reply).unwrap();
        }
    }

    async fn held(&self, function: &str) {
        let store = self.store.clone();
        wait_until(&format!("{function} is called"), || {
            store
                .lock()
                .unwrap()
                .held
                .iter()
                .any(|(_, f, _)| f == function)
        })
        .await;
    }

    /// Wait until the clients heard `count` `phase: completed` compactions.
    async fn completions(&self, count: usize) -> Vec<Value> {
        let store = self.store.clone();
        let done = move || {
            store
                .lock()
                .unwrap()
                .events_of(ON_COMPACTION_FN)
                .into_iter()
                .filter(|event| event["phase"] == "completed")
                .collect::<Vec<_>>()
        };
        let probe = done.clone();
        wait_until("the compaction completes", move || probe().len() >= count).await;
        done()
    }

    /// Wait until the clients heard the turn complete.
    async fn turn_completed(&self) -> Value {
        let store = self.store.clone();
        wait_until("the turn completes", || {
            !store
                .lock()
                .unwrap()
                .events_of(ON_TURN_COMPLETED_FN)
                .is_empty()
        })
        .await;
        self.store().events_of(ON_TURN_COMPLETED_FN)[0].clone()
    }
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn global(tokens: Option<u64>) -> AutocompactConfig {
    AutocompactConfig {
        mode: if tokens.is_some() {
            AutocompactMode::Tokens
        } else {
            AutocompactMode::Off
        },
        tokens,
        instructions: Some(INSTRUCTIONS.into()),
    }
}

fn projects() -> Value {
    json!([
        { "id": ACME, "name": "acme-web", "color": "blue", "folders": ["/w/acme"],
          "account": { "mode": "global" }, "autocompact": { "mode": "tokens", "tokens": 160_000 },
          "created_at_ms": 1, "updated_at_ms": 1 },
        { "id": "prj_mobile", "name": "mobile", "color": "teal", "folders": ["/w/mobile"],
          "account": { "mode": "global" }, "autocompact": { "mode": "off" },
          "created_at_ms": 1, "updated_at_ms": 1 },
    ])
}

fn acme_rule() -> Value {
    json!({ "scope": "project", "project_id": ACME, "project_name": "acme-web" })
}

/// A generate step's snapshot: 16k of prompt and tools, `total` in all,
/// the step's `output`, against the model's `usable`.
fn snapshot(session_id: &str, total: u64, output: u64, usable: u64) -> Value {
    let messages = total - 16_000;
    json!({
        "session_id": session_id, "turn_id": TURN, "step": 3, "model": MODEL,
        "provider": "claude-code", "estimator": "heuristic",
        "usable": usable, "effective_max_output_tokens": 64_000,
        "total": total, "free": usable.saturating_sub(total),
        "categories": {
            "system_prompt": 12_000, "skills": 0, "tools": 4_000,
            "messages": { "user": messages / 2, "assistant": messages - messages / 2,
                          "function_result": 0, "custom": 0 },
            "overhead": 0, "hook_guidance": 0,
        },
        "compacted": false,
        "usage": { "input": total, "output": output },
        "autocompact": { "setting_tokens": null, "effective_tokens": null, "cap_tokens": null,
                         "rule": { "scope": "global" } },
        "timestamp": 1_000,
    })
}

/// A turn that ran out of steps (its `max_turns`): its next step ends it
/// through `finalize_completed`. It resolved autocompact off when it started.
fn ended_turn(session_id: &str, snapshot: Value) -> Value {
    json!({
        "turn_id": TURN, "session_id": session_id, "status": "running", "step": 3,
        "turn_count": 4, "depth": 0,
        "options": {
            "model": MODEL, "provider": "claude-code", "max_turns": 4,
            "provider_options": { "claude-code": { "account": "work" } },
        },
        "account": { "id": "work", "source": "session" },
        "autocompact": { "setting_tokens": null, "rule": { "scope": "global" } },
        "context_snapshot": snapshot,
        "created_at": 1, "updated_at": 1,
    })
}

fn user(id: &str, text: &str) -> Value {
    json!({ "entry_id": id, "message": {
        "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 } })
}

fn reply(id: &str, text: &str) -> Value {
    json!({ "entry_id": id, "message": {
        "role": "assistant", "content": [{ "type": "text", "text": text }],
        "stop_reason": "end", "model": MODEL, "provider": "claude-code", "timestamp": 2 } })
}

fn transcript() -> Vec<Value> {
    vec![
        user("u1", "Fix the build."),
        reply("a1", "Looking at the CI log."),
        user("u2", "And the flaky test."),
        reply(&format!("e_{TURN}_3_assistant"), "Both are fixed."),
    ]
}

fn session(session_id: &str, title: &str, metadata: Value) -> Value {
    json!({ "session_id": session_id, "title": title, "status": "working", "metadata": metadata })
}

fn ok_compact() -> Value {
    json!({ "status": "ok", "summary": "## Goal\n- fix the build", "tail_start_index": 2,
            "tokens_before": 120_000, "tokens_after": 9_000, "used_prior_summary": false })
}

/// The conversation in project acme-web (160k) past its threshold at the end
/// of a turn on Claude Sonnet (916k usable): 150k + 12k of output.
fn ended_world(total: u64, output: u64, usable: u64) -> Store {
    let snap = snapshot(S, total, output, usable);
    let mut store = Store {
        compact_reply: ok_compact(),
        count_tokens: COUNTED,
        ..Store::default()
    };
    store.sessions.insert(
        S.into(),
        session(S, "Fix the build", json!({ "project_id": ACME })),
    );
    store.messages.insert(S.into(), transcript());
    store.put("harness_turn", S, ended_turn(S, snap.clone()));
    store.put("harness_context", S, snap);
    store
}

fn turn_record(store: &Store, session_id: &str) -> Value {
    store.get("harness_turn", session_id)
}

/// D158: the end of a turn past `effective_tokens` compacts with
/// `trigger: "auto"`, on the turn's account, with the global instructions;
/// the setting is resolved again (a change made during the turn applies);
/// the refreshed snapshot rides `on-turn-completed`. The step's billed input
/// decides, and is the `context_before`, even where the snapshot's `total`
/// is still context-manager's estimate.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_compacts_past_its_threshold() {
    let mut world = ended_world(150_000, 12_000, 916_000);
    // Estimated 147k + 12k out is under 160k; billed 2k + 148k cached + 12k
    // out is past it.
    let mut snap = snapshot(S, 147_000, 12_000, 916_000);
    snap["usage"] = json!({ "input": 2_000, "cache_read": 148_000, "output": 12_000 });
    world.put("harness_turn", S, ended_turn(S, snap.clone()));
    world.put("harness_context", S, snap);
    let stack = Stack::new(world, projects(), global(None)).await;
    stack.run(S, 3).await;
    let done = stack.completions(1).await;
    let turn_completed = stack.turn_completed().await;
    let store = stack.copy();

    // The summary runs on the conversation's account, with the global
    // instructions (D161).
    let compact = &store.sent("context::compact")[0];
    assert_eq!(compact["model"]["id"], MODEL);
    assert_eq!(
        compact["options"]["provider_options"],
        json!({ "claude-code": { "account": "work" } })
    );
    assert_eq!(compact["options"]["instructions"], INSTRUCTIONS);
    assert!(compact["options"].get("chat_request").is_none());

    let started = store
        .custom(S, "notice", Some("compacting"))
        .expect("a start notice");
    assert_eq!(started["data"]["message"], "Auto-compacting at 160k…");
    assert_eq!(started["data"]["trigger"], "auto");
    assert_eq!(started["data"]["threshold_tokens"], 160_000);
    assert_eq!(started["data"]["rule"], acme_rule());

    let record = store
        .custom(S, "compaction", None)
        .expect("a compaction record")["data"]
        .clone();
    assert_eq!(record["trigger"], "auto");
    assert_eq!(record["source"], "auto");
    assert_eq!(record["threshold_tokens"], 160_000);
    assert_eq!(record["rule"], acme_rule());
    assert_eq!(record["context_before"], 162_000);
    assert_eq!(record["context_after"], AFTER);
    assert_eq!(record["tokens_before"], 120_000);
    assert_eq!(record["tail_start_entry_id"], "u2");
    let compaction_id = record["compaction_id"].as_str().unwrap().to_string();

    // Every client: started, then completed with contract C's fields.
    let phases: Vec<Value> = store
        .events_of(ON_COMPACTION_FN)
        .iter()
        .map(|event| event["phase"].clone())
        .collect();
    assert_eq!(phases, [json!("started"), json!("completed")]);
    let completed = &done[0];
    assert_eq!(completed["compaction_id"], compaction_id);
    assert_eq!(completed["status"], "ok");
    assert_eq!(completed["trigger"], "auto");
    assert_eq!(completed["source"], "auto");
    assert_eq!(completed["threshold_tokens"], 160_000);
    assert_eq!(completed["rule"], acme_rule());
    assert_eq!(completed["context_before"], 162_000);
    assert_eq!(completed["context_after"], AFTER);
    assert_eq!(
        completed["message"],
        "Auto-compacted at 160k · 162k → 34k tokens · acme-web rule"
    );

    // The meters drop with the completion event: the refreshed snapshot,
    // which keeps the step's autocompact numbers.
    assert_eq!(turn_completed["status"], "completed");
    let context = &turn_completed["context"];
    assert_eq!(context["total"], AFTER);
    assert_eq!(context["compacted"], true);
    assert_eq!(
        context["autocompact"],
        snapshot(S, 150_000, 0, 916_000)["autocompact"],
        "after_compaction keeps it"
    );
    let order: Vec<&str> = store
        .events
        .iter()
        .map(|(function, _)| function.as_str())
        .collect();
    assert_eq!(
        order,
        [ON_COMPACTION_FN, ON_COMPACTION_FN, ON_TURN_COMPLETED_FN],
        "the compaction completes before the turn"
    );

    let turn = turn_record(&store, S);
    assert_eq!(turn["status"], "completed");
    assert!(turn.get("compacting").is_none(), "{turn}");
    assert!(store.get(autocompact::BACKOFF_SCOPE, S).is_null());
    assert!(store.unexpected.is_empty(), "{:?}", store.unexpected);

    // The engine's log, with the title at write time.
    let log = autocompact::log(&stack.deps, LogRequest::default())
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&log).unwrap(),
        json!([{
            "session_id": S, "title": "Fix the build", "at_ms": log[0].at_ms,
            "trigger": "auto", "threshold_tokens": 160_000,
            "context_before": 162_000, "context_after": AFTER, "rule": acme_rule(),
        }])
    );
}

/// No compaction at the end of a turn: below the threshold, a setting above
/// the model's `usable` (null `effective_tokens`), off, a sub-agent, a
/// back-off that still holds, and a snapshot whose estimated `total` is past
/// the threshold while the step's billed input is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_leaves_the_conversation_alone_otherwise() {
    type Prepare = Box<dyn Fn(&mut Store)>;
    let cases: [(&str, Prepare); 6] = [
        (
            "below its threshold",
            Box::new(|store: &mut Store| {
                let snap = snapshot(S, 140_000, 5_000, 916_000);
                store.put("harness_turn", S, ended_turn(S, snap));
            }),
        ),
        (
            "160k on a model with 116k usable",
            Box::new(|store: &mut Store| {
                let snap = snapshot(S, 110_000, 5_000, 116_000);
                store.put("harness_turn", S, ended_turn(S, snap));
            }),
        ),
        (
            "off for its project",
            Box::new(|store: &mut Store| {
                store.sessions.insert(
                    S.into(),
                    session(S, "Fix the build", json!({ "project_id": "prj_mobile" })),
                );
            }),
        ),
        (
            "a sub-agent",
            Box::new(|store: &mut Store| {
                let mut turn = turn_record(store, S);
                turn["depth"] = json!(1);
                turn["parent"] =
                    json!({ "session_id": "s-parent", "turn_id": "t-p", "function_call_id": "c1" });
                store.put("harness_turn", S, turn);
            }),
        ),
        (
            "a back-off that holds",
            Box::new(|store: &mut Store| {
                // 162k < 155k + 10 % of 160k.
                store.put(
                    autocompact::BACKOFF_SCOPE,
                    S,
                    json!({ "at_tokens": 155_000, "reason": "failed", "at_ms": 1 }),
                );
            }),
        ),
        (
            "an estimate past it, the billed input under it",
            Box::new(|store: &mut Store| {
                // A first turn: `exactify` has not applied the billed numbers
                // yet, and the estimate runs high (161,461 + 1,200 ≥ 160k);
                // the step billed 7,622 + 150,000 cached + 1,200 out = 158,822.
                let mut snap = snapshot(S, 161_461, 1_200, 916_000);
                snap["usage"] = json!({ "input": 7_622, "cache_read": 150_000,
                                        "cache_write": 0, "output": 1_200 });
                store.put("harness_turn", S, ended_turn(S, snap.clone()));
                store.put("harness_context", S, snap);
            }),
        ),
    ];
    for (case, prepare) in cases {
        let mut store = ended_world(150_000, 12_000, 916_000);
        prepare(&mut store);
        let stack = Stack::new(store, projects(), global(None)).await;
        stack.run(S, 3).await;
        stack.turn_completed().await;
        let store = stack.store();
        assert!(store.sent("context::compact").is_empty(), "{case}");
        assert!(store.events_of(ON_COMPACTION_FN).is_empty(), "{case}");
        assert_eq!(turn_record(&store, S)["status"], "completed", "{case}");
    }
}

/// A send while the end of a turn compacts waits in the queue and runs after
/// the compaction; `side-chat::open` takes the compacting turn's reply as
/// final, and the side chat's record is not compacting.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_sent_while_it_compacts_waits_and_runs_after() {
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.hold = Some("context::compact");
    let stack = Arc::new(Stack::new(store, projects(), global(None)).await);
    let running = tokio::spawn({
        let stack = stack.clone();
        async move { stack.run(S, 3).await }
    });
    stack.held("context::compact").await;
    {
        let store = stack.store();
        let turn = turn_record(&store, S);
        assert_eq!(turn["status"], "running");
        assert!(
            turn["compacting"]
                .as_str()
                .is_some_and(|id| id.starts_with("cmp_")),
            "{turn}"
        );
    }

    // The reply is final: a side chat forks at it.
    let _ = harness::side_chat::open(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": S })).unwrap(),
    )
    .await;
    assert_eq!(
        stack.store().sent("session::fork")[0]["entry_id"],
        format!("e_{TURN}_3_assistant")
    );
    {
        // The side chat's record is a finished turn: the compaction stays the
        // conversation's.
        let store = stack.store();
        let seeded = turn_record(&store, "s-fork");
        assert_eq!(seeded["status"], "completed", "{seeded}");
        assert!(seeded.get("compacting").is_none(), "{seeded}");
    }

    let sent = harness::functions::send::handle(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": S, "message": "next question" })).unwrap(),
    )
    .await
    .expect("the send is accepted");
    assert_eq!(sent.queued, Some(true), "it waits for the compaction");

    stack.release();
    running.await.unwrap();
    stack.turn_completed().await;
    let store = stack.store();
    let entries = store.messages[S].clone();
    let position = |found: &dyn Fn(&Value) -> bool| {
        entries
            .iter()
            .position(found)
            .unwrap_or_else(|| panic!("missing in {entries:#?}"))
    };
    let record = position(&|entry| entry["custom"]["custom_type"] == "compaction");
    let next = position(&|entry| {
        entry["message"]["role"] == "user"
            && entry["message"]["content"][0]["text"] == "next question"
    });
    assert!(record < next, "the queued message lands after the summary");
    // The next turn is seeded and enqueued after the compaction.
    let next_turn = turn_record(&store, S);
    assert_ne!(next_turn["turn_id"], TURN);
    assert_eq!(next_turn["status"], "running");
    let compact_at = store
        .calls
        .iter()
        .position(|(f, _, _)| f == "context::compact")
        .unwrap();
    let enqueued = store
        .calls
        .iter()
        .rposition(|(f, data, action)| {
            f == "harness::turn"
                && action["type"] == "enqueue"
                && data["turn_id"] == next_turn["turn_id"]
        })
        .expect("the next turn is enqueued");
    assert!(compact_at < enqueued);
}

/// A side chat follows its conversation's setting (not its own frozen copy),
/// and `side-chat::summarize` waits while it compacts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_follows_its_conversation_and_summarize_waits_for_it() {
    let snap = snapshot(SIDE, 100_000, 5_000, 116_000);
    let mut store = Store {
        compact_reply: ok_compact(),
        count_tokens: COUNTED,
        hold: Some("context::compact"),
        ..Store::default()
    };
    store.sessions.insert(
        S.into(),
        session(
            S,
            "Fix the build",
            json!({ "autocompact": { "mode": "tokens", "tokens": 100_000 } }),
        ),
    );
    store.sessions.insert(
        SIDE.into(),
        session(
            SIDE,
            "Side chat",
            json!({ "side_chat_of": S, "autocompact": { "mode": "off" } }),
        ),
    );
    store.messages.insert(SIDE.into(), transcript());
    store.put("harness_turn", SIDE, ended_turn(SIDE, snap.clone()));
    store.put("harness_context", SIDE, snap);
    let stack = Arc::new(Stack::new(store, projects(), global(None)).await);
    let running = tokio::spawn({
        let stack = stack.clone();
        async move { stack.run(SIDE, 3).await }
    });
    stack.held("context::compact").await;
    let refused = harness::side_chat::summarize(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": SIDE })).unwrap(),
    )
    .await
    .expect_err("busy while it compacts");
    assert_eq!(refused.rejected_code().as_deref(), Some("side_chat_busy"));
    assert!(
        refused
            .to_string()
            .contains("Wait for the side chat to finish compacting"),
        "{refused}"
    );
    stack.release();
    running.await.unwrap();
    let done = stack.completions(1).await;
    assert_eq!(done[0]["rule"], json!({ "scope": "session" }));
    assert_eq!(done[0]["threshold_tokens"], 100_000);
    assert_eq!(
        done[0]["message"],
        "Auto-compacted at 100k · 105k → 34k tokens · this conversation's rule"
    );
}

/// D173: a Stop during the end-of-turn compaction abandons the summary (no
/// record), the completed phase says `cancelled`, and the turn completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_abandons_the_summary_and_the_turn_still_completes() {
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.hold = Some("context::compact");
    let stack = Arc::new(Stack::new(store, projects(), global(None)).await);
    // The turn before was stopped too: that is not what ends this compaction,
    // also when the clock was set back since (this turn's is far behind).
    let cancels = &stack.deps.cancels;
    cancels.note_stop(S, cancels.tick(None), None);
    let running = tokio::spawn({
        let stack = stack.clone();
        async move { stack.run(S, 3).await }
    });
    stack.held("context::compact").await;
    // A message that is on its way to the session by now.
    let written_at = stack.deps.cancels.tick(None);
    let stopping = tokio::spawn({
        let stack = stack.clone();
        async move {
            harness::functions::stop::handle(
                &stack.deps,
                serde_json::from_value(json!({ "session_id": S })).unwrap(),
            )
            .await
        }
    });
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the stop ends the wait for the summary")
        .unwrap();
    let stopped = stopping.await.unwrap().expect("the stop is accepted");
    assert!(stopped.stopping);
    let done = stack.completions(1).await;
    stack.turn_completed().await;
    stack.release();
    let store = stack.store();
    assert_eq!(done[0]["status"], "cancelled");
    assert_eq!(done[0]["trigger"], "auto");
    assert!(store.custom(S, "compaction", None).is_none(), "no record");
    let notice = store
        .custom(S, "notice", Some("compaction_cancelled"))
        .expect("the start notice is closed");
    assert_eq!(
        notice["data"]["message"],
        "Auto-compact stopped. The conversation goes on and compacts again after a later turn."
    );
    let turn = turn_record(&store, S);
    assert_eq!(turn["status"], "completed");
    // The message counts as written with that stop, and gets its turn.
    assert!(turn["written_at"].as_i64() > Some(written_at), "{turn}");
    // No back-off: a later turn's end compacts at the threshold again (the
    // next one may find context-manager still finishing this summary).
    assert!(store.get(autocompact::BACKOFF_SCOPE, S).is_null());
}

/// A Stop that lands while the turn only compacts stops the compaction only:
/// the reply is final, and a message queued during the summary gets its turn.
/// Two Stops, both there before the first one ended the compaction, stop that
/// turn as well.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_the_summary_leaves_the_queued_message_its_turn() {
    for twice in [false, true] {
        stop_during_the_summary(twice).await;
    }
}

async fn stop_during_the_summary(twice: bool) {
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.hold = Some("context::compact");
    let stack = Arc::new(Stack::new(store, projects(), global(None)).await);
    let running = tokio::spawn({
        let stack = stack.clone();
        async move { stack.run(S, 3).await }
    });
    stack.held("context::compact").await;
    let message = json!({ "session_id": S, "message": "next question", "idempotency_key": "k" });
    let sent = harness::functions::send::handle_call(
        &stack.deps,
        serde_json::from_value(message).unwrap(),
    )
    .await
    .expect("the send is accepted");
    assert_eq!(sent.queued, Some(true));
    let stop = || {
        let request = serde_json::from_value(json!({ "session_id": S })).unwrap();
        harness::functions::stop::handle(&stack.deps, request)
    };
    let (stopped, again) = tokio::join!(stop(), async {
        match twice {
            true => Some(stop().await),
            false => None,
        }
    });
    let stopped = stopped.expect("the stop is accepted");
    assert!(stopped.stopping, "the stop stopped the compaction");
    assert!(again.is_none_or(|again| again.is_ok()));
    tokio::time::timeout(Duration::from_secs(10), running)
        .await
        .expect("the stop ends the wait for the summary")
        .unwrap();
    let done = stack.completions(1).await;
    assert_eq!(done[0]["status"], "cancelled");
    stack.release();

    let store = stack.copy();
    let next_turn = turn_record(&store, S);
    assert_ne!(
        next_turn["turn_id"], TURN,
        "the queued message has its turn"
    );
    assert_eq!(next_turn["status"], "running");
    let signalled = |turn: &Value| {
        stack
            .deps
            .cancels
            .is_fired(turn["turn_id"].as_str().unwrap())
    };
    let next_stopped = next_turn["abort"] == true || signalled(&next_turn);
    assert_eq!(next_stopped, twice, "{next_turn}");
    assert!(
        store.calls.iter().any(|(f, data, action)| {
            f == "harness::turn"
                && action["type"] == "enqueue"
                && data["turn_id"] == next_turn["turn_id"]
        }),
        "the next turn is enqueued"
    );
    assert!(
        store.messages[S].iter().any(|entry| {
            entry["message"]["role"] == "user"
                && entry["message"]["content"][0]["text"] == "next question"
        }),
        "the queued message reached the transcript"
    );
    assert!(store.custom(S, "compaction", None).is_none(), "no record");
}

/// A Stop whose read lands after the abandoned compaction's turn completed
/// with a queued message (before its reseed, or when the reseed failed)
/// leaves that continuation alone; without the abandoned compaction, a
/// finished turn's continuation is still taken back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_late_stop_keeps_the_continuation_of_a_stopped_compaction() {
    for (stopped_compaction, keeps) in [(true, true), (false, false)] {
        let mut store = ended_world(150_000, 12_000, 916_000);
        let mut turn = turn_record(&store, S);
        turn["status"] = json!("completed");
        turn["continues"] = json!(true);
        if stopped_compaction {
            turn["compaction_stopped"] = json!(true);
        }
        store.put("harness_turn", S, turn);
        let stack = Stack::new(store, projects(), global(None)).await;
        let stopped = harness::functions::stop::handle(
            &stack.deps,
            serde_json::from_value(json!({ "session_id": S })).unwrap(),
        )
        .await;
        let store = stack.copy();
        let turn = turn_record(&store, S);
        if keeps {
            assert!(stopped.expect("the stop is accepted").stopping);
            assert_eq!(turn["continues"], true, "{turn}");
            assert!(
                turn.get("abort").is_none_or(|abort| abort == false),
                "{turn}"
            );
        } else {
            assert!(
                turn.get("continues")
                    .is_none_or(|continues| continues == false),
                "taken back: {turn}"
            );
            assert_eq!(turn["abort"], true, "{turn}");
        }
    }
}

/// D162, D166: a failure says why and backs off; a usage limit names the
/// account and starts no back-off; a gain under 10 % backs off until the
/// context grew by another 10 % of the threshold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failures_and_small_gains_back_off_and_a_usage_limit_does_not() {
    // A failure.
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.compact_reply = json!({ "status": "overflow", "failure": {
        "kind": "rate_limited", "message": "Too many requests." } });
    let stack = Stack::new(store, projects(), global(None)).await;
    stack.run(S, 3).await;
    let done = stack.completions(1).await;
    {
        let store = stack.store();
        let message = "Auto-compact failed: Too many requests. The conversation goes on and compacts at the model's limit.";
        assert_eq!(done[0]["status"], "failed");
        assert_eq!(done[0]["message"], message);
        assert_eq!(done[0]["failure"]["kind"], "rate_limited");
        let notice = store
            .custom(S, "notice", Some("compaction_failed"))
            .unwrap();
        assert_eq!(notice["data"]["message"], message);
        assert_eq!(notice["data"]["failure"]["kind"], "rate_limited");
        let backoff = store.get(autocompact::BACKOFF_SCOPE, S);
        assert_eq!(backoff["at_tokens"], 162_000);
        assert_eq!(backoff["reason"], "failed");
    }
    drop(stack);

    // A usage limit: the account's name from tmux, no clock time, no back-off.
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.compact_reply = json!({ "status": "overflow", "failure": {
        "kind": "usage_limit", "message": "This Claude Code account reached its usage limit.",
        "error_details": { "usage_limit": true, "window": "five_hour",
                           "resets_at_ms": 1_700_000_000_000_u64 } } });
    store.tmux = Some(json!({ "available": true, "global": "work", "accounts": [
        { "id": "work", "name": "Personal" } ] }));
    let stack = Stack::new(store, projects(), global(None)).await;
    stack.run(S, 3).await;
    let done = stack.completions(1).await;
    {
        let store = stack.store();
        assert_eq!(
            done[0]["message"],
            "Auto-compact failed: Personal reached its usage limit. The conversation goes on and compacts again after its next turn."
        );
        assert_eq!(
            done[0]["failure"]["error_details"]["resets_at_ms"],
            1_700_000_000_000_u64
        );
        assert!(store.get(autocompact::BACKOFF_SCOPE, S).is_null());
    }
    drop(stack);

    // A gain under 10 %: 162k → 151k.
    let mut store = ended_world(150_000, 12_000, 916_000);
    store.count_tokens = 135_000;
    let stack = Stack::new(store, projects(), global(None)).await;
    stack.run(S, 3).await;
    let done = stack.completions(1).await;
    assert_eq!(done[0]["context_after"], 151_000);
    let backoff = stack.store().get(autocompact::BACKOFF_SCOPE, S);
    assert_eq!(backoff["at_tokens"], 162_000);
    assert_eq!(backoff["reason"], "small_gain");
    // The next turn at 170k waits (< 162k + 16k); at 178k it compacts again.
    for (total, compacts) in [(165_000, 1), (173_000, 2)] {
        {
            let mut store = stack.store();
            let snap = snapshot(S, total, 5_000, 916_000);
            store.put("harness_turn", S, ended_turn(S, snap.clone()));
            store.put("harness_context", S, snap);
        }
        stack.run(S, 3).await;
        let store = stack.store();
        assert_eq!(
            store.sent("context::compact").len(),
            compacts,
            "at {total} + 5k"
        );
        assert_eq!(turn_record(&store, S)["status"], "completed");
    }
}

/// A turn's first step that inherits a project setting: the budget, the
/// instructions and the account go to `context::assemble` (D159-D161).
fn generate_world(assemble_reply: Value) -> Store {
    let mut store = Store {
        assemble_reply,
        count_tokens: COUNTED,
        ..Store::default()
    };
    store.sessions.insert(
        S.into(),
        session(S, "Fix the build", json!({ "project_id": ACME })),
    );
    store.messages.insert(S.into(), transcript()[..3].to_vec());
    store.put(
        "harness_turn",
        S,
        json!({
            "turn_id": TURN, "session_id": S, "status": "running", "step": 0,
            "turn_count": 0, "depth": 0,
            "options": {
                "model": MODEL, "provider": "claude-code", "max_turns": 8,
                "provider_options": { "claude-code": { "account": "work" } },
            },
            "account": { "id": "work", "source": "session" },
            "created_at": 1, "updated_at": 1,
        }),
    );
    store
}

fn compacted_assembly(echo: Option<Value>) -> Value {
    let mut reply = json!({
        "token_count": 30_000, "usable": 916_000, "effective_max_output_tokens": 64_000,
        "applied": { "initial_token_count": 181_000, "compacted": true, "summary": "## Goal",
                     "tail_start_index": 1, "tokens_before": 150_000,
                     "summarized_head_tokens": 150_000 },
    });
    if let Some(echo) = echo {
        reply["compaction_budget"] = echo;
        reply["compaction"] = json!({ "trigger": "budget", "status": "compacted" });
    }
    reply
}

/// D159, D160, contract C: an inline compaction at the budget is recorded as
/// `inline` with its id, threshold, rule and context sizes, emits only its
/// completed phase, and joins the log; the snapshot carries the numbers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_inline_compaction_at_the_budget_is_recorded_and_emitted() {
    let stack = Stack::new(
        generate_world(compacted_assembly(Some(json!(180_000)))),
        projects(),
        global(None),
    )
    .await;
    stack.run(S, 0).await;
    let done = stack.completions(1).await;
    let store = stack.copy();
    let assemble = &store.sent("context::assemble")[0];
    assert_eq!(assemble["options"]["compaction_budget"], 180_000);
    assert_eq!(assemble["options"]["compaction_instructions"], INSTRUCTIONS);
    assert_eq!(
        assemble["options"]["provider_options"],
        json!({ "claude-code": { "account": "work" } })
    );

    let compaction_id = format!("cmp_{TURN}_0");
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["compaction_id"], compaction_id);
    assert_eq!(record["trigger"], "inline");
    assert_eq!(record["source"], "auto_inline");
    assert_eq!(
        record["threshold_tokens"], 160_000,
        "effective, not the cap"
    );
    assert_eq!(record["rule"], acme_rule());
    assert_eq!(record["context_before"], 181_000);
    // The assembled count (a recount after stripping pre-compaction thinking
    // replaces context-manager's).
    let after = record["assembled_token_count"].as_u64().unwrap();
    assert_eq!(record["context_after"], after);
    assert!(store.custom(S, "notice", None).is_none(), "no start notice");

    let events = store.events_of(ON_COMPACTION_FN);
    assert_eq!(events.len(), 1, "only the completed phase: {events:?}");
    assert_eq!(
        done[0],
        json!({
            "session_id": S, "compaction_id": compaction_id, "phase": "completed",
            "timestamp": done[0]["timestamp"], "trigger": "inline", "source": "auto_inline",
            "threshold_tokens": 160_000, "rule": acme_rule(), "status": "ok",
            "message": format!(
                "Auto-compacted during the turn at 160k · 181k → {} tokens · acme-web rule",
                autocompact::short_tokens(after)
            ),
            "entry_ids": [format!("e_{TURN}_0_compaction")], "tokens_before": 150_000,
            "tokens_after": after, "context_before": 181_000, "context_after": after,
        })
    );

    let turn = turn_record(&store, S);
    assert_eq!(
        turn["autocompact"],
        json!({ "setting_tokens": 160_000, "rule": acme_rule() })
    );
    assert_eq!(
        turn["context_snapshot"]["autocompact"],
        json!({ "setting_tokens": 160_000, "effective_tokens": 160_000,
                "cap_tokens": 180_000, "rule": acme_rule() })
    );
    let log = autocompact::log(&stack.deps, LogRequest::default())
        .await
        .unwrap();
    assert_eq!(log.len(), 1);
    assert_eq!(
        serde_json::to_value(log[0].trigger).unwrap(),
        json!("inline")
    );
}

/// The messages of the step after `compact` left its record, as they went to
/// context-manager, and the ones of the request it compacted; then the same
/// step over a record with no file names, as an older harness left it.
async fn around_a_compaction(inline: bool) -> [Vec<Value>; 3] {
    let sent = |id: &str, name: &str, text: &str| {
        json!({ "entry_id": id, "message": { "role": "user", "timestamp": 1, "content": [
            { "type": "text", "text": text },
            { "type": "file", "attachment_id": format!("a_{id}"), "name": name, "mime": "image/png", "size": 1 },
        ] } })
    };
    let mut store = generate_world(compacted_assembly(Some(json!(180_000))));
    store.assemble_reply["applied"]["tail_start_index"] = json!(2);
    store.compact_reply = ok_compact();
    let log = store.messages.get_mut(S).unwrap();
    log[0] = sent("u1", "image.png", "What is this?");
    log[2] = sent(
        "u2",
        "image.png",
        r#"Fix @attachment(id="a_u2") as in @attachment(id="a_u1")"#,
    );
    let turn = store.get("harness_turn", S);
    let stack = Stack::new(store, projects(), global(None)).await;
    let request = if inline {
        stack.run(S, 0).await;
        stack.store().sent("context::assemble").pop()
    } else {
        let request = json!({ "session_id": S, "model": MODEL, "provider": "claude-code" });
        harness::functions::compact::handle(&stack.deps, serde_json::from_value(request).unwrap())
            .await
            .unwrap();
        stack.store().sent("context::compact").pop()
    };
    let messages =
        |request: Option<Value>| request.unwrap()["messages"].as_array().unwrap().clone();
    let compacted = messages(request);
    let mut next = Vec::new();
    for old_record in [false, true] {
        {
            let mut store = stack.store();
            store.put("harness_turn", S, turn.clone());
            store.assemble_reply["applied"] = json!({ "compacted": false });
            if old_record {
                let log = store.messages.get_mut(S).unwrap();
                let record = log
                    .iter_mut()
                    .find(|entry| entry["custom"]["custom_type"] == "compaction")
                    .unwrap();
                let names = record["custom"]["data"]
                    .as_object_mut()
                    .unwrap()
                    .remove("file_names");
                assert_eq!(
                    names,
                    Some(json!([{ "attachment_id": "a_u1", "name": "image.png" }]))
                );
            }
        }
        let steps = stack.store().sent("context::assemble").len();
        stack.run(S, 0).await;
        let mut assembled = stack.store().sent("context::assemble");
        assert_eq!(assembled.len(), steps + 1);
        next.push(messages(assembled.pop()));
    }
    let old = next.pop().unwrap();
    [compacted, next.pop().unwrap(), old]
}

/// Prevents: a compaction, inside a turn or at its end, that takes what the
/// harness told the model for the start of an exchange.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn context_manager_is_told_which_messages_nobody_sent() {
    let mut store = generate_world(compacted_assembly(Some(json!(180_000))));
    store.compact_reply = ok_compact();
    let nudge = json!({ "entry_id": "x1", "origin": { "turn_id": "t", "validation": true },
        "message": { "role": "user", "timestamp": 1,
            "content": [{ "type": "text", "text": "Your previous result was not accepted." }] } });
    let notice = json!({ "entry_id": "x2", "custom": { "custom_type": "model_notice",
        "data": { "kind": "registry-changed", "text": "[harness] registry changed" } } });
    let log = store.messages.get_mut(S).unwrap();
    log.insert(1, nudge);
    log.insert(4, notice);
    let stack = Stack::new(store, projects(), global(None)).await;
    let request = json!({ "session_id": S, "model": MODEL, "provider": "claude-code" });
    harness::functions::compact::handle(&stack.deps, serde_json::from_value(request).unwrap())
        .await
        .unwrap();
    let compact = stack.store().sent("context::compact").pop().unwrap();
    assert_eq!(compact["options"]["notice_indices"], json!([1, 4]));

    // The record it left keeps the messages from the question on.
    stack.run(S, 0).await;
    let assemble = stack.store().sent("context::assemble").pop().unwrap();
    let sent = assemble["messages"].as_array().unwrap();
    let told = assemble["options"]["notice_indices"].as_array().unwrap();
    assert!(!told.is_empty(), "{assemble}");
    for index in told {
        let text = &sent[index.as_u64().unwrap() as usize]["content"][0]["text"];
        assert_eq!(text, "[harness] registry changed");
    }
}

/// The step after a compaction sends the messages it kept as the request it
/// compacted had them: the file named before the tail keeps its name, and the
/// id that tells the other one apart from it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_messages_a_compaction_keeps_are_sent_as_before() {
    for inline in [true, false] {
        let [compacted, next, old] = around_a_compaction(inline).await;
        assert_eq!(compacted.len(), 3);
        assert_eq!(next, compacted[2..], "inline: {inline}");
        assert_eq!(
            next[0]["content"][0]["text"],
            r#"Fix image.png (a_u2) as in image.png (@attachment(id="a_u1"))"#
        );
        // An older harness's record: the name is lost, the id is not.
        assert_eq!(
            old[0]["content"][0]["text"],
            r#"Fix image.png as in @attachment(id="a_u1")"#
        );
    }
}

/// A context-manager older than 1.3.0 echoes no budget: the turn runs at
/// the model's limit, and its compaction is a `limit` one, not logged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_context_manager_compacts_at_the_models_limit() {
    let stack = Stack::new(
        generate_world(compacted_assembly(None)),
        projects(),
        global(None),
    )
    .await;
    stack.run(S, 0).await;
    let done = stack.completions(1).await;
    let store = stack.copy();
    // The budget went out; the older context-manager dropped it.
    assert_eq!(
        store.sent("context::assemble")[0]["options"]["compaction_budget"],
        180_000
    );
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "limit");
    assert_eq!(record["source"], "limit");
    assert!(record.get("threshold_tokens").is_none());
    assert!(record.get("rule").is_none());
    assert_eq!(done[0]["trigger"], "limit");
    let after = record["context_after"].as_u64().unwrap();
    assert_eq!(
        done[0]["message"],
        format!(
            "Compacted at the model's limit · 181k → {} tokens",
            autocompact::short_tokens(after)
        )
    );
    assert!(
        autocompact::log(&stack.deps, LogRequest::default())
            .await
            .unwrap()
            .is_empty(),
        "the log keeps auto and inline only"
    );
}

/// D160 and the clarified contract: a failed or busy inline attempt writes
/// no notice, starts no back-off, and drops the budget for the rest of the
/// turn. So does one at the model's own limit (`trigger: "usable"`): the
/// context is then past the budget too, and every later step would call the
/// summariser again on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_inline_attempt_drops_the_budget_for_the_rest_of_the_turn() {
    for (trigger, usable, status) in [
        ("budget", 916_000, "failed"),
        ("budget", 916_000, "busy"),
        ("usable", 175_000, "failed"),
        ("usable", 175_000, "busy"),
    ] {
        let status = format!("{trigger} {status}");
        let reply = json!({
            "token_count": 170_000, "usable": usable, "effective_max_output_tokens": 64_000,
            "applied": { "initial_token_count": 181_000, "compacted": false },
            "compaction_budget": usable.min(180_000),
            "compaction": { "trigger": trigger, "status": status.split(' ').nth(1),
                            "failure": { "kind": "timeout", "message": "slow" } },
        });
        let stack = Stack::new(generate_world(reply), projects(), global(None)).await;
        stack.run(S, 0).await;
        // The step is delivered again (its provider call never went out).
        stack.run(S, 0).await;
        let store = stack.store();
        let assembled = store.sent("context::assemble");
        assert_eq!(assembled[0]["options"]["compaction_budget"], 180_000);
        assert!(
            assembled
                .last()
                .unwrap()
                .get("options")
                .and_then(|options| options.get("compaction_budget"))
                .is_none(),
            "{status}: no budget after the attempt"
        );
        assert_eq!(turn_record(&store, S)["autocompact"]["paused"], true);
        assert!(store.custom(S, "notice", None).is_none(), "{status}");
        assert!(store.events_of(ON_COMPACTION_FN).is_empty(), "{status}");
        assert!(store.get(autocompact::BACKOFF_SCOPE, S).is_null());
    }
}

/// A side chat reads its conversation's metadata as it is: one with no
/// `autocompact` (empty metadata included) inherits, through its project
/// and the global. Only a conversation that is gone leaves the side chat its
/// frozen copy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_falls_back_to_its_copy_only_when_its_conversation_is_gone() {
    let cases = [
        (Some(json!({})), json!({ "scope": "global" }), Some(300_000)),
        (
            Some(json!({ "project_id": ACME })),
            acme_rule(),
            Some(160_000),
        ),
        (None, json!({ "scope": "session" }), Some(600_000)),
    ];
    for (parent, rule, tokens) in cases {
        let mut store = Store::default();
        if let Some(metadata) = &parent {
            store
                .sessions
                .insert(S.into(), session(S, "Fix the build", metadata.clone()));
        }
        // The side chat's copy, frozen when it opened.
        store.sessions.insert(
            SIDE.into(),
            session(
                SIDE,
                "Side chat",
                json!({ "side_chat_of": S, "project_id": ACME,
                        "autocompact": { "mode": "tokens", "tokens": 600_000 } }),
            ),
        );
        let stack = Stack::new(store, projects(), global(Some(300_000))).await;
        let record =
            serde_json::from_value(ended_turn(SIDE, snapshot(SIDE, 100_000, 5_000, 916_000)))
                .unwrap();
        let session = stack.deps.session().await;
        let resolution = autocompact::resolve(&stack.deps, &session, &record).await;
        assert_eq!(
            serde_json::to_value(&resolution.rule).unwrap(),
            rule,
            "{parent:?}"
        );
        assert_eq!(resolution.setting_tokens, tokens, "{parent:?}");
    }
}

/// A sub-agent copies only `project_id`: it follows its project (and the
/// cap applies inside its turns), never its parent's conversation value.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sub_agent_follows_its_project_not_its_parents_conversation() {
    let mut store = generate_world(compacted_assembly(Some(json!(180_000))));
    store.sessions.insert(
        S.into(),
        session(
            S,
            "Parent",
            json!({ "project_id": ACME, "autocompact": { "mode": "tokens", "tokens": 600_000 } }),
        ),
    );
    store.sessions.insert(
        CHILD.into(),
        session(CHILD, "Child", json!({ "project_id": ACME })),
    );
    store
        .messages
        .insert(CHILD.into(), transcript()[..1].to_vec());
    let mut turn = turn_record(&store, S);
    turn["session_id"] = json!(CHILD);
    turn["depth"] = json!(1);
    turn["parent"] = json!({ "session_id": S, "turn_id": "t-p", "function_call_id": "c1" });
    store.put("harness_turn", CHILD, turn);
    store.put(
        "harness_turn",
        S,
        json!({ "turn_id": "t-p", "session_id": S, "status": "awaiting_functions", "step": 1,
                "turn_count": 1, "depth": 0, "options": { "model": MODEL, "max_turns": 8 },
                "account": { "id": "work", "source": "session" },
                "created_at": 1, "updated_at": 1 }),
    );
    store.tmux = Some(json!({ "available": true, "global": "work", "accounts": [
        { "id": "work", "name": "Personal" } ] }));
    let stack = Stack::new(store, projects(), global(None)).await;
    stack.run(CHILD, 0).await;
    let store = stack.store();
    let assemble = &store.sent("context::assemble")[0];
    assert_eq!(assemble["options"]["compaction_budget"], 180_000);
    assert_eq!(
        turn_record(&store, CHILD)["autocompact"]["rule"],
        acme_rule()
    );
}

/// D161: `/compact` and `harness::compact` resolve the conversation's
/// account at the call; a side chat uses its lock's; another provider's
/// model gets none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_compaction_runs_on_the_conversations_account() {
    let mut store = Store {
        compact_reply: ok_compact(),
        count_tokens: COUNTED,
        tmux: Some(json!({ "available": true, "global": "work", "accounts": [
            { "id": "work", "name": "Work" }, { "id": "personal", "name": "Personal" } ] })),
        ..Store::default()
    };
    store.sessions.insert(
        S.into(),
        session(S, "Fix the build", json!({ "claude_account": "personal" })),
    );
    store.sessions.insert(
        SIDE.into(),
        session(SIDE, "Side chat", json!({ "side_chat_of": S })),
    );
    // `/compact` sent from a client, on a conversation of its own.
    store.sessions.insert(
        "s-command".into(),
        session(
            "s-command",
            "Command",
            json!({ "claude_account": "personal" }),
        ),
    );
    for id in [S, SIDE, "s-command"] {
        store.messages.insert(id.into(), transcript());
    }
    store.put(
        "harness_side_chat",
        SIDE,
        json!({ "session_id": SIDE, "parent_session_id": S, "model": MODEL,
                "provider": "claude-code",
                "account": { "id": "work", "source": "session" },
                "created_at_ms": 1, "source": "open" }),
    );
    let stack = Stack::new(store, projects(), global(None)).await;
    let compact = |session_id: &str, model: &str| {
        serde_json::from_value(json!({ "session_id": session_id, "model": model,
            "provider": model.split('/').next() }))
        .unwrap()
    };
    harness::functions::compact::handle(&stack.deps, compact(S, MODEL))
        .await
        .unwrap();
    harness::functions::compact::handle(&stack.deps, compact(SIDE, MODEL))
        .await
        .unwrap();
    harness::functions::compact::handle(&stack.deps, compact(S, "anthropic/claude-x"))
        .await
        .unwrap();
    // `/compact` through `harness::send` runs in the background.
    let sent = harness::functions::send::handle(
        &stack.deps,
        serde_json::from_value(json!({ "session_id": "s-command", "message": "/compact",
            "model": MODEL, "provider": "claude-code" }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(sent.compaction.is_some());
    stack.completions(4).await;
    let store = stack.copy();
    let options: Vec<Value> = store
        .sent("context::compact")
        .iter()
        .map(|request| request["options"]["provider_options"].clone())
        .collect();
    assert_eq!(
        options,
        [
            json!({ "claude-code": { "account": "personal" } }),
            json!({ "claude-code": { "account": "work" } }),
            Value::Null,
            json!({ "claude-code": { "account": "personal" } }),
        ]
    );
    // `/compact` keeps its own words and records `trigger: "command"`.
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "command");
    assert_eq!(record["source"], "command");
    assert!(record.get("threshold_tokens").is_none());
    assert!(
        autocompact::log(&stack.deps, LogRequest::default())
            .await
            .unwrap()
            .is_empty()
    );
}

fn log_outcome(session_id: &str, n: u64) -> harness::compaction::Outcome {
    harness::compaction::inline_outcome(
        session_id,
        &format!("cmp_{n}"),
        harness::compaction::Trigger::Inline,
        Some(160_000),
        None,
        None,
        Some(170_000 + n),
        Some(30_000),
        Vec::new(),
    )
}

/// D166: one document, a ring of 50 updated with compare-and-swap (a write
/// that raced another harness keeps both), newest first; deleting a session
/// drops its entries and its back-off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_log_is_a_ring_of_fifty_and_a_delete_drops_a_session() {
    let mut store = Store::default();
    for id in [S, SIDE] {
        store
            .sessions
            .insert(id.into(), session(id, &format!("Title {id}"), json!({})));
    }
    store.put(
        autocompact::BACKOFF_SCOPE,
        SIDE,
        json!({ "at_tokens": 1, "reason": "failed", "at_ms": 1 }),
    );
    store.log_interference = Some(json!({
        "session_id": "s-other", "title": "Another harness", "at_ms": 1, "trigger": "auto",
        "threshold_tokens": 100_000, "context_before": 101_000, "context_after": 20_000,
        "rule": { "scope": "global" } }));
    let stack = Stack::new(store, projects(), global(None)).await;
    let session = stack.deps.session().await;
    autocompact::log_compaction(&stack.deps, &session, &log_outcome(S, 0)).await;
    let log = autocompact::log(&stack.deps, LogRequest::default())
        .await
        .unwrap();
    let ids: Vec<&str> = log.iter().map(|entry| entry.session_id.as_str()).collect();
    assert_eq!(ids, [S, "s-other"], "the raced write kept both");
    assert_eq!(log[0].title, format!("Title {S}"));

    for n in 1..=60 {
        let id = if n % 2 == 0 { S } else { SIDE };
        autocompact::log_compaction(&stack.deps, &session, &log_outcome(id, n)).await;
    }
    let all = autocompact::log(&stack.deps, LogRequest { limit: Some(500) })
        .await
        .unwrap();
    assert_eq!(all.len(), 50);
    assert_eq!(all[0].context_before, Some(170_060), "newest first");
    assert_eq!(all[49].context_before, Some(170_011));
    assert_eq!(
        autocompact::log(&stack.deps, LogRequest::default())
            .await
            .unwrap()
            .len(),
        20
    );

    autocompact::forget_session(&stack.deps, SIDE)
        .await
        .unwrap();
    let left = autocompact::log(&stack.deps, LogRequest { limit: Some(50) })
        .await
        .unwrap();
    assert_eq!(left.len(), 25);
    assert!(left.iter().all(|entry| entry.session_id == S));
    assert!(
        stack
            .store()
            .get(autocompact::BACKOFF_SCOPE, SIDE)
            .is_null()
    );
}

/// D165: the models that ran a turn here in the last 7 days, newest first,
/// named from the router catalog (an unlisted model keeps its id and has no
/// window).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn models_lists_what_ran_this_week_with_the_catalog() {
    let mut store = Store::default();
    store.catalog.insert(
        MODEL.into(),
        json!({ "id": MODEL, "provider": "claude-code", "display_name": "Claude Opus 5.5",
                "context_window": 200_000, "max_output_tokens": 64_000 }),
    );
    store.put(
        autocompact::MODELS_SCOPE,
        "old",
        json!({ "provider": "anthropic", "model": "claude-old", "usable": 100_000,
                "last_used_ms": 1 }),
    );
    let stack = Stack::new(store, projects(), global(None)).await;
    autocompact::note_model(&stack.deps, Some("claude-code"), MODEL, 116_000).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    autocompact::note_model(&stack.deps, None, "local/tiny", 20_000).await;
    let models = autocompact::models(&stack.deps, ModelsRequest {})
        .await
        .unwrap();
    let models = serde_json::to_value(&models).unwrap();
    assert_eq!(models.as_array().unwrap().len(), 2, "{models}");
    assert_eq!(models[0]["model"], "local/tiny");
    assert_eq!(models[0]["provider"], "local");
    assert_eq!(models[0]["name"], "local/tiny");
    assert_eq!(models[0]["context_window"], Value::Null);
    assert_eq!(models[1]["model"], MODEL);
    assert_eq!(models[1]["name"], "Claude Opus 5.5");
    assert_eq!(models[1]["context_window"], 200_000);
    assert_eq!(models[1]["usable"], 116_000);
}

// ── before the first message after a pause (options.compact_first) ──

/// S's finished conversation of 216k tokens, and what a step assembles.
fn returned_world() -> Store {
    let mut world = ended_world(216_000, 0, 916_000);
    // No size of its own: only the send asks to compact.
    world
        .sessions
        .insert(S.into(), session(S, "Fix the build", json!({})));
    world.assemble_reply = json!({
        "token_count": 30_000, "usable": 916_000, "effective_max_output_tokens": 64_000,
        "applied": { "initial_token_count": 30_000, "compacted": false },
        "compaction_budget": null,
    });
    let mut turn = turn_record(&world, S);
    turn["status"] = json!("completed");
    world.put("harness_turn", S, turn);
    world
}

/// S is long, and its last answer and the provider's cache are hours ago.
fn gone_cold(store: &mut Store) {
    store.put("harness_context", S, snapshot(S, 216_000, 0, 916_000));
}

async fn send_back(stack: &Stack, compact_first: Option<bool>) {
    let mut options = json!({});
    if let Some(on) = compact_first {
        options["compact_first"] = json!(on);
    }
    send_with(stack, options).await;
}

async fn send_with(stack: &Stack, options: Value) {
    harness::functions::send::handle(
        &stack.deps,
        serde_json::from_value(
            json!({ "session_id": S, "message": "And the docs.", "options": options }),
        )
        .unwrap(),
    )
    .await
    .expect("the send is accepted");
}

/// The message runs on the summary, stays word for word itself, and only the
/// turn whose send asked for it compacts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_can_compact_before_its_message_runs() {
    let stack = Stack::new(returned_world(), projects(), global(None)).await;
    send_back(&stack, Some(true)).await;
    assert!(
        stack.store().sent("context::compact").is_empty(),
        "the turn does it"
    );
    stack.run(S, 0).await;
    let done = stack.completions(1).await;
    let store = stack.copy();
    let compact = &store.sent("context::compact")[0];
    assert_eq!(compact["options"]["instructions"], INSTRUCTIONS);
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "return");
    assert_eq!(record["context_before"], 216_000);
    let started = store.custom(S, "notice", Some("compacting")).unwrap();
    assert_eq!(started["data"]["message"], "Compacting before sending…");
    assert_eq!(
        done[0]["message"],
        "Compacted before sending · 216k → 34k tokens"
    );
    let assemble = &store.sent("context::assemble")[0];
    assert_eq!(
        assemble["options"]["previous_summary"],
        ok_compact()["summary"]
    );
    let last = assemble["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["content"][0]["text"], "And the docs.");

    // The step is delivered again: no second summary.
    stack.run(S, 0).await;
    assert_eq!(stack.store().sent("context::compact").len(), 1);
}

/// A client can be behind: where another device went on with the conversation
/// or compacted it, the message runs on what is there. What another model has
/// cached helps this one nothing, and neither does a request nobody answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_another_device_went_on_with_is_not_compacted() {
    let now = harness::types::message::AgentMessage::now_ms();
    let minute = 60_000;
    let cases = [
        (
            "answered a moment ago",
            json!({ "timestamp": now - minute }),
            false,
        ),
        (
            "still cached after an hour",
            json!({ "timestamp": now - 90 * minute, "cache_expires_at_ms": now + minute }),
            false,
        ),
        (
            "compacted since",
            json!({ "total": 34_000, "usage": null }),
            false,
        ),
        (
            "cold",
            json!({ "timestamp": now - 61 * minute, "cache_expires_at_ms": now - minute }),
            true,
        ),
        (
            "answered by another model a moment ago",
            json!({ "timestamp": now - minute, "model": "another" }),
            false,
        ),
        (
            "cached for another model",
            json!({ "timestamp": now - 90 * minute, "cache_expires_at_ms": now + minute,
                    "model": "another" }),
            true,
        ),
        (
            "asked, never answered",
            json!({ "timestamp": now - minute, "usage": null }),
            true,
        ),
        ("nothing stored", json!({}), false),
        (
            "refused, with an empty usage",
            json!({ "timestamp": now - minute, "usage": {} }),
            true,
        ),
    ];
    for (case, change, compacts) in cases {
        let mut world = returned_world();
        let mut snap = snapshot(S, 216_000, 0, 916_000);
        for (key, value) in change.as_object().unwrap() {
            snap[key] = value.clone();
        }
        world.put("harness_context", S, snap);
        if case == "nothing stored" {
            world.put("harness_context", S, Value::Null);
        }
        let stack = Stack::new(world, projects(), global(None)).await;
        send_back(&stack, Some(true)).await;
        stack.run(S, 0).await;
        let store = stack.copy();
        let asked = store.sent("context::compact").len();
        assert_eq!(asked, usize::from(compacts), "{case}");
        assert_eq!(store.sent("context::assemble").len(), 1, "{case}");
        if !compacts {
            assert!(store.custom(S, "notice", None).is_none(), "{case}");
        }
    }
}

/// Without the option nothing compacts, and a failed summary keeps no
/// message back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_runs_on_the_whole_conversation_otherwise() {
    for option in [None, Some(false)] {
        let stack = Stack::new(returned_world(), projects(), global(None)).await;
        send_back(&stack, option).await;
        stack.run(S, 0).await;
        let store = stack.copy();
        assert!(store.sent("context::compact").is_empty(), "{option:?}");
        assert_eq!(store.sent("context::assemble").len(), 1, "{option:?}");
    }

    let mut world = returned_world();
    world.compact_reply = json!({ "status": "overflow", "failure": {
        "kind": "rate_limited", "message": "Too many requests." } });
    let stack = Stack::new(world, projects(), global(None)).await;
    send_back(&stack, Some(true)).await;
    stack.run(S, 0).await;
    let done = stack.completions(1).await;
    assert_eq!(
        done[0]["message"],
        "Compacting before sending failed: Too many requests. Your message runs on the whole conversation."
    );
    let store = stack.copy();
    let assemble = &store.sent("context::assemble")[0];
    assert!(assemble["options"].get("previous_summary").is_none());
}

// ── the summary written ahead (compaction.background) ──

/// S's stored turn, following acme-web's 160k, with a context of `size`.
fn turn_at(store: &mut Store, size: u64) -> harness::types::turn::TurnRecord {
    let snap = snapshot(S, size - 12_000, 12_000, 916_000);
    let mut turn = turn_record(store, S);
    turn["autocompact"] = json!({ "setting_tokens": 160_000, "rule": acme_rule() });
    turn["context_snapshot"] = snap.clone();
    store.put("harness_context", S, snap);
    store.put("harness_turn", S, turn.clone());
    serde_json::from_value(turn).unwrap()
}

impl Stack {
    /// As after a reply that left the context at `size`: start the summary.
    async fn reply_at(&self, size: u64) {
        let record = turn_at(&mut self.store(), size);
        let last_entry = self.store().messages[S].last().unwrap()["entry_id"].clone();
        let last_entry = last_entry.as_str().unwrap().to_string();
        harness::compaction::ahead::after_reply(
            &self.deps,
            &record,
            true,
            Some(harness::compaction::ahead::StepRequest::new(
                json!({ "messages": [], "system_prompt": "the chat's own" }),
                Some(last_entry),
            )),
        )
        .await;
    }

    async fn ahead_of(world: Store) -> Self {
        let background = harness::config::CompactionConfig {
            background: true,
            ..Default::default()
        };
        Self::with_compaction(world, background).await
    }

    async fn with_compaction(world: Store, compaction: harness::config::CompactionConfig) -> Self {
        let stack = Self::new(world, projects(), global(None)).await;
        let cfg = WorkerConfig {
            compaction,
            ..(*stack.deps.cfg().await).clone()
        };
        *stack.deps.config.write().await = Arc::new(cfg);
        stack
    }

    async fn summary_ready(&self) {
        wait_until("the summary is ready", || self.deps.ahead.is_ready(S)).await;
    }

    /// One was started and not dropped: `after_reply` claims its place before
    /// it returns, so there is nothing to wait for.
    fn has_one(&self) -> bool {
        self.deps.ahead.is_taken(S)
    }

    fn compactions_of(&self) -> usize {
        self.store().sent("context::compact").len()
    }
}

fn plain_assembly() -> Value {
    json!({ "token_count": 30_000, "usable": 916_000, "effective_max_output_tokens": 64_000,
            "applied": { "initial_token_count": 30_000, "compacted": false },
            "compaction_budget": 180_000 })
}

/// S between two steps: its next one generates.
fn step_world() -> Store {
    let mut store = generate_world(plain_assembly());
    store.compact_reply = ok_compact();
    store.messages.insert(S.into(), transcript());
    store
}

/// Off (the default), below 85 % of the threshold, and for a sub-agent whose
/// turn ended, nothing is written ahead; from there on one summary is, on the
/// conversation's account, and nobody is told of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_is_written_ahead_near_the_threshold_when_it_is_on() {
    let off = Stack::new(step_world(), projects(), global(None)).await;
    off.reply_at(150_000).await;
    assert!(!off.has_one(), "off");
    drop(off);

    let stack = Stack::ahead_of(step_world()).await;
    stack.reply_at(135_999).await;
    let mut child = turn_at(&mut stack.store(), 150_000);
    child.depth = 1;
    harness::compaction::ahead::after_reply(&stack.deps, &child, false, None).await;
    assert!(!stack.has_one());

    stack.reply_at(136_000).await;
    stack.summary_ready().await;
    // The next replies start no second one.
    stack.reply_at(150_000).await;
    assert!(stack.deps.ahead.is_ready(S), "the first one still waits");
    let store = stack.copy();
    let sent = store.sent("context::compact");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["options"]["provider_options"],
        json!({ "claude-code": { "account": "work" } })
    );
    assert_eq!(sent[0]["options"]["instructions"], INSTRUCTIONS);
    assert_ne!(sent[0]["options"]["lease_key"], S, "a lease of its own");
    assert_eq!(
        sent[0]["options"]["chat_request"]["system_prompt"], "the chat's own",
        "asked for inside the conversation's request"
    );
    assert!(store.customs(S).is_empty(), "{:?}", store.customs(S));
    assert!(store.events.is_empty());
    assert!(store.sent("session::set-status").is_empty());
}

/// The end of a turn past its threshold takes the summary that is there:
/// the record, the event and the log of an automatic compaction, without a
/// second call to the summariser.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_takes_the_summary_written_ahead() {
    let stack = Stack::ahead_of(ended_world(150_000, 12_000, 916_000)).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    stack.store().hold = Some("context::compact");
    turn_at(&mut stack.store(), 162_000);
    stack.run(S, 3).await;
    let done = stack.completions(1).await;
    let turn_completed = stack.turn_completed().await;
    let store = stack.copy();
    assert_eq!(store.sent("context::compact").len(), 1);
    assert!(store.custom(S, "notice", Some("compacting")).is_none());
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["summary"], ok_compact()["summary"]);
    assert_eq!(record["tail_start_entry_id"], "u2");
    assert_eq!(record["trigger"], "auto");
    assert_eq!(record["threshold_tokens"], 160_000);
    assert_eq!(record["context_before"], 162_000);
    assert_eq!(record["context_after"], AFTER);
    assert_eq!(done[0]["status"], "ok");
    assert_eq!(done[0]["compaction_id"], record["compaction_id"]);
    assert_eq!(
        store.events_of(ON_COMPACTION_FN).len(),
        1,
        "completed only: nothing started that anyone waits for"
    );
    assert_eq!(turn_completed["context"]["total"], AFTER);
    let log = autocompact::log(&stack.deps, LogRequest::default());
    assert_eq!(log.await.unwrap().len(), 1);
}

/// A turn that ends while the summary is still being written ends at once;
/// the next turn's first step takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_turn_does_not_wait_for_a_summary_being_written() {
    let mut world = ended_world(150_000, 12_000, 916_000);
    world.assemble_reply = plain_assembly();
    world.hold = Some("context::compact");
    let stack = Stack::ahead_of(world).await;
    stack.reply_at(140_000).await;
    stack.held("context::compact").await;
    turn_at(&mut stack.store(), 162_000);
    stack.run(S, 3).await;
    stack.turn_completed().await;
    assert_eq!(turn_record(&stack.store(), S)["status"], "completed");
    assert!(stack.store().custom(S, "compaction", None).is_none());

    stack.release();
    stack.summary_ready().await;
    {
        let mut store = stack.store();
        let mut next = generate_world(plain_assembly()).get("harness_turn", S);
        next["turn_id"] = json!("t-next");
        store.put("harness_turn", S, next);
        let entries = store.messages.get_mut(S).unwrap();
        entries.push(user("u3", "And the docs."));
    }
    stack.run(S, 0).await;
    let store = stack.copy();
    assert_eq!(store.sent("context::compact").len(), 1);
    let assemble = &store.sent("context::assemble")[0];
    assert_eq!(
        assemble["options"]["previous_summary"],
        ok_compact()["summary"]
    );
    let kept: Vec<&Value> = assemble["messages"].as_array().unwrap().iter().collect();
    assert_eq!(kept[0]["content"][0]["text"], "And the flaky test.");
    assert_eq!(kept.last().unwrap()["content"][0]["text"], "And the docs.");
}

/// Inside a turn the summary goes in before a step's assembly once the
/// context passed the threshold, and not before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_takes_the_summary_once_it_is_due() {
    let stack = Stack::ahead_of(step_world()).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    stack.run(S, 0).await;
    assert!(stack.store().custom(S, "compaction", None).is_none());
    assert!(stack.deps.ahead.is_ready(S), "kept until it is due");

    turn_at(&mut stack.store(), 161_000);
    stack.run(S, 0).await;
    let done = stack.completions(1).await;
    let store = stack.copy();
    assert_eq!(store.sent("context::compact").len(), 1);
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "inline");
    assert_eq!(record["threshold_tokens"], 160_000);
    assert_eq!(done[0]["trigger"], "inline");
    let assembled = store.sent("context::assemble");
    let summary = |request: &Value| request["options"]["previous_summary"].clone();
    assert_eq!(summary(&assembled[0]), Value::Null);
    assert_eq!(
        summary(assembled.last().unwrap()),
        ok_compact()["summary"],
        "the same step already sends the compacted context"
    );
}

/// A step whose request may not fit waits for the summary that is being
/// written, instead of having a second one made; a Stop ends the wait.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_waits_for_the_summary_only_when_it_may_not_fit() {
    for stops in [false, true] {
        let mut world = step_world();
        world.hold = Some("context::compact");
        let stack = Arc::new(Stack::ahead_of(world).await);
        stack.reply_at(140_000).await;
        stack.held("context::compact").await;
        // Past the threshold, below the room a turn has above it: it goes on.
        turn_at(&mut stack.store(), 170_000);
        stack.run(S, 0).await;
        let before = stack.store().sent("context::assemble").len();
        assert!(before > 0);

        turn_at(&mut stack.store(), 185_000);
        let running = tokio::spawn({
            let stack = stack.clone();
            async move { stack.run(S, 0).await }
        });
        let store = stack.store.clone();
        wait_until("the person sees why it waits", || {
            let status = store.lock().unwrap().sent("session::set-status");
            status
                .last()
                .is_some_and(|s| s["reason"] == "compacting context")
        })
        .await;
        assert_eq!(stack.store().sent("context::assemble").len(), before);
        if stops {
            stack.deps.cancels.fire(TURN);
        } else {
            stack.release();
        }
        running.await.unwrap();
        let store = stack.copy();
        assert_eq!(store.sent("context::compact").len(), 1);
        let compacted = store.custom(S, "compaction", None).is_some();
        assert_eq!(compacted, !stops, "stops: {stops}");
        if stops {
            // Assembling could compact at the model's limit: another wait.
            assert_eq!(store.sent("context::assemble").len(), before);
            assert_eq!(turn_record(&store, S)["status"], "cancelled");
        }
    }
}

/// An edit of what the summary covers throws it away: the conversation
/// compacts as without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edited_conversation_does_not_get_the_old_summary() {
    let stack = Stack::ahead_of(ended_world(150_000, 12_000, 916_000)).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    {
        let mut store = stack.store();
        turn_at(&mut store, 162_000);
        store.messages.get_mut(S).unwrap()[0] = user("u1-edited", "Fix the tests.");
        store.compact_reply["summary"] = json!("## Goal\n- fix the tests");
    }
    stack.run(S, 3).await;
    stack.completions(1).await;
    let store = stack.copy();
    assert_eq!(store.sent("context::compact").len(), 2);
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["summary"], "## Goal\n- fix the tests");
    assert!(store.custom(S, "notice", Some("compacting")).is_some());
}

/// `/compact` takes the summary that is there; with guidance it asks for its
/// own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_plain_compact_command_takes_the_summary_written_ahead() {
    for (guidance, summaries) in [(None, 1), (Some("keep the ticket ids"), 2)] {
        let stack = Stack::ahead_of(ended_world(140_000, 1_000, 916_000)).await;
        stack.reply_at(140_000).await;
        stack.summary_ready().await;
        let request = compact_request(MODEL, guidance);
        harness::functions::compact::handle(&stack.deps, request)
            .await
            .unwrap();
        let store = stack.copy();
        assert_eq!(store.sent("context::compact").len(), summaries);
        let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
        assert_eq!(record["trigger"], "command");
    }
}

fn compact_request(
    model: &str,
    instructions: Option<&str>,
) -> harness::functions::compact::CompactRequest {
    let mut request = json!({ "session_id": S, "model": model, "provider": "claude-code" });
    if let Some(instructions) = instructions {
        request["instructions"] = json!(instructions);
    }
    serde_json::from_value(request).unwrap()
}

/// A summary another model wrote is not used for `/compact`: before a switch
/// to a smaller model, what stays after it may not fit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compacting_for_another_model_writes_its_own_summary() {
    let stack = Stack::ahead_of(ended_world(140_000, 1_000, 916_000)).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    let request = compact_request("claude-haiku-5-5", None);
    harness::functions::compact::handle(&stack.deps, request)
        .await
        .unwrap();
    assert_eq!(stack.compactions_of(), 2);
    assert!(!stack.deps.ahead.is_ready(S), "it no longer fits");
}

/// A `/compact` with guidance ends while a step waits for the summary being
/// written: the step goes on with the guided one, and the other is dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_guided_compact_ends_the_wait_of_a_step() {
    let mut world = step_world();
    world.hold = Some("context::compact");
    let stack = Arc::new(Stack::ahead_of(world).await);
    stack.reply_at(140_000).await;
    stack.held("context::compact").await;
    turn_at(&mut stack.store(), 185_000);
    let running = tokio::spawn({
        let stack = stack.clone();
        async move { stack.run(S, 0).await }
    });
    let store = stack.store.clone();
    wait_until("the step waits", || {
        let status = store.lock().unwrap().sent("session::set-status");
        status
            .last()
            .is_some_and(|s| s["reason"] == "compacting context")
    })
    .await;
    {
        // The next one is answered at once; the first one stays held.
        let mut store = stack.store();
        store.hold = None;
        store.compact_reply["summary"] = json!("## Goal\n- the guided one");
    }
    let request = compact_request(MODEL, Some("keep the ticket ids"));
    harness::functions::compact::handle(&stack.deps, request)
        .await
        .unwrap();
    running.await.unwrap();
    // Its place is gone, so its answer has nowhere to go.
    assert!(!stack.has_one());
    stack.release();
    let store = stack.copy();
    let mut records = store.customs(S);
    records.retain(|(_, custom)| custom["custom_type"] == "compaction");
    assert_eq!(records.len(), 1, "{records:?}");
    let assemble = &store.sent("context::assemble")[0];
    assert_eq!(
        assemble["options"]["previous_summary"],
        "## Goal\n- the guided one"
    );
}

/// One that would not make enough room is not asked for again at every step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_that_makes_too_little_room_is_not_written_again_at_once() {
    let mut world = step_world();
    world.compact_reply["tokens_before"] = json!(5_000);
    let stack = Stack::ahead_of(world).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    turn_at(&mut stack.store(), 161_000);
    stack.run(S, 0).await;
    assert!(stack.store().custom(S, "compaction", None).is_none());
    stack.reply_at(165_000).await;
    assert!(!stack.has_one());
    assert_eq!(stack.compactions_of(), 1);
    // Tried again once the context grew by a tenth of the threshold.
    stack.reply_at(178_000).await;
    stack.summary_ready().await;
}

/// Turned off, nothing kept is used, `/compact` included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_is_not_used_once_the_setting_is_off() {
    let turned_off = async || {
        let stack = Stack::ahead_of(step_world()).await;
        stack.reply_at(140_000).await;
        stack.summary_ready().await;
        let off = WorkerConfig {
            compaction: Default::default(),
            ..(*stack.deps.cfg().await).clone()
        };
        *stack.deps.config.write().await = Arc::new(off);
        stack
    };
    let stack = turned_off().await;
    harness::functions::compact::handle(&stack.deps, compact_request(MODEL, None))
        .await
        .unwrap();
    assert_eq!(stack.compactions_of(), 2);

    let stack = turned_off().await;
    turn_at(&mut stack.store(), 161_000);
    stack.run(S, 0).await;
    assert!(!stack.deps.ahead.is_ready(S));
    assert!(stack.store().custom(S, "compaction", None).is_none());
}

/// The first message after a pause takes it as well, instead of waiting for
/// a new one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_returning_message_takes_the_summary_written_ahead() {
    let stack = Stack::ahead_of(returned_world()).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    {
        let mut store = stack.store();
        let mut turn = turn_record(&store, S);
        turn["status"] = json!("completed");
        store.put("harness_turn", S, turn);
        gone_cold(&mut store);
    }
    send_back(&stack, Some(true)).await;
    stack.run(S, 0).await;
    let store = stack.copy();
    assert_eq!(store.sent("context::compact").len(), 1);
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "return");
    assert_eq!(record["summary"], ok_compact()["summary"]);
}

/// A deleted conversation keeps nothing in memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_goes_with_its_conversation() {
    let stack = Stack::ahead_of(step_world()).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    let event = serde_json::from_value(json!({ "session_id": S })).unwrap();
    let _ = harness::functions::on_session_deleted::handle(&stack.deps, event).await;
    assert!(!stack.deps.ahead.is_ready(S));
}

/// A `/compact` that is running writes the newer summary: a step leaves the
/// one written ahead alone, and it is dropped with that record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_does_not_swap_while_a_compact_command_runs() {
    let stack = Arc::new(Stack::ahead_of(step_world()).await);
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    {
        let mut store = stack.store();
        store.hold = Some("context::compact");
        store.compact_reply["summary"] = json!("## Goal\n- the guided one");
        turn_at(&mut store, 161_000);
    }
    let command = tokio::spawn({
        let stack = stack.clone();
        async move {
            let request = compact_request(MODEL, Some("keep the ticket ids"));
            harness::functions::compact::handle(&stack.deps, request).await
        }
    });
    stack.held("context::compact").await;
    stack.run(S, 0).await;
    assert!(stack.store().custom(S, "compaction", None).is_none());
    stack.release();
    command.await.unwrap().unwrap();
    assert!(!stack.deps.ahead.is_ready(S));
    let record = stack.store().custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["summary"], "## Goal\n- the guided one");
}

/// What a summary keeps was changed after it was written: a new one is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_with_older_guidance_is_not_used() {
    let stack = Stack::ahead_of(ended_world(150_000, 12_000, 916_000)).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.autocompact.instructions = Some("keep the prices".into());
    *stack.deps.config.write().await = Arc::new(cfg);
    turn_at(&mut stack.store(), 162_000);
    stack.run(S, 3).await;
    stack.completions(1).await;
    let store = stack.copy();
    let sent = store.sent("context::compact");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["options"]["instructions"], "keep the prices");
}

/// The kept messages read as the model was sent them: the record has the
/// names of the files the summary took with it, as any other compaction's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_written_ahead_keeps_the_names_of_its_files() {
    let mut world = ended_world(150_000, 12_000, 916_000);
    world.messages.get_mut(S).unwrap()[0] = json!({ "entry_id": "u1", "message": {
        "role": "user", "timestamp": 1, "content": [
            { "type": "text", "text": "Read @attachment(id=\"a_1\")." },
            { "type": "file", "attachment_id": "a_1", "name": "plan.md",
              "mime": "text/markdown", "size": 1 },
        ] } });
    let stack = Stack::ahead_of(world).await;
    stack.reply_at(140_000).await;
    stack.summary_ready().await;
    turn_at(&mut stack.store(), 162_000);
    stack.run(S, 3).await;
    stack.completions(1).await;
    let store = stack.copy();
    let sent = store.sent("context::compact");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0]["messages"][0]["content"][0]["text"],
        "Read plan.md."
    );
    let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["tail_start_entry_id"], "u2");
    assert_eq!(
        record["file_names"],
        json!([{ "attachment_id": "a_1", "name": "plan.md" }])
    );
}

fn before_cache_ends(background: bool) -> harness::config::CompactionConfig {
    harness::config::CompactionConfig {
        idle: harness::config::IdleCompaction::BeforeCacheExpires,
        background,
    }
}

const QUIET_AT: u64 = 216_000;
const TWO_MINUTES: i64 = 120_000;

impl Stack {
    /// S's turn runs, and a reply left the context at `size`, cached for
    /// another `ends_in`; `goes_on`: the reply has a call.
    async fn replies(&self, size: u64, ends_in: i64, goes_on: bool) {
        let record: harness::types::turn::TurnRecord = {
            let mut store = self.store();
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            let mut snap = snapshot(S, size, 0, 916_000);
            snap["cache_expires_at_ms"] = json!(now.unwrap().as_millis() as i64 + ends_in);
            let turn = ended_turn(S, snap.clone());
            store.put("harness_context", S, snap);
            store.put("harness_turn", S, turn.clone());
            serde_json::from_value(turn).unwrap()
        };
        let last = self.store().messages[S].last().unwrap()["entry_id"].clone();
        let request = harness::compaction::ahead::StepRequest::new(
            json!({ "messages": [], "system_prompt": "the chat's own" }),
            last.as_str().map(str::to_string),
        );
        harness::compaction::ahead::after_reply(&self.deps, &record, goes_on, Some(request)).await;
    }

    /// That reply ends the turn.
    async fn goes_quiet(&self, size: u64, ends_in: i64) {
        self.replies(size, ends_in, false).await;
        self.run(S, 3).await;
        assert_eq!(turn_record(&self.store(), S)["status"], "completed");
    }

    /// Long enough for a summary that is due to be asked for.
    async fn a_moment(&self) {
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

/// A long conversation that goes quiet has its summary written two minutes
/// before its cache ends and stays as it is; who returns takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_is_written_before_the_cache_ends_and_used_on_return() {
    let stack = Stack::with_compaction(returned_world(), before_cache_ends(false)).await;
    stack.goes_quiet(QUIET_AT, TWO_MINUTES + 500).await;
    assert!(!stack.has_one(), "not before");
    stack.summary_ready().await;
    {
        let store = stack.store();
        // The end of the test's turn writes a notice of its own.
        let compacted = store.custom(S, "compaction", None);
        assert!(compacted.is_none(), "the conversation stays whole");
        assert!(store.custom(S, "notice", Some("compacting")).is_none());
        assert!(store.events_of(ON_COMPACTION_FN).is_empty());
        let sent = store.sent("context::compact");
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0]["options"]["chat_request"]["system_prompt"],
            "the chat's own"
        );
    }
    gone_cold(&mut stack.store());
    send_back(&stack, Some(true)).await;
    stack.run(S, 0).await;
    assert_eq!(stack.compactions_of(), 1);
    let record = stack.store().custom(S, "compaction", None).unwrap()["data"].clone();
    assert_eq!(record["trigger"], "return");
    assert_eq!(record["summary"], ok_compact()["summary"]);
}

/// The turn's end decides, not the last reply: one with a call (a question,
/// a description) can end it as well. A second one is written only once a
/// fifth of the conversation is new.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quiet_summary_follows_the_end_of_the_turn() {
    let stack = Stack::with_compaction(returned_world(), before_cache_ends(false)).await;
    stack.replies(QUIET_AT, TWO_MINUTES, true).await;
    stack.a_moment().await;
    assert_eq!(stack.compactions_of(), 0, "the turn still runs");
    stack.run(S, 3).await;
    stack.summary_ready().await;

    stack.goes_quiet(QUIET_AT + 20_000, TWO_MINUTES).await;
    stack.a_moment().await;
    assert_eq!(stack.compactions_of(), 1, "it still does");
    stack.goes_quiet(QUIET_AT + 80_000, TWO_MINUTES).await;
    wait_until("a newer one is written", || stack.compactions_of() == 2).await;
}

/// Not when somebody went on, for a turn that was stopped, with the cache
/// gone, the setting changed or the conversation deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_is_written_for_a_conversation_that_is_not_quiet() {
    for case in ["next", "running", "stopped", "ended", "off", "deleted"] {
        let stack = Stack::with_compaction(returned_world(), before_cache_ends(false)).await;
        let ends_in = if case == "ended" {
            -1
        } else {
            TWO_MINUTES + 500
        };
        stack.goes_quiet(QUIET_AT, ends_in).await;
        let turn = |key: &str, value: &str| {
            let mut store = stack.store();
            let mut turn = turn_record(&store, S);
            turn[key] = json!(value);
            store.put("harness_turn", S, turn);
        };
        match case {
            "next" => turn("turn_id", "t-next"),
            "running" => turn("status", "running"),
            "stopped" => turn("status", "cancelled"),
            "off" => {
                let mut cfg = (*stack.deps.cfg().await).clone();
                cfg.compaction = Default::default();
                *stack.deps.config.write().await = Arc::new(cfg);
            }
            "deleted" => {
                let event = serde_json::from_value(json!({ "session_id": S })).unwrap();
                let _ = harness::functions::on_session_deleted::handle(&stack.deps, event).await;
            }
            _ => {}
        }
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert_eq!(stack.compactions_of(), 0, "{case}");
        assert!(!stack.has_one(), "{case}");
    }
}

/// A failed one leaves nothing behind that holds the next one back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_quiet_summary_is_tried_again_the_next_time() {
    let mut world = returned_world();
    world.compact_reply = json!({ "status": "overflow" });
    let stack = Stack::with_compaction(world, before_cache_ends(false)).await;
    stack.goes_quiet(QUIET_AT, TWO_MINUTES).await;
    wait_until("the first one is asked for", || stack.compactions_of() == 1).await;
    stack.a_moment().await;
    stack.store().compact_reply = ok_compact();
    stack.goes_quiet(QUIET_AT, TWO_MINUTES).await;
    stack.summary_ready().await;
}

/// Written long ago, it is not swapped in near the limit, and with the
/// background setting a newer one takes its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quiet_summary_from_long_ago_is_not_used_near_the_limit() {
    let mut world = step_world();
    world.sessions = returned_world().sessions;
    let stack = Stack::with_compaction(world, before_cache_ends(false)).await;
    stack.goes_quiet(QUIET_AT, TWO_MINUTES).await;
    stack.summary_ready().await;
    {
        let mut store = stack.store();
        let step = step_world().get("harness_turn", S);
        turn_at(&mut store, 300_000);
        let mut turn = turn_record(&store, S);
        for key in ["turn_id", "step", "turn_count", "status"] {
            turn[key] = step[key].clone();
        }
        store.put("harness_turn", S, turn);
    }
    stack.run(S, 0).await;
    assert!(stack.store().custom(S, "compaction", None).is_none());

    let both = Stack::with_compaction(returned_world(), before_cache_ends(true)).await;
    both.goes_quiet(QUIET_AT, TWO_MINUTES).await;
    both.summary_ready().await;
    both.replies(800_000, 10 * TWO_MINUTES, true).await;
    wait_until("a newer one is written", || both.compactions_of() == 2).await;
}

/// A schedule that sends to a long conversation after its cache ended compacts
/// it first: nobody is there to be asked. Any other notification, a short
/// pause, a known cache and `never` leave it whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schedule_compacts_a_conversation_that_went_cold() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.unwrap().as_millis() as i64;
    let hour = 60 * 60_000;
    // (case, by a schedule, last request, end of its cache, setting, compacts)
    use harness::config::IdleCompaction::{Never, OnReturn};
    for (case, scheduled, asked, ends, idle, compacts) in [
        ("cold", true, now - hour, Some(now - 1), OnReturn, true),
        (
            "not a schedule",
            false,
            now - hour,
            Some(now - 1),
            OnReturn,
            false,
        ),
        (
            "a short pause",
            true,
            now - hour / 2,
            Some(now - 1),
            OnReturn,
            false,
        ),
        (
            "still cached",
            true,
            now - hour,
            Some(now + hour),
            OnReturn,
            false,
        ),
        ("nobody knows", true, now - hour, None, OnReturn, false),
        ("never", true, now - hour, Some(now - 1), Never, false),
    ] {
        let mut world = returned_world();
        let mut snap = snapshot(S, 216_000, 0, 916_000);
        snap["timestamp"] = json!(asked);
        snap["cache_expires_at_ms"] = json!(ends);
        world.put("harness_context", S, snap);
        let stack = Stack::new(world, projects(), global(None)).await;
        let mut cfg = (*stack.deps.cfg().await).clone();
        cfg.compaction.idle = idle;
        *stack.deps.config.write().await = Arc::new(cfg);
        let text = harness::types::message::AgentMessage::user_text("The daily report is due.");
        let origin = json!({ "notification": true, "binding": "b-1" });
        let (id, origin) = (Some("fire-1"), Some(&origin));
        let sent = if scheduled {
            send::inject_scheduled(&stack.deps, S, text, id, origin).await
        } else {
            send::inject(&stack.deps, S, text, id, origin).await
        };
        sent.unwrap();
        stack.run(S, 0).await;
        let store = stack.copy();
        assert_eq!(
            store.sent("context::compact").len(),
            usize::from(compacts),
            "{case}"
        );
        let assemble = &store.sent("context::assemble")[0];
        let summary = assemble["options"].get("previous_summary");
        assert_eq!(summary.is_some(), compacts, "{case}");
        let last = assemble["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(
            last["content"][0]["text"], "The daily report is due.",
            "{case}"
        );
    }
}

/// A send that says nobody is there to be asked, as a saved schedule's does.
/// Its own answer to `compact_first` wins, and a turn that ended before its
/// first step passes its mark on to nobody.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unattended_send_compacts_a_cold_conversation_first() {
    for (options, compacts) in [
        (json!({ "unattended": true }), true),
        (json!({ "unattended": true, "compact_first": false }), false),
        (json!({}), false),
    ] {
        let mut world = returned_world();
        let mut snap = snapshot(S, 216_000, 0, 916_000);
        snap["cache_expires_at_ms"] = json!(2_000);
        world.put("harness_context", S, snap);
        let stack = Stack::new(world, projects(), global(None)).await;
        send_with(&stack, options.clone()).await;
        stack.run(S, 0).await;
        let asked = stack.store().sent("context::compact").len();
        assert_eq!(asked, usize::from(compacts), "{options}");
    }
    // A script's word on it doesn't count: an agent may have written it.
    let script = iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "inv".into(),
        caller: Some(iii_sdk::protocol::Caller {
            worker_name: Some("code-runner".into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    };
    let mut world = returned_world();
    let mut snap = snapshot(S, 216_000, 0, 916_000);
    snap["cache_expires_at_ms"] = json!(2_000);
    world.put("harness_context", S, snap);
    let stack = Stack::new(world, projects(), global(None)).await;
    let options = json!({ "unattended": true });
    iii_sdk::scope(script, send_with(&stack, options)).await;
    stack.run(S, 0).await;
    assert!(stack.store().sent("context::compact").is_empty());

    let mut world = returned_world();
    let mut turn = turn_record(&world, S);
    turn["options"]["metadata"] = json!({ "compact_first": true });
    world.put("harness_turn", S, turn);
    let stack = Stack::new(world, projects(), global(None)).await;
    harness::functions::send::inject(
        &stack.deps,
        S,
        harness::types::message::AgentMessage::user_text("A report."),
        Some("report-1"),
        Some(&json!({ "notification": true, "binding": "b-1" })),
    )
    .await
    .unwrap();
    stack.run(S, 0).await;
    assert!(stack.store().sent("context::compact").is_empty());
}

/// After a schedule's turn the summary is written with the default setting
/// too, when the next run comes too late for the cache; that run then takes
/// it. Not after a person's turn, for a run that is still cached, with no run
/// to come, or with `never`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_schedules_turn_leaves_a_summary_for_its_next_run() {
    use harness::config::IdleCompaction::{Never, OnReturn};
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = now.unwrap().as_millis() as i64;
    let hour = 60 * 60_000;
    for (case, scheduled, next_at, idle, written) in [
        ("the next day", true, Some(now + 24 * hour), OnReturn, true),
        ("a person", false, Some(now + 24 * hour), OnReturn, false),
        (
            "within the hour",
            true,
            Some(now + hour / 2),
            OnReturn,
            false,
        ),
        ("the last run", true, None, OnReturn, false),
        ("never", true, Some(now + 24 * hour), Never, false),
    ] {
        let compaction = harness::config::CompactionConfig {
            idle,
            background: false,
        };
        let stack = Stack::with_compaction(returned_world(), compaction).await;
        stack.store().schedules = json!({ "schedules": [{
            "enabled": true, "next_at": next_at,
            "target": { "agent": { "chat": S } }, "owner": { "kind": "person" },
        }] });
        if scheduled {
            stack.deps.before_expiry.note_scheduled(S, TURN);
        }
        stack.goes_quiet(QUIET_AT, TWO_MINUTES).await;
        if !written {
            stack.a_moment().await;
            assert!(!stack.has_one(), "{case}");
            assert_eq!(stack.compactions_of(), 0, "{case}");
            continue;
        }
        stack.summary_ready().await;
        assert!(stack.store().custom(S, "compaction", None).is_none());
        let mut cold = snapshot(S, 216_000, 0, 916_000);
        cold["cache_expires_at_ms"] = json!(2_000);
        stack.store().put("harness_context", S, cold);
        harness::functions::send::inject_scheduled(
            &stack.deps,
            S,
            harness::types::message::AgentMessage::user_text("The daily report is due."),
            Some("fire-2"),
            Some(&json!({ "notification": true, "binding": "b-1" })),
        )
        .await
        .unwrap();
        let next = turn_record(&stack.store(), S)["turn_id"].clone();
        let noted = &stack.deps.before_expiry;
        assert!(noted.by_a_schedule(S, next.as_str().unwrap()), "its turn");
        stack.run(S, 0).await;
        assert_eq!(stack.compactions_of(), 1, "the summary was there");
        let store = stack.copy();
        let record = store.custom(S, "compaction", None).unwrap()["data"].clone();
        assert_eq!(record["trigger"], "return");
        assert_eq!(record["summary"], ok_compact()["summary"]);
    }
}

/// Whoever writes into the turn a schedule started takes part in it: it is no
/// longer the schedule's alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_into_a_schedules_turn_makes_it_a_persons_too() {
    for (options, stays) in [(json!({}), false), (json!({ "unattended": true }), true)] {
        let stack = Stack::new(step_world(), projects(), global(None)).await;
        let noted = &stack.deps.before_expiry;
        noted.note_scheduled(S, TURN);
        send_with(&stack, options.clone()).await;
        assert_eq!(noted.by_a_schedule(S, TURN), stays, "{options}");
    }
}

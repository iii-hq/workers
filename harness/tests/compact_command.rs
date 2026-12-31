//! `/compact` through `harness::send` and `harness::compact`, end to end over
//! an isolated engine with stub session-manager / state / context-manager
//! workers and a `harness::on-compaction` subscriber standing in for a second
//! device. No model runs. Skips when no `iii` engine binary is available.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::config::WorkerConfig;
use harness::configuration::ConfigCell;
use harness::deps::Deps;
use harness::discovery;
use harness::events::TurnEvents;
use harness::functions::compact::{self, CompactRequest};
use harness::functions::send::{self, EditQueuedRequest, MessageInput, SendRequest};
use harness::functions::send_queued;
use harness::functions::status::{self, StatusRequest};
use harness::hooks::HookRegistry;
use harness::skills;
use iii_sdk::protocol::CallRequest;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    Capture, IIIClient, InitOptions, ObserverOptions, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, RwLock};

const SESSION: &str = "s-parent";

struct Engine {
    url: String,
    child: std::process::Child,
    _dir: tempfile::TempDir,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn worker_options(name: &str) -> InitOptions {
    InitOptions {
        metadata: Some(WorkerMetadata {
            name: format!("harness-compact-test-{name}-{}", std::process::id()),
            ..WorkerMetadata::default()
        }),
        ..InitOptions::default()
    }
}

async fn isolated_engine() -> Option<Engine> {
    let binary = std::env::var_os("III_ENGINE_BIN")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::process::Command::new("iii")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .ok()
                .filter(|status| status.success())
                .map(|_| std::path::PathBuf::from("iii"))
        })?;
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .ok()?
        .local_addr()
        .ok()?
        .port();
    let dir = tempfile::tempdir().ok()?;
    let config = dir.path().join("config.yaml");
    std::fs::write(
        &config,
        format!("workers:\n  - name: iii-worker-manager\n    config:\n      port: {port}\n"),
    )
    .ok()?;
    let mut child = std::process::Command::new(binary)
        .arg("--no-update-check")
        .arg("--config")
        .arg(&config)
        .current_dir(dir.path())
        // The engine writes an `iii ps` marker under $HOME/.iii/run.
        .env("HOME", dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    let url = format!("ws://127.0.0.1:{port}");
    let probe = register_worker(&url, worker_options("probe"));
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if probe
            .call(CallRequest {
                function_id: "engine::workers::list".into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(500),
            })
            .await
            .is_ok()
        {
            probe.shutdown();
            return Some(Engine {
                url,
                child,
                _dir: dir,
            });
        }
        if Instant::now() >= deadline {
            probe.shutdown();
            let _ = child.kill();
            let _ = child.wait();
            if std::env::var_os("III_ENGINE_BIN").is_some() {
                let mut stderr = String::new();
                if let Some(mut pipe) = child.stderr.take() {
                    let _ = pipe.read_to_string(&mut stderr);
                }
                panic!("iii engine did not become ready: {stderr}");
            }
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the stub workers serve and what they were asked.
#[derive(Default)]
struct World {
    transcript: Vec<Value>,
    /// `session::append` payloads, in order.
    appended: Vec<Value>,
    statuses: Vec<(String, Option<String>)>,
    /// `state::*` store, keyed `<scope>/<key>`.
    state: BTreeMap<String, Value>,
    compact_requests: Vec<Value>,
    compact_reply: Value,
    /// `harness::on-compaction` events the subscriber received.
    events: Vec<Value>,
}

type Shared = Arc<Mutex<World>>;

/// The transcript as `session::messages` serves it: the seeded entries and
/// every custom entry appended since.
fn served_messages(world: &World) -> Value {
    let mut messages = world.transcript.clone();
    for payload in &world.appended {
        messages.push(json!({
            "entry_id": payload["entry_id"],
            "custom": payload["custom"],
        }));
    }
    json!({ "messages": messages, "next_cursor": null })
}

fn entry(id: &str, message: Value) -> Value {
    json!({ "entry_id": id, "message": message })
}

fn user(id: &str, text: &str) -> Value {
    entry(
        id,
        json!({ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 }),
    )
}

fn reply(id: &str, text: &str) -> Value {
    entry(
        id,
        json!({
            "role": "assistant", "content": [{ "type": "text", "text": text }],
            "stop_reason": "end", "model": "claude-x", "provider": "anthropic", "timestamp": 2
        }),
    )
}

fn call(id: &str, call_id: &str) -> Value {
    entry(
        id,
        json!({
            "role": "assistant",
            "content": [{ "type": "function_call", "id": call_id, "function_id": "harness::spawn", "arguments": {} }],
            "stop_reason": "function_call", "model": "claude-x", "provider": "anthropic", "timestamp": 3
        }),
    )
}

fn turn_record(turn_id: &str, status: &str) -> Value {
    json!({
        "turn_id": turn_id, "session_id": SESSION, "status": status, "step": 3,
        "turn_count": 3, "depth": 0,
        "options": { "model": "claude-x", "provider": "anthropic", "max_turns": 16 },
        "created_at": 1, "updated_at": 1
    })
}

fn snapshot() -> Value {
    json!({
        "session_id": SESSION, "turn_id": "t-done", "step": 3, "model": "claude-x",
        "provider": "anthropic", "estimator": "heuristic",
        "usable": 800_000, "effective_max_output_tokens": 64_000,
        "total": 480_000, "free": 320_000,
        "categories": {
            "system_prompt": 12_000, "skills": 0, "tools": 4_000,
            "messages": { "user": 60_000, "assistant": 104_000, "function_result": 300_000, "custom": 0 },
            "overhead": 0, "hook_guidance": 0
        },
        "compacted": false,
        "usage": { "input": 480_000, "output": 900 },
        "timestamp": 1_000
    })
}

struct Stack {
    deps: Deps,
    world: Shared,
    /// Holds `context::compact` until notified, when set.
    gate: Arc<Mutex<Option<Arc<Notify>>>>,
    _workers: Vec<Arc<IIIClient>>,
    _engine: Engine,
}

impl Stack {
    async fn new(world: World) -> Option<Self> {
        let engine = isolated_engine().await?;
        let world: Shared = Arc::new(Mutex::new(world));
        let gate: Arc<Mutex<Option<Arc<Notify>>>> = Arc::default();
        let stubs = register_worker(&engine.url, worker_options("stubs"));

        let w = world.clone();
        stubs.register_function(
            "session::get",
            RegisterFunction::new_async(move |payload: Value| {
                let _ = &w;
                async move {
                    Ok::<_, iii_sdk::Error>(json!({
                        "meta": { "session_id": payload["session_id"], "status": "done", "metadata": {} }
                    }))
                }
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "session::messages",
            RegisterFunction::new_async(move |_: Value| {
                let w = w.clone();
                async move { Ok::<_, iii_sdk::Error>(served_messages(&w.lock().unwrap())) }
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "session::append",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let entry_id = payload["entry_id"].clone();
                    w.lock().unwrap().appended.push(payload);
                    Ok::<_, iii_sdk::Error>(json!({ "entry_id": entry_id }))
                }
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "session::get-message",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let world = w.lock().unwrap();
                    let found = world
                        .appended
                        .iter()
                        .find(|p| p["entry_id"] == payload["entry_id"])
                        .map(|p| {
                            json!({ "entry": { "kind": "custom", "id": p["entry_id"],
                                               "custom": p["custom"] } })
                        });
                    Ok::<_, iii_sdk::Error>(found.unwrap_or(Value::Null))
                }
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "session::set-status",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.lock().unwrap().statuses.push((
                        payload["status"].as_str().unwrap_or_default().to_string(),
                        payload["reason"].as_str().map(str::to_string),
                    ));
                    Ok::<_, iii_sdk::Error>(json!({}))
                }
            }),
        );
        for function_id in ["state::get", "harness::state::get"] {
            let w = world.clone();
            stubs.register_function(
                function_id,
                RegisterFunction::new_async(move |payload: Value| {
                    let w = w.clone();
                    async move {
                        let key = format!(
                            "{}/{}",
                            payload["scope"].as_str().unwrap_or_default(),
                            payload["key"].as_str().unwrap_or_default()
                        );
                        Ok::<_, iii_sdk::Error>(
                            w.lock()
                                .unwrap()
                                .state
                                .get(&key)
                                .cloned()
                                .unwrap_or(Value::Null),
                        )
                    }
                }),
            );
        }
        let w = world.clone();
        stubs.register_function(
            "state::set",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let key = format!(
                        "{}/{}",
                        payload["scope"].as_str().unwrap_or_default(),
                        payload["key"].as_str().unwrap_or_default()
                    );
                    w.lock()
                        .unwrap()
                        .state
                        .insert(key, payload["value"].clone());
                    Ok::<_, iii_sdk::Error>(json!({}))
                }
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "harness::state::compare-and-set",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let key = format!(
                        "{}/{}",
                        payload["scope"].as_str().unwrap(),
                        payload["key"].as_str().unwrap()
                    );
                    let mut world = w.lock().unwrap();
                    let current = world.state.get(&key).cloned().unwrap_or(Value::Null);
                    let swapped = current == payload["expected"];
                    if swapped {
                        world.state.insert(key, payload["value"].clone());
                    }
                    Ok::<_, iii_sdk::Error>(json!({"swapped":swapped, "current":current}))
                }
            }),
        );
        for function_id in ["state::list", "harness::state::list"] {
            let w = world.clone();
            stubs.register_function(
                function_id,
                RegisterFunction::new_async(move |payload: Value| {
                    let w = w.clone();
                    async move {
                        // Only the queue has rows here.
                        let queue = payload["scope"] == "harness_queue";
                        let world = w.lock().unwrap();
                        let rows = world.state.iter();
                        let rows =
                            rows.filter(|(key, _)| queue && key.starts_with("harness_queue/"));
                        let rows: Vec<&Value> = rows.map(|(_, row)| row).collect();
                        Ok::<_, iii_sdk::Error>(json!(rows))
                    }
                }),
            );
        }
        let w = world.clone();
        stubs.register_function(
            "state::delete",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    let scope = payload["scope"].as_str().unwrap_or_default();
                    let key = payload["key"].as_str().unwrap_or_default();
                    w.lock().unwrap().state.remove(&format!("{scope}/{key}"));
                    Ok::<_, iii_sdk::Error>(json!({}))
                }
            }),
        );
        let (w, g) = (world.clone(), gate.clone());
        stubs.register_function(
            "context::compact",
            RegisterFunction::new_async(move |payload: Value| {
                let (w, g) = (w.clone(), g.clone());
                async move {
                    let wait = g.lock().unwrap().clone();
                    if let Some(gate) = wait {
                        gate.notified().await;
                    }
                    let mut world = w.lock().unwrap();
                    world.compact_requests.push(payload);
                    Ok::<_, iii_sdk::Error>(world.compact_reply.clone())
                }
            }),
        );
        stubs.register_function(
            "context::count-tokens",
            RegisterFunction::new_async(|payload: Value| async move {
                let messages = payload["messages"].as_array().map_or(0, Vec::len) as u64;
                Ok::<_, iii_sdk::Error>(json!({
                    "tokens": 1_000 + messages * 100,
                    "by_role": { "user": messages * 40, "assistant": messages * 60, "function_result": 0, "custom": 0 }
                }))
            }),
        );
        let w = world.clone();
        stubs.register_function(
            "test::compaction-events",
            RegisterFunction::new_async(move |payload: Value| {
                let w = w.clone();
                async move {
                    w.lock().unwrap().events.push(payload["output"].clone());
                    Ok::<_, iii_sdk::Error>(json!({}))
                }
            }),
        );
        stubs
            .wait_until_registered(Duration::from_secs(5))
            .await
            .expect("stubs registered");

        let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
        iii.wait_until_registered(Duration::from_secs(5))
            .await
            .expect("harness registered");
        let config: ConfigCell = Arc::new(RwLock::new(Arc::new(WorkerConfig::default())));
        let deps = Deps::new(
            iii.clone(),
            config,
            discovery::new_cell(),
            skills::new_cell(),
            TurnEvents::register(&iii),
            HookRegistry::register(&iii),
        );
        // Another device watching the session. One activation at a time: the
        // engine then runs the observer's deliveries in arrival order, so the
        // device hears `started` before `completed`.
        let listener = register_worker(&engine.url, worker_options("listener"));
        let observer = listener.observe_with(
            Source::function(harness::events::ON_COMPACTION_FN)
                .filters(json!({ "input.session_id": { "$eq": SESSION } }))
                .capture([Capture::Output]),
            "test::compaction-events",
            ObserverOptions::default().max_in_flight(1),
        );
        tokio::time::timeout(Duration::from_secs(5), observer.ready())
            .await
            .expect("the compaction observer activates in time")
            .expect("the compaction observer is accepted");
        Some(Self {
            deps,
            world,
            gate,
            _workers: vec![Arc::new(stubs), Arc::new(listener), iii],
            _engine: engine,
        })
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    async fn send(&self, text: &str, key: &str) -> send::SendResponse {
        self.send_with(text, key, None).await
    }

    async fn send_with(
        &self,
        text: &str,
        key: &str,
        options: Option<send::SendOptions>,
    ) -> send::SendResponse {
        send::handle(
            &self.deps,
            SendRequest {
                session_id: Some(SESSION.into()),
                message: MessageInput::Text(text.into()),
                model: Some("claude-x".into()),
                provider: Some("anthropic".into()),
                idempotency_key: Some(key.into()),
                session: None,
                options,
                harness: None,
            },
        )
        .await
        .expect("send accepted")
    }

    /// Wait until the subscriber heard `count` completion events.
    async fn completions(&self, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let done: Vec<Value> = self
                .world()
                .events
                .iter()
                .filter(|e| e["phase"] == "completed")
                .cloned()
                .collect();
            if done.len() >= count {
                return done;
            }
            assert!(
                Instant::now() < deadline,
                "compaction never completed: {:?}",
                self.world().events
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

fn idle_world(compact_reply: Value) -> World {
    World {
        transcript: vec![
            user("u1", "Coordinate the observe spec with sub-agents."),
            reply("a1", "Spawned the executors."),
            user("n1", "[notification] obs04-kan6-exec-e5b1: done"),
            reply("a2", "Reviewer next."),
            user("n2", "[notification] obs04-kan6-review-a9d3: done"),
            reply("a3", "Round 2 queued."),
        ],
        state: BTreeMap::from([
            (
                format!("harness_turn/{SESSION}"),
                turn_record("t-done", "completed"),
            ),
            (format!("harness_context/{SESSION}"), snapshot()),
        ]),
        compact_reply,
        ..World::default()
    }
}

fn ok_reply(tail_start_index: Option<usize>) -> Value {
    json!({
        "status": "ok", "summary": "## Goal\n- observe spec", "tail_start_index": tail_start_index,
        "tokens_before": 471_486, "tokens_after": 9_000, "used_prior_summary": false
    })
}

fn custom_of<'a>(world: &'a World, entry_id: &str) -> &'a Value {
    &world
        .appended
        .iter()
        .find(|payload| payload["entry_id"] == entry_id)
        .unwrap_or_else(|| panic!("no entry {entry_id}: {:?}", world.appended))["custom"]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compact_send_compacts_on_the_server_and_every_client_hears_about_it() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };

    let sent = stack.send("/compact keep the ticket ids", "msg-1").await;
    let started = sent.compaction.clone().expect("a compaction, not a turn");
    assert_eq!(started.entry_id, "e_idem_msg-1");
    assert_eq!(sent.turn_id, "t-done", "no turn started");
    assert!(sent.queued.is_none() && sent.merged.is_none());

    let done = stack.completions(1).await;
    let total = {
        let world = stack.world();

        // The model never saw `/compact`: only custom rows were written.
        assert!(world.appended.iter().all(|p| p.get("message").is_none()));
        // The sender's optimistic row reconciles into the command row; the
        // start notice has its own id.
        assert_eq!(custom_of(&world, "e_idem_msg-1")["custom_type"], "command");
        let started_entry = format!("e_{}_started", started.compaction_id);
        let notice = custom_of(&world, &started_entry);
        assert_eq!(notice["custom_type"], "notice");
        assert_eq!(notice["data"]["message"], "compacting the conversation…");

        // Router-resolved limits, the session lease, the user's guidance and the
        // window the next turn would assemble.
        let request = &world.compact_requests[0];
        assert_eq!(
            request["model"],
            json!({ "id": "claude-x", "provider": "anthropic" })
        );
        assert_eq!(request["options"]["lease_key"], SESSION);
        assert_eq!(request["options"]["instructions"], "keep the ticket ids");
        assert_eq!(request["messages"].as_array().unwrap().len(), 6);

        let outcome_entry = format!("e_{}_outcome", started.compaction_id);
        let record = custom_of(&world, &outcome_entry);
        assert_eq!(record["custom_type"], "compaction");
        assert_eq!(record["data"]["tail_start_entry_id"], "n2");
        assert_eq!(record["data"]["summary"], "## Goal\n- observe spec");
        assert_eq!(record["data"]["tokens_before"], 471_486);

        // Every device: working while it ran, back to done after.
        assert_eq!(
            world.statuses,
            vec![
                (
                    "working".to_string(),
                    Some("compacting context".to_string())
                ),
                ("done".to_string(), None),
            ]
        );
        let phases: Vec<&Value> = world.events.iter().map(|e| &e["phase"]).collect();
        assert_eq!(phases, ["started", "completed"]);
        assert_eq!(done[0]["status"], "ok");
        let message = done[0]["message"].as_str().unwrap();
        assert!(message.starts_with("Compacted · 481k → "), "{message}");
        assert_eq!(done[0]["entry_ids"], json!([started_entry, outcome_entry]));

        // The context chip's snapshot now describes the compacted window.
        let written = world.state[&format!("harness_context/{SESSION}")].clone();
        assert_eq!(written["compacted"], true);
        assert!(written.get("usage").is_none());
        let total = written["total"].as_u64().unwrap();
        assert!(
            total < 480_000,
            "snapshot still shows the old window: {total}"
        );
        total
    };

    let status = status::handle(
        &stack.deps,
        StatusRequest {
            session_id: SESSION.into(),
            verbose: true,
        },
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        status.context.map(|c| c.total),
        Some(total),
        "harness::status reads the newer snapshot"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_repeated_compact_send_is_deduplicated() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    stack.send("/compact", "msg-dup").await;
    stack.completions(1).await;
    let again = stack.send("/compact", "msg-dup").await;
    assert_eq!(again.deduplicated, Some(true));
    assert!(again.compaction.is_none());
    for (session, key, expected) in [
        ("different-session", "msg-dup", "another session"),
        (SESSION, "ask:s/q", "reserved"),
        (SESSION, "ask-expiry:s/q", "reserved"),
    ] {
        let req = serde_json::from_value(
            json!({"session_id":session, "message":"/compact", "idempotency_key":key}),
        )
        .unwrap();
        let error = send::handle(&stack.deps, req).await.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stack.world().compact_requests.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failures_reach_every_client_as_a_notice_and_an_event() {
    for (reply, status, message) in [
        (
            json!({ "status": "overflow" }),
            "failed",
            "compaction failed — the summariser could not produce a summary with claude-x; try again, or switch to a model with a larger context window",
        ),
        (
            json!({ "status": "empty" }),
            "empty",
            "nothing to compact yet — the conversation still fits word for word.",
        ),
        (
            json!({ "status": "busy" }),
            "busy",
            "compaction skipped — another compaction of this conversation is in progress; try /compact again when it finishes.",
        ),
    ] {
        let Some(stack) = Stack::new(idle_world(reply)).await else {
            eprintln!("skipping: iii engine is unavailable");
            return;
        };
        let outcome = compact::handle(
            &stack.deps,
            CompactRequest {
                session_id: SESSION.into(),
                model: None,
                provider: None,
                instructions: None,
                force: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(serde_json::to_value(outcome.status).unwrap(), status);
        assert_eq!(outcome.message, message);
        let done = stack.completions(1).await;
        let world = stack.world();
        // Started under its own id (no sender row), ended with a notice.
        let started = format!("e_{}_started", outcome.compaction_id);
        let ended = format!("e_{}_outcome", outcome.compaction_id);
        assert_eq!(outcome.entry_ids, vec![started.clone(), ended.clone()]);
        assert_eq!(
            custom_of(&world, &started)["data"]["message"],
            "compacting the conversation…"
        );
        let notice = custom_of(&world, &ended);
        assert_eq!(notice["custom_type"], "notice");
        assert_eq!(notice["data"]["message"], message);
        // chat-ux W1.3: every outcome notice says how large the context was.
        assert_eq!(notice["data"]["context_before"], 480_900);
        assert_eq!(notice["data"]["trigger"], "command");
        assert!(notice["data"].get("context_after").is_none());
        assert_eq!(done[0]["status"], status);
        // The session's last turn model writes the summary.
        assert_eq!(world.compact_requests[0]["model"]["id"], "claude-x");
        assert!(
            !world
                .appended
                .iter()
                .any(|p| p["custom"]["custom_type"] == "compaction")
        );
        // A waiting caller shows its own progress: the status line is untouched.
        assert!(world.statuses.is_empty(), "{:?}", world.statuses);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_turns_pending_call_stays_verbatim_and_keeps_its_status_line() {
    let mut world = idle_world(ok_reply(None));
    world.transcript.push(call("e_t-live_0_assistant", "c9"));
    world.state.insert(
        format!("harness_turn/{SESSION}"),
        turn_record("t-live", "awaiting_functions"),
    );
    let Some(stack) = Stack::new(world).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    // It waits for the turn to end, unless the person sends it now.
    let sent = stack.send("/compact", "msg-live").await;
    assert_eq!(sent.queued, Some(true));
    assert!(sent.compaction.is_none());
    assert!(stack.world().compact_requests.is_empty());
    let now = serde_json::from_value(json!({
        "session_id": SESSION, "entry_id": "e_idem_msg-live",
    }));
    send_queued::handle(&stack.deps, now.unwrap())
        .await
        .unwrap();
    let done = stack.completions(1).await;
    let compaction_id = done[0]["compaction_id"].as_str().unwrap();
    let world = stack.world();
    // The unanswered call is not sent to the summariser…
    assert_eq!(
        world.compact_requests[0]["messages"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    // …and opens the verbatim tail, so its result lands next to it.
    let record = custom_of(&world, &format!("e_{compaction_id}_outcome"));
    assert_eq!(
        record["data"]["tail_start_entry_id"],
        "e_t-live_0_assistant"
    );
    // The live turn owns the status line.
    assert!(world.statuses.is_empty(), "{:?}", world.statuses);
}

/// A second `/compact` while one runs starts nothing, so it writes no
/// command row: its `busy` answer goes under the command's id, where the
/// sender's optimistic row becomes that notice. Nothing is overwritten.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_outcome_does_not_overwrite_the_row() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let gate = Arc::new(Notify::new());
    *stack.gate.lock().unwrap() = Some(gate.clone());
    stack.send("/compact", "msg-a").await;
    // The first is now inside the summariser.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !stack.world().events.iter().any(|e| e["phase"] == "started") {
        assert!(Instant::now() < deadline, "first compaction never started");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let second = stack.send("/compact", "msg-b").await.compaction.unwrap();
    assert_eq!(second.entry_id, "e_idem_msg-b");
    let first_done = stack.completions(1).await;
    assert_eq!(first_done[0]["status"], "busy");
    {
        let world = stack.world();
        let rows: Vec<&Value> = world
            .appended
            .iter()
            .filter(|p| p["entry_id"] == "e_idem_msg-b")
            .collect();
        assert_eq!(
            rows.len(),
            1,
            "one row under the command's id: the busy answer"
        );
        assert_eq!(rows[0]["custom"]["custom_type"], "notice");
        assert_eq!(rows[0]["custom"]["data"]["reason"], "compaction_busy");
        assert_eq!(
            rows[0]["custom"]["data"]["message"],
            "compaction skipped — this conversation is already being compacted; its result will appear here."
        );
        assert_eq!(rows[0]["custom"]["data"]["context_before"], 480_900);
        let commands = world
            .appended
            .iter()
            .filter(|p| p["custom"]["custom_type"] == "command")
            .count();
        assert_eq!(
            commands, 1,
            "only the compaction that started has a command row"
        );
        assert_eq!(first_done[0]["entry_ids"], json!(["e_idem_msg-b"]));
    }
    *stack.gate.lock().unwrap() = None;
    gate.notify_one();
    let all = stack.completions(2).await;
    assert_eq!(all[1]["status"], "ok");
    assert_eq!(stack.world().compact_requests.len(), 1);
}

/// chat-ux review: a retry whose first send wrote its command row but not
/// its idempotency record is the same command: answered as a duplicate, no
/// second compaction, no second row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_compact_whose_record_was_lost_is_a_duplicate() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let first = stack.send("/compact", "msg-lost").await;
    assert!(first.compaction.is_some());
    stack.completions(1).await;
    // The idempotency record never landed.
    let removed = stack
        .world()
        .state
        .remove("harness_idem/msg-lost")
        .is_some();
    assert!(removed, "the first send wrote its record");
    let again = stack.send("/compact", "msg-lost").await;
    assert_eq!(again.deduplicated, Some(true));
    assert!(again.compaction.is_none());
    assert_eq!(again.turn_id, first.turn_id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let world = stack.world();
    assert_eq!(world.compact_requests.len(), 1, "no second compaction");
    let rows = world
        .appended
        .iter()
        .filter(|p| p["entry_id"] == "e_idem_msg-lost")
        .count();
    assert_eq!(rows, 1);
    assert!(
        world.state.contains_key("harness_idem/msg-lost"),
        "the record is written again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_that_left_the_queue_is_not_edited_into_the_command() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let edited = send::edit_queued(
        &stack.deps,
        EditQueuedRequest {
            session_id: SESSION.into(),
            entry_id: "e_idem_queued".into(),
            message: MessageInput::Text("/compact keep the ids".into()),
        },
    )
    .await
    .unwrap();
    assert!(!edited.updated);
    assert!(stack.world().compact_requests.is_empty());
}

/// chat-ux W1.3: the person's `/compact` stays as a `command` row under the
/// sender's id, with what they typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compact_command_keeps_the_user_row() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let sent = stack
        .send("/compact keep the retry decisions", "msg-row")
        .await;
    let started = sent.compaction.expect("a compaction");
    assert_eq!(started.entry_id, "e_idem_msg-row");
    stack.completions(1).await;
    let world = stack.world();
    let row = &world.appended[0];
    assert_eq!(
        row["entry_id"], "e_idem_msg-row",
        "the command row comes first"
    );
    assert_eq!(row["origin"]["compaction_id"], started.compaction_id);
    let mut custom = row["custom"].clone();
    let sent_at = custom["data"]
        .as_object_mut()
        .and_then(|data| data.remove("timestamp"))
        .and_then(|timestamp| timestamp.as_i64())
        .expect("the command row carries the time it was sent");
    assert!(sent_at > 0);
    assert_eq!(
        custom,
        json!({
            "custom_type": "command",
            "data": {
                "text": "/compact keep the retry decisions", "name": "compact",
                "instructions": "keep the retry decisions", "compaction_id": started.compaction_id
            }
        })
    );
    assert_eq!(
        world
            .appended
            .iter()
            .filter(|p| p["entry_id"] == "e_idem_msg-row")
            .count(),
        1,
        "nothing overwrites it"
    );
}

/// chat-ux W1.3: the start notice has its own id and carries the guidance
/// and the context's size.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn start_notice_has_its_own_id() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let started = stack
        .send("/compact keep the retry decisions", "msg-start")
        .await
        .compaction
        .unwrap();
    stack.completions(1).await;
    let world = stack.world();
    let notice = custom_of(&world, &format!("e_{}_started", started.compaction_id));
    assert_eq!(notice["custom_type"], "notice");
    assert_eq!(
        notice["data"],
        json!({
            "reason": "compacting", "message": "compacting the conversation…", "tone": "info",
            "compaction_id": started.compaction_id, "instructions": "keep the retry decisions",
            "trigger": "command", "source": "command", "context_before": 480_900
        })
    );
}

/// chat-ux W1.3: a compaction that worked records the sizes before and
/// after, and says so in the marker's words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ok_outcome_carries_context_after() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let started = stack.send("/compact", "msg-ok").await.compaction.unwrap();
    let done = stack.completions(1).await;
    let world = stack.world();
    let record = custom_of(&world, &format!("e_{}_outcome", started.compaction_id));
    assert_eq!(record["custom_type"], "compaction");
    assert_eq!(record["data"]["context_before"], 480_900);
    let after = record["data"]["context_after"]
        .as_u64()
        .expect("context_after");
    assert!(after < 480_900, "{after}");
    assert_eq!(done[0]["context_after"], after);
    let written = &world.state[&format!("harness_context/{SESSION}")];
    assert_eq!(written["total"], after);
    assert!(
        done[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("Compacted · 481k → "),
        "{}",
        done[0]["message"]
    );
}

/// chat-ux W1.3: "nothing to compact yet" still says how large the context
/// is, so the app can tell the person.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_outcome_carries_context_before() {
    let Some(stack) = Stack::new(idle_world(json!({ "status": "empty" }))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let started = stack
        .send("/compact", "msg-empty")
        .await
        .compaction
        .unwrap();
    let done = stack.completions(1).await;
    assert_eq!(done[0]["status"], "empty");
    assert_eq!(done[0]["context_before"], 480_900);
    let world = stack.world();
    let notice = custom_of(&world, &format!("e_{}_outcome", started.compaction_id));
    assert_eq!(notice["data"]["reason"], "compaction_empty");
    assert_eq!(notice["data"]["context_before"], 480_900);
    assert!(notice["data"].get("context_after").is_none());
}

fn forced() -> Option<send::SendOptions> {
    serde_json::from_value(json!({ "force": true })).unwrap()
}

/// chat-ux W1.4: `options.force` asks context-manager for no verbatim
/// budget and one turn, so even a conversation that fits is compacted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn force_compacts_a_small_conversation() {
    let Some(stack) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    stack.send_with("/compact", "msg-force", forced()).await;
    let done = stack.completions(1).await;
    assert_eq!(done[0]["status"], "ok");
    let options = stack.world().compact_requests[0]["options"].clone();
    assert_eq!(options["preserve_recent_tokens"], 0);
    assert_eq!(options["tail_turns"], 1);

    // Without force, context-manager's own defaults.
    let Some(plain) = Stack::new(idle_world(ok_reply(Some(4)))).await else {
        return;
    };
    plain.send("/compact", "msg-plain").await;
    plain.completions(1).await;
    let world = plain.world();
    let options = &world.compact_requests[0]["options"];
    assert!(options.get("preserve_recent_tokens").is_none(), "{options}");
    assert!(options.get("tail_turns").is_none(), "{options}");
}

/// chat-ux W1.4: one exchange leaves nothing to summarise, forced or not;
/// the harness answers `empty` without asking context-manager.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn force_on_a_single_turn_is_empty() {
    let mut world = idle_world(ok_reply(Some(1)));
    world.transcript.truncate(2);
    let Some(stack) = Stack::new(world).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    stack.send_with("/compact", "msg-single", forced()).await;
    let done = stack.completions(1).await;
    assert_eq!(done[0]["status"], "empty");
    assert_eq!(
        done[0]["message"],
        "nothing to compact yet — the conversation still fits word for word."
    );
    assert!(stack.world().compact_requests.is_empty());

    // `harness::compact {force}` answers the same.
    let outcome = compact::handle(
        &stack.deps,
        CompactRequest {
            session_id: SESSION.into(),
            model: None,
            provider: None,
            instructions: None,
            force: Some(true),
        },
    )
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(outcome.status).unwrap(), "empty");
    assert!(stack.world().compact_requests.is_empty());
}

/// Prevents: a notice after the only question taken for an exchange of its
/// own, so that a forced compaction summarises the question.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forced_compaction_says_which_messages_are_notices() {
    let notice = json!({ "entry_id": "told", "custom": { "custom_type": "model_notice",
        "data": { "kind": "registry-changed", "text": "[harness] registry changed" } } });
    let mut one = idle_world(ok_reply(Some(1)));
    one.transcript.truncate(2);
    one.transcript.insert(1, notice.clone());
    let Some(stack) = Stack::new(one).await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    stack.send_with("/compact", "msg-one", forced()).await;
    assert_eq!(stack.completions(1).await[0]["status"], "empty");
    assert!(stack.world().compact_requests.is_empty());

    let mut two = idle_world(ok_reply(Some(2)));
    two.transcript.insert(3, notice);
    let Some(stack) = Stack::new(two).await else {
        return;
    };
    stack.send_with("/compact", "msg-two", forced()).await;
    assert_eq!(stack.completions(1).await[0]["status"], "ok");
    let request = stack.world().compact_requests[0].clone();
    assert_eq!(request["options"]["notice_indices"], json!([3]));
    assert_eq!(
        request["messages"][3]["content"][0]["text"],
        "[harness] registry changed"
    );
}

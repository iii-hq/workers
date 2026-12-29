//! MOT-5569: pre_generate hook text inside the turn loop's budget. Drives the
//! production send and step handlers over an isolated mock SDK transport (no
//! engine, model or provider): static `inject_prompt` text must reach
//! `context::assemble`, and the dynamic hooks' measured text must size the
//! next request's reserve, across turns too.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

mod support;
use support::host;

const STATIC: &str = "STATIC fp guidance";
/// Static text scoped to another session, by `sessions` glob or by filter.
const ELSEWHERE: &str = "ELSEWHERE guidance";
const DYNAMIC: &str = "DYNAMIC code-runner guidance";
/// What `context::count-tokens` charges for the dynamic hook's text: more
/// than the flat 256 reserve, as code-runner's guidance is live.
const DYNAMIC_TOKENS: u64 = 900;
const BASE_TOKENS: u64 = 1_000;
const INSTALLED: &str = harness::hooks::installed::SCOPE;

#[derive(Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    messages: Vec<Value>,
    calls: Vec<(String, Value)>,
    set_up_fails: bool,
    /// State does not answer for the notes of `on-post-install`.
    notes_unreadable: bool,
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
            "harness::state::get" if self.notes_unreadable && scope == INSTALLED => {
                Err("state is away".into())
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
            "session::set-status" => Ok(json!({"ok": true})),
            // The step is driven by hand instead.
            "harness::turn" => Ok(json!({"message_receipt_id": "receipt"})),
            "context::assemble" => Ok(json!({
                "system_prompt": data["system_prompt"],
                "messages": data["messages"],
                "token_count": BASE_TOKENS + data["options"]["request_overhead_tokens"].as_u64().unwrap(),
                "usable": 100_000,
                "effective_max_output_tokens": 1_000,
            })),
            "context::count-tokens" => {
                let prompt = data["system_prompt"].as_str().unwrap_or_default();
                let hook = if prompt.contains(DYNAMIC) {
                    DYNAMIC_TOKENS
                } else {
                    0
                };
                Ok(json!({"tokens": BASE_TOKENS + hook}))
            }
            "test::dynamic-hook" => {
                let prompt = data["generate"]["system_prompt"].as_str().unwrap();
                Ok(json!({"mutations": {"system_prompt": format!("{prompt}\n\n{DYNAMIC}")}}))
            }
            "test::session-start" => Ok(json!({"mutations": {"append_messages": [
                {"role": "user", "content": [{"type": "text", "text": ""}]},
                {"role": "user", "content": [{"type": "text", "text": "The build is red."}]}
            ]}})),
            "test::set-up" if self.set_up_fails => Err("npm is not there".into()),
            "test::set-up" => Ok(json!({"mutations": {"append_messages": [
                {"role": "user", "content": [{"type": "text", "text": "Installed."}]}
            ]}})),
            "test::refuse" => Ok(match data["prompt"][0]["text"].as_str() {
                Some(text) if text.contains("release") => {
                    json!({"decision": "deny", "reason": "No releases on Friday."})
                }
                _ => json!({"decision": "continue"}),
            }),
            // The step's boundary, the stream channel the provider call opens:
            // everything this test checks is decided and persisted before it.
            "engine::channels::create" => {
                Err("intentional boundary stop before the provider".into())
            }
            _ => Err(format!("unexpected mock RPC {function}")),
        }
    }
}

struct Stack {
    deps: Deps,
    store: Arc<Mutex<Store>>,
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
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(Store::default()));
        let (ready_tx, ready_rx) = oneshot::channel();
        let (push, mut pushed) = mpsc::unbounded_channel::<Value>();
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
                let frame = tokio::select! {
                    Some(message) = pushed.recv() => {
                        if let Some(message) = engine.announce(message) {
                            socket.send(Message::Text(message.to_string().into())).await.unwrap();
                        }
                        continue;
                    }
                    frame = socket.next() => match frame {
                        Some(Ok(frame)) => frame,
                        _ => break,
                    },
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
            push,
            server,
        }
    }

    /// Add an observer of the pre-generate hook function the way the engine
    /// does, and wait until the harness accepted it.
    async fn bind(&self, id: &str, target: &str, args: Value) {
        self.bind_filtered(id, target, args, json!({})).await;
    }

    /// [`Stack::bind`] with the observer's filters.
    async fn bind_filtered(&self, id: &str, target: &str, args: Value, filters: Value) {
        let point = harness::hooks::HookPoint::PreGenerate;
        self.bind_point(point, id, target, args, filters).await;
    }

    async fn bind_point(
        &self,
        point: harness::hooks::HookPoint,
        id: &str,
        target: &str,
        args: Value,
        filters: Value,
    ) {
        let before = self.deps.hooks.bindings(point).len();
        self.push
            .send(host::observer_added(
                id,
                point.function_id(),
                target,
                args,
                filters,
            ))
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while self.deps.hooks.bindings(point).len() == before {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the hook observer is accepted");
    }

    /// Run the `on-post-install` hooks, as the harness does once it started.
    fn start_installs(&self) {
        tokio::spawn(harness::hooks::installed::run(Arc::new(self.deps.clone())));
    }

    /// A harness that starts anew over the same state.
    async fn restarted(self) -> Self {
        let state = self.store.lock().unwrap().state.clone();
        drop(self);
        let stack = Self::new().await;
        stack.store.lock().unwrap().state = state;
        stack.start_installs();
        stack
    }

    /// Observe `on-post-install` and wait until the harness is done with it:
    /// it takes one observer after another, so it is once it reads the note of
    /// the next one's target.
    async fn observe_install(&self, id: &str, target: &str, args: Value) {
        let next = format!("{id}-next");
        let next = (next.as_str(), "test::nothing", json!({}));
        for (id, target, args) in [(id, target, args), next] {
            let reads = || {
                let store = self.store.lock().unwrap();
                let reads = store.calls.iter().filter(|(function, data)| {
                    function == "harness::state::get"
                        && data["scope"] == INSTALLED
                        && data["key"] == target
                });
                reads.count()
            };
            let before = reads();
            let point = harness::hooks::HookPoint::PostInstall;
            self.bind_point(point, id, target, args, json!({})).await;
            tokio::time::timeout(Duration::from_secs(5), async {
                while reads() == before {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("the harness looks whether the target already ran");
        }
    }

    /// What `test::set-up` was called with.
    fn set_ups(&self) -> Vec<Value> {
        let store = self.store.lock().unwrap();
        let calls = store.calls.iter().filter(|(f, _)| f == "test::set-up");
        calls.map(|(_, input)| input.clone()).collect()
    }

    fn turn(&self) -> Value {
        let store = self.store.lock().unwrap();
        store.state[&("harness_turn".to_string(), "s".to_string())].clone()
    }

    /// Run the turn's current step up to the provider boundary and return
    /// what it sent to `context::assemble` and the final request it counted.
    async fn step(&self) -> (Value, Value) {
        let mark = self.run_step().await;
        let store = self.store.lock().unwrap();
        let sent = |function: &str| {
            store.calls[mark..]
                .iter()
                .find(|(f, _)| f == function)
                .unwrap_or_else(|| panic!("the step calls {function}"))
                .1
                .clone()
        };
        (sent("context::assemble"), sent("context::count-tokens"))
    }

    /// Run the turn's current step; returns where its calls start.
    async fn run_step(&self) -> usize {
        let turn = self.turn();
        let payload = serde_json::from_value(json!({"session_id": "s",
            "turn_id": turn["turn_id"], "step": turn["step"], "depth": 0}))
        .unwrap();
        let mark = self.store.lock().unwrap().calls.len();
        let _ = tokio::time::timeout(
            Duration::from_secs(10),
            harness::turn_loop::run_step(&self.deps, payload),
        )
        .await
        .expect("the step ends or reaches the provider boundary");
        mark
    }

    async fn send(&self, text: &str) {
        let request = serde_json::from_value(json!({"session_id": "s",
            "message": text, "model": "fake", "options": {"system_prompt": "base"}}))
        .unwrap();
        harness::functions::send::start(&self.deps, request)
            .await
            .expect("send seeds a turn");
    }
}

fn overhead(assemble: &Value) -> u64 {
    assemble["options"]["request_overhead_tokens"]
        .as_u64()
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn static_hook_text_is_assembled_and_dynamic_hook_text_sizes_the_next_reserve() {
    let stack = Stack::new().await;
    stack
        .bind(
            "static",
            "fp::inject-guidance",
            json!({"inject_prompt": STATIC}),
        )
        .await;
    stack.bind("dynamic", "test::dynamic-hook", json!({})).await;
    stack
        .bind(
            "glob-elsewhere",
            "web::guidance",
            json!({"inject_prompt": ELSEWHERE, "sessions": ["other-*"]}),
        )
        .await;
    stack
        .bind_filtered(
            "filter-elsewhere",
            "browser::guidance",
            json!({"inject_prompt": ELSEWHERE}),
            json!({"input.session_id": {"$eq": "other"}}),
        )
        .await;

    stack.send("first").await;
    let (assemble, counted) = stack.step().await;
    let assembled = assemble["system_prompt"].as_str().unwrap();
    assert!(
        assembled.contains(STATIC),
        "assembly budgets the static text: {assembled}"
    );
    assert!(
        !assembled.contains(ELSEWHERE),
        "static text scoped to another session stays out: {assembled}"
    );
    assert!(
        !assembled.contains(DYNAMIC),
        "dynamic text lands after assembly"
    );
    let sent = counted["system_prompt"].as_str().unwrap();
    assert_eq!(
        sent.matches(STATIC).count(),
        1,
        "static text is sent once: {sent}"
    );
    assert!(sent.contains(DYNAMIC));
    assert_eq!(
        stack.turn()["pre_generate_hook_tokens"],
        json!(DYNAMIC_TOKENS),
        "the step stores what the dynamic hook added past assembly"
    );
    let first_overhead = overhead(&assemble);

    // A finished turn: the next message seeds a new one from this record.
    {
        let mut store = stack.store.lock().unwrap();
        let key = ("harness_turn".to_string(), "s".to_string());
        let mut turn = store.state[&key].clone();
        turn["status"] = json!("completed");
        store.state.insert(key, turn);
    }
    stack.send("second").await;
    assert_eq!(stack.turn()["step"], 0);
    let (assemble, _) = stack.step().await;
    assert_eq!(
        overhead(&assemble) - first_overhead,
        DYNAMIC_TOKENS - 256,
        "a new turn's first step reserves the measured hook text, not the flat 256"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pre_turn_hook_reads_every_message_nothing_answered_yet() {
    let stack = Stack::new().await;
    let point = harness::hooks::HookPoint::PreTurn;
    stack
        .bind_point(point, "refuse", "test::refuse", json!({}), json!({}))
        .await;

    // Sends `text`; returns what the hook was asked about, by text.
    let stack = &stack;
    let refused_turn = |text: &'static str| async move {
        stack.send(text).await;
        let mark = stack.run_step().await;
        assert_eq!(stack.turn()["status"], "failed");
        let store = stack.store.lock().unwrap();
        let calls = &store.calls[mark..];
        assert!(
            calls
                .iter()
                .all(|(function, _)| function != "context::assemble"),
            "a refused turn assembles nothing"
        );
        let (_, input) = calls
            .iter()
            .find(|(function, _)| function == "test::refuse")
            .expect("the hook is asked");
        let prompt = input["prompt"].as_array().unwrap();
        prompt
            .iter()
            .map(|message| message["text"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(refused_turn("release it now").await, ["release it now"]);
    // The model would read the first message too, so the hook does.
    assert_eq!(
        refused_turn("go on").await,
        ["release it now", "go on"],
        "a refused message cannot slip in behind the next one"
    );
    let store = stack.store.lock().unwrap();
    let error = store
        .messages
        .iter()
        .find(|entry| entry["custom"]["custom_type"] == "error")
        .expect("the refused turn leaves its error entry");
    assert_eq!(error["custom"]["data"]["code"], "harness.pre_turn_denied");
    let detail = error["custom"]["data"]["detail"].as_str().unwrap();
    assert!(detail.contains("No releases on Friday."), "{detail}");
}

/// The hook for a session's start is asked once: not by a step delivered
/// again, not by the next turn. What it says is sent and stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_starts_once_and_the_model_reads_what_its_hook_says() {
    let stack = Stack::new().await;
    let point = harness::hooks::HookPoint::PostSessionStart;
    stack
        .bind_point(point, "start", "test::session-start", json!({}), json!({}))
        .await;
    let asked = || {
        let store = stack.store.lock().unwrap();
        let inputs = store
            .calls
            .iter()
            .filter(|(f, _)| f == "test::session-start");
        inputs.map(|(_, input)| input.clone()).collect::<Vec<_>>()
    };
    let told = || {
        let store = stack.store.lock().unwrap();
        let notices = store.messages.iter().filter(|entry| {
            entry["custom"]["data"]["kind"] == harness::window::SESSION_START_NOTICE_KIND
        });
        notices
            .map(|n| n["custom"]["data"]["text"].clone())
            .collect::<Vec<_>>()
    };

    stack.send("first").await;
    let (_, counted) = stack.step().await;
    let sent = counted["messages"].to_string();
    assert!(sent.contains("The build is red."), "{sent}");
    let inputs = asked();
    assert_eq!(inputs.len(), 1);
    assert_eq!(inputs[0]["point"], "post_session_start");
    assert_eq!(inputs[0]["session"]["model"], "fake", "{}", inputs[0]);
    let note = "NOTE from a hook at the session's start, not from the person:\nThe build is red.";
    assert_eq!(told(), [note]);

    stack.run_step().await;
    {
        let mut store = stack.store.lock().unwrap();
        let key = ("harness_turn".to_string(), "s".to_string());
        store.state.get_mut(&key).unwrap()["status"] = json!("completed");
    }
    stack.send("second").await;
    let mark = stack.run_step().await;
    assert!(
        stack.store.lock().unwrap().calls[mark..]
            .iter()
            .any(|(function, _)| function == "context::assemble"),
        "the second turn gets past the hook's place"
    );
    assert_eq!(asked().len(), 1, "a session starts once");
    assert_eq!(told(), [note]);
}

/// The hook that sets a folder up runs once there, whatever another one does:
/// again only after it failed, and for the next folder anew.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_is_set_up_once() {
    let stack = Stack::new().await;
    let point = harness::hooks::HookPoint::PostFolderOpened;
    stack
        .bind_point(point, "set-up", "test::set-up", json!({}), json!({}))
        .await;
    // Fails every time.
    let broken = json!({"priority": 1});
    stack
        .bind_point(point, "broken", "test::broken", broken, json!({}))
        .await;
    let asked = || {
        let store = stack.store.lock().unwrap();
        let inputs = store.calls.iter().filter(|(f, _)| f == "test::set-up");
        let paths = inputs.map(|(_, input)| {
            assert!(input.get("only_observer").is_none(), "{input}");
            input["folder"]["path"].as_str().unwrap().to_string()
        });
        paths.collect::<Vec<_>>()
    };
    // A turn's first step in `folder`, delivered twice.
    let turn_in = async |folder: &str| {
        stack.send("go on").await;
        {
            let mut store = stack.store.lock().unwrap();
            let key = ("harness_turn".to_string(), "s".to_string());
            let turn = store.state.get_mut(&key).unwrap();
            turn["options"]["metadata"] = json!({"fs_scope": {"root": folder}});
        }
        stack.run_step().await;
        stack.run_step().await;
        let mut store = stack.store.lock().unwrap();
        let key = ("harness_turn".to_string(), "s".to_string());
        store.state.get_mut(&key).unwrap()["status"] = json!("completed");
    };

    stack.store.lock().unwrap().set_up_fails = true;
    turn_in("/work/a").await;
    assert_eq!(asked(), ["/work/a"], "a failure waits for the next turn");
    stack.store.lock().unwrap().set_up_fails = false;
    turn_in("/work/a").await;
    assert_eq!(asked().len(), 2);
    turn_in("/work/a").await;
    assert_eq!(asked().len(), 2, "once is enough");
    turn_in("/work/b").await;
    assert_eq!(asked()[2..], ["/work/b"]);

    {
        let store = stack.store.lock().unwrap();
        let broken = store.calls.iter().filter(|(f, _)| f == "test::broken");
        assert_eq!(broken.count(), 4, "asked by every turn");
        // By folder, not by conversation.
        let rows = store
            .state
            .iter()
            .filter(|((scope, _), _)| scope == "harness_folder_opened");
        let rows: Vec<&Value> = rows.map(|(_, row)| row).collect();
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert!(
                row["folder"].as_str().unwrap().starts_with("/work/"),
                "{row}"
            );
            assert!(row["ran"]["test::set-up"].is_i64(), "{row}");
            assert!(row["ran"].get("test::broken").is_none(), "{row}");
        }
        let told = store.messages.iter().filter(|entry| {
            entry["custom"]["data"]["kind"] == harness::window::FOLDER_OPENED_NOTICE_KIND
        });
        let told: Vec<&Value> = told.map(|n| &n["custom"]["data"]["text"]).collect();
        let note = "NOTE from a hook that set this folder up, not from the person:\nInstalled.";
        assert_eq!(told, [note, note]);
    }

    // A note nobody can read says nothing about what ran: none runs, and it stays.
    let damaged = json!({"folder": "/work/b", "ran": "yes"});
    {
        let mut store = stack.store.lock().unwrap();
        let mut notes = store.state.iter_mut();
        let (_, row) = notes.find(|(_, row)| row["folder"] == "/work/b").unwrap();
        *row = damaged.clone();
    }
    turn_in("/work/b").await;
    assert_eq!(asked().len(), 3, "not again");
    let store = stack.store.lock().unwrap();
    assert!(store.state.values().any(|row| *row == damaged));
}

/// Prevents: a setup that runs again at every start of the harness, or once
/// for each observer of the same target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_installation_is_set_up_once() {
    let stack = Stack::new().await;
    stack.start_installs();
    let set_up = "test::set-up";
    stack.observe_install("set-up", set_up, json!({})).await;
    let own = harness::clients::engine::own_namespace();
    assert_eq!(
        stack.set_ups(),
        [json!({"point": "post_install", "own_namespace": own, "first": true})]
    );
    stack.observe_install("twin", set_up, json!({})).await;
    assert_eq!(stack.set_ups().len(), 1, "one target, one run");

    let stack = stack.restarted().await;
    stack.observe_install("set-up", set_up, json!({})).await;
    assert!(stack.set_ups().is_empty(), "it ran before the restart");
}

/// Prevents: a worker whose setup changed staying on the old one, and a
/// target that cannot tell an update from a new machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_version_sets_an_installation_up_again() {
    let stack = Stack::new().await;
    stack.start_installs();
    for (id, version) in [("a", "1"), ("b", "1"), ("c", "2")] {
        let args = json!({"version": version});
        stack.observe_install(id, "test::set-up", args).await;
    }
    // One that names no version asks for none.
    stack.observe_install("d", "test::set-up", json!({})).await;
    let ran: Vec<_> = stack
        .set_ups()
        .iter()
        .map(|input| (input["version"].clone(), input["first"].clone()))
        .collect();
    assert_eq!(ran, [(json!("1"), json!(true)), (json!("2"), json!(false))]);
}

/// Prevents: a failed setup noted as done, and one that is called over and
/// over while it fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_setup_is_asked_again_at_the_next_start() {
    let stack = Stack::new().await;
    stack.store.lock().unwrap().set_up_fails = true;
    stack.start_installs();
    let set_up = "test::set-up";
    stack.observe_install("set-up", set_up, json!({})).await;
    assert_eq!(stack.set_ups().len(), 1, "not in a loop");
    let note = (INSTALLED.to_string(), set_up.to_string());
    assert!(!stack.store.lock().unwrap().state.contains_key(&note));

    let stack = stack.restarted().await;
    stack.observe_install("set-up", set_up, json!({})).await;
    let ran = stack.set_ups();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0]["first"], true, "a failure is no earlier run");
    assert!(stack.store.lock().unwrap().state[&note]["ran_at"].is_i64());
}

/// Prevents: a setup that never runs because its worker connected before the
/// harness was ready, or after it, or because it lists sessions.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setup_runs_whenever_its_worker_connects() {
    let stack = Stack::new().await;
    let point = harness::hooks::HookPoint::PostInstall;
    stack
        .bind_point(point, "early", "test::set-up", json!({}), json!({}))
        .await;
    assert!(stack.set_ups().is_empty(), "the harness has not started");
    stack.start_installs();
    tokio::time::timeout(Duration::from_secs(5), async {
        while stack.set_ups().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the observer that was there runs at the start");

    let args = json!({"sessions": ["other-*"]});
    stack
        .observe_install("late", "test::session-start", args)
        .await;
    let store = stack.store.lock().unwrap();
    let mut called = store.calls.iter().map(|(function, _)| function);
    assert!(called.any(|function| function == "test::session-start"));
}

/// Prevents: a second setup of a machine because State was away or its note
/// is damaged: not known is not never.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_note_nobody_can_read_sets_nothing_up() {
    let stack = Stack::new().await;
    stack.store.lock().unwrap().notes_unreadable = true;
    stack.start_installs();
    let set_up = "test::set-up";
    stack.observe_install("away", set_up, json!({})).await;
    assert!(stack.set_ups().is_empty());

    let note = (INSTALLED.to_string(), set_up.to_string());
    let damaged = json!({"ran_at": "yes"});
    {
        let mut store = stack.store.lock().unwrap();
        store.notes_unreadable = false;
        store.state.insert(note.clone(), damaged.clone());
    }
    stack.observe_install("damaged", set_up, json!({})).await;
    assert!(stack.set_ups().is_empty());
    assert_eq!(stack.store.lock().unwrap().state[&note], damaged);

    // It asks for a version, so the damaged note is no dead end.
    let version = json!({"version": "2"});
    stack.observe_install("again", set_up, version).await;
    assert_eq!(stack.set_ups().len(), 1);
}

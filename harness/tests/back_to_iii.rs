//! What iii's model reads in a chat that another agent had. Drives the
//! production send and step handlers over an isolated mock SDK transport (no
//! engine, model or provider), up to the call of the provider.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, oneshot};
use tokio_tungstenite::tungstenite::Message;

mod support;
use support::host;

#[derive(Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    messages: Vec<Value>,
    metadata: Value,
    calls: Vec<(String, Value)>,
}

impl Store {
    fn respond(&mut self, function: &str, data: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), data.clone()));
        let scope = data["scope"].as_str().unwrap_or_default().to_string();
        let key = data["key"].as_str().unwrap_or_default().to_string();
        let meta = json!({"session_id": "s", "harness": "iii", "metadata": self.metadata});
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
                let at = (scope, key);
                let old = self.state.get(&at).cloned().unwrap_or(Value::Null);
                let swapped = old == data["expected"];
                if swapped {
                    self.state.insert(at, data["value"].clone());
                }
                Ok(json!({"swapped": swapped, "current": old}))
            }
            "session::get" => Ok(json!({"meta": meta})),
            "session::ensure" => Ok(json!({"meta": meta, "created": false})),
            "session::set-meta" | "session::set-status" => Ok(json!({})),
            "session::messages" => Ok(json!({"messages": self.messages})),
            "session::get-message" => Ok(json!({"entry": null})),
            "session::append" => {
                let id = &data["entry_id"];
                if !self.messages.iter().any(|entry| entry["entry_id"] == *id) {
                    self.messages
                        .push(json!({"entry_id": id, "message": data["message"],
                        "custom": data["custom"], "origin": data["origin"]}));
                }
                Ok(json!({"entry_id": id}))
            }
            "session::update-message" => {
                let mut entries = self.messages.iter_mut();
                let entry = entries.find(|entry| entry["entry_id"] == data["entry_id"]);
                let entry = entry.ok_or("no such message")?;
                entry["message"]["content"] = data["content"].clone();
                entry["message"]["details"] = data["details"].clone();
                Ok(json!({"updated": true, "revision": 1}))
            }
            // The step is driven by hand instead.
            "harness::turn" => Ok(json!({"message_receipt_id": "receipt"})),
            "context::assemble" => Ok(json!({
                "system_prompt": data["system_prompt"],
                "messages": data["messages"],
                "token_count": 1_000,
                "usable": 100_000,
                "effective_max_output_tokens": 1_000,
            })),
            "context::count-tokens" => Ok(json!({"tokens": 1_000})),
            "context::compact" => Ok(json!({"status": "empty"})),
            // The step's boundary: what the model reads is decided before it.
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
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Stack {
    async fn new(store: Store) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let store = Arc::new(Mutex::new(store));
        let (ready_tx, ready_rx) = oneshot::channel();
        let state = store.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let mut engine = host::Host::default();
            let hello = Message::Text(host::hello().to_string().into());
            socket.send(hello).await.unwrap();
            let _ = ready_tx.send(());
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(message) = serde_json::from_str::<Value>(frame.to_text().unwrap_or(""))
                else {
                    continue;
                };
                let reply = if let Some(answer) = engine.answer(&message) {
                    answer
                } else if message["type"] == "invokefunction" {
                    let function = message["function_id"].as_str().unwrap();
                    let result = state.lock().unwrap().respond(function, &message["data"]);
                    if message["invocation_id"].is_null() {
                        continue;
                    }
                    let mut reply = json!({"type": "invocationresult",
                        "invocation_id": message["invocation_id"], "function_id": function});
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err(error) => {
                            reply["error"] = json!({"code": "test_error", "message": error});
                        }
                    }
                    reply
                } else {
                    continue;
                };
                let reply = Message::Text(reply.to_string().into());
                if socket.send(reply).await.is_err() {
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

    fn state(&self, scope: &str) -> Value {
        let store = self.store.lock().unwrap();
        store.state[&(scope.to_string(), "s".to_string())].clone()
    }

    /// Send `text` and run the turn's first step up to the provider. What the
    /// model would read.
    async fn read_after(&self, text: &str) -> Vec<Value> {
        let request = json!({"session_id": "s", "message": text,
            "options": {"system_prompt": "base"}});
        let request = serde_json::from_value(request).unwrap();
        harness::functions::send::start(&self.deps, request)
            .await
            .expect("send seeds a turn");
        self.step().await
    }

    async fn step(&self) -> Vec<Value> {
        let turn = self.state("harness_turn");
        let payload = json!({"session_id": "s", "turn_id": turn["turn_id"],
            "step": turn["step"], "depth": 0});
        let payload = serde_json::from_value(payload).unwrap();
        let mark = self.store.lock().unwrap().calls.len();
        let step = harness::turn_loop::run_step(&self.deps, payload);
        let _ = tokio::time::timeout(Duration::from_secs(10), step)
            .await
            .expect("the step reaches the provider boundary");
        let store = self.store.lock().unwrap();
        let assembled = store.calls[mark..]
            .iter()
            .find(|(function, _)| function == "context::assemble");
        let (_, assembled) = assembled.expect("the step assembles its context");
        assembled["messages"].as_array().unwrap().clone()
    }

    /// iii's turn answers with a call of its own and is over.
    fn iii_answers(&self, id: &str) {
        let mut store = self.store.lock().unwrap();
        store.messages.extend(call(id, "anthropic", "shell::exec"));
        let key = ("harness_turn".to_string(), "s".to_string());
        let turn = store.state.get_mut(&key).unwrap();
        turn["status"] = json!("completed");
    }

    fn texts_written(&self) -> usize {
        let store = self.store.lock().unwrap();
        let entries = store.messages.iter();
        entries
            .filter(|entry| entry["custom"]["data"]["kind"] == "earlier_conversation")
            .count()
    }
}

fn user(id: &str) -> Value {
    json!({"entry_id": id, "message": {"role": "user", "timestamp": 1,
        "content": [{"type": "text", "text": id}]}})
}
/// A reply that calls `function`, and the call's result.
fn call(id: &str, provider: &str, function: &str) -> [Value; 2] {
    let call_id = format!("c_{id}");
    [
        json!({"entry_id": id, "message": {"role": "assistant", "timestamp": 1,
            "content": [{"type": "text", "text": format!("said {id}")},
                {"type": "function_call", "id": call_id, "function_id": function,
                    "arguments": {"command": format!("run {id}")}}],
            "stop_reason": "function_call", "model": "m", "provider": provider}}),
        json!({"entry_id": format!("r_{id}"), "message": {"role": "function_result",
            "function_call_id": call_id, "function_id": function, "timestamp": 1,
            "content": [{"type": "text", "text": format!("result {id}")}],
            "details": null, "is_error": false}}),
    ]
}
fn details(from: &str, to: &str) -> Value {
    json!({"message": "Handing over.", "from": from, "to": to, "state": "handing_over", "now": to,
        "old_agent": {"name": from}, "new_agent": {"name": to}})
}
fn line(id: &str, from: &str, to: &str) -> Value {
    json!({"entry_id": id, "message": {"role": "custom", "timestamp": 1,
        "custom_type": "harness_switch", "details": details(from, to),
        "content": [{"type": "text", "text": "Handing over."}]}})
}
/// A chat with `messages`, whose earlier agents were `past`, and now iii's.
fn chat(messages: Vec<Value>, past: &[&str]) -> Store {
    let last = past.len() - 1;
    let past = past.iter().enumerate().map(|(at, harness)| {
        let next = if at == last { "iii" } else { past[at + 1] };
        json!({"harness": harness, "name": harness, "until": 1, "to": next})
    });
    let past: Vec<Value> = past.collect();
    Store {
        messages,
        metadata: json!({"earlier_harnesses": past, "model": "anthropic::opus-5"}),
        ..Default::default()
    }
}
/// `store` with the harness's record of a move whose line is `e_switch_1`.
fn moving(mut store: Store) -> Store {
    let moved = json!({"entry_id": "e_switch_1", "details": details("acp-codex", "iii"),
        "written": true, "shown": true});
    let key = ("harness_handover".to_string(), "s".to_string());
    store.state.insert(key, moved);
    store
}
/// The calls the model takes for its own.
fn calls(read: &[Value]) -> Vec<&str> {
    let blocks = read.iter().flat_map(|message| {
        let content = message["content"].as_array();
        content.into_iter().flatten()
    });
    blocks
        .filter_map(|block| block["function_id"].as_str())
        .collect()
}
fn roles(read: &[Value]) -> Vec<&str> {
    let roles = read.iter().map(|message| message["role"].as_str().unwrap());
    roles.collect()
}
fn text_of(message: &Value) -> &str {
    message["content"][0]["text"].as_str().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iii_reads_the_sender_of_a_peer_message_and_skips_person_only_entries() {
    let mut peer = user("from a teammate");
    peer["origin"] = json!({"peer_message":{"session_id":"other"}});
    let mut notice = user("just for the person");
    notice["origin"] = json!({"person_only": true});
    let messages = vec![peer, notice, line("e_switch_1", "acp-codex", "iii")];
    let stack = Stack::new(moving(chat(messages, &["acp-codex"]))).await;
    let read = stack.read_after("go on").await;
    let text = text_of(&read[0]);
    assert!(
        text.contains("teammate message") && text.contains("from a teammate"),
        "{text}"
    );
    assert!(!text.contains("just for the person"), "{text}");
}

// Prevents: iii's model taking another agent's calls for its own, a chat told
// twice, and a line that does not say how much iii got.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iii_reads_the_other_agents_part_once_and_as_text() {
    let mut messages = vec![user("fix the login")];
    messages.extend(call("a1", "acp-codex", "acp-codex::exec"));
    messages.push(line("e_switch_1", "acp-codex", "iii"));
    let stack = Stack::new(moving(chat(messages, &["acp-codex"]))).await;

    let read = stack.read_after("go on").await;
    assert_eq!(roles(&read), ["user", "user"]);
    assert_eq!(calls(&read), Vec::<&str>::new());
    let text = text_of(&read[0]).to_string();
    assert!(text.starts_with(harness::handoff::FRAMING), "{text}");
    for part in ["fix the login", "said a1", "acp-codex::exec", "result a1"] {
        assert!(text.contains(part), "{part} is missing in {text}");
    }
    assert_eq!(text_of(&read[1]), "go on");
    assert_eq!(
        stack.state("harness_handover")["details"]["earlier"],
        json!({"messages": 2, "calls": 1, "left_out": 0, "before_entry_id": "e_switch_1"})
    );

    // The same step again, as the queue delivers it after a failure.
    assert_eq!(stack.step().await, read);
    assert_eq!(stack.texts_written(), 1);

    stack.iii_answers("a2");
    let read = stack.read_after("and then").await;
    assert_eq!(
        roles(&read[..4]),
        ["user", "user", "assistant", "function_result"]
    );
    assert_eq!(text_of(&read[0]), text, "the same bytes in every turn");
    assert_eq!(calls(&read)[0], "shell::exec", "iii's own stay calls");
    assert!(!calls(&read).contains(&"acp-codex::exec"));
    assert_eq!(stack.texts_written(), 1);
}

// Prevents: a summary made of another agent's calls when the first thing in iii
// is a compaction, and a line that then never says how much iii got.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_compaction_before_iiis_first_turn_reads_the_text_too() {
    let mut messages = vec![user("fix the login")];
    messages.extend(call("a1", "acp-codex", "acp-codex::exec"));
    messages.push(line("e_switch_1", "acp-codex", "iii"));
    let stack = Stack::new(moving(chat(messages, &["acp-codex"]))).await;
    let request = json!({"session_id": "s", "model": "opus-5", "provider": "anthropic"});
    let request = serde_json::from_value(request).unwrap();
    harness::functions::compact::handle(&stack.deps, request)
        .await
        .expect("the compaction answers");
    let read = {
        let store = stack.store.lock().unwrap();
        let sent = store.calls.iter().find(|(f, _)| f == "context::compact");
        sent.expect("the summariser is asked").1["messages"].clone()
    };
    let read = read.as_array().unwrap();
    assert_eq!(roles(read), ["user"]);
    assert!(text_of(&read[0]).contains("result a1"));
    assert_eq!(
        stack.state("harness_handover")["details"]["earlier"]["messages"],
        2
    );
    assert_eq!(stack.texts_written(), 0, "the summary stands for it");
}

// Prevents: iii's own turns from before the other agent read as calls beside a
// text that has them too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_comes_back_reads_iiis_first_turns_as_text_too() {
    let mut messages = vec![user("first")];
    messages.extend(call("a1", "anthropic", "shell::exec"));
    messages.extend([line("e_switch_1", "iii", "acp-codex"), user("second")]);
    messages.extend(call("a2", "acp-codex", "acp-codex::exec"));
    messages.push(line("e_switch_2", "acp-codex", "iii"));
    let stack = Stack::new(chat(messages, &["iii", "acp-codex"])).await;
    let read = stack.read_after("third").await;
    assert_eq!(roles(&read), ["user", "user"]);
    let text = text_of(&read[0]);
    for part in ["first", "result a1", "second", "result a2"] {
        assert!(text.contains(part), "{part} is missing in {text}");
    }
    assert_eq!(text_of(&read[1]), "third");
}

// Prevents: another agent's calls read as iii's own in a copy of the chat made
// at a message from before it came to iii.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copy_from_the_other_agents_time_reads_it_as_text() {
    let mut messages = vec![user("first")];
    messages.extend(call("a1", "acp-codex", "acp-codex::exec"));
    let stack = Stack::new(chat(messages, &["acp-codex"])).await;
    let read = stack.read_after("another way").await;
    assert_eq!(roles(&read), ["user", "user"]);
    assert!(text_of(&read[0]).contains("result a1"));
    stack.iii_answers("a2");
    let read = stack.read_after("and then").await;
    assert!(!calls(&read).contains(&"acp-codex::exec"));
    assert_eq!(stack.texts_written(), 1);
}

// Prevents: iii's first answers taken for the other agent's in a chat where that
// one never said anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_with_nothing_before_the_move_keeps_iiis_own_turns() {
    let messages = vec![line("e_switch_1", "acp-codex", "iii")];
    let stack = Stack::new(chat(messages, &["acp-codex"])).await;
    let read = stack.read_after("hello").await;
    assert_eq!(roles(&read), ["user", "user"]);
    assert_eq!(text_of(&read[1]), "hello");
    stack.iii_answers("a1");
    let read = stack.read_after("and then").await;
    assert_eq!(calls(&read)[0], "shell::exec");
    assert_eq!(text_of(&read[1]), "hello");
    assert_eq!(stack.texts_written(), 1);
}

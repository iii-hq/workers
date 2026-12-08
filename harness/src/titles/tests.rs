//! Titles after the first turn (chat-ux W3.3): the rules pure, and the whole
//! job over an isolated SDK transport (a fake engine with a session store,
//! `router::complete` and state). No live engine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::*;

const FIRST: &str = "Read src/webhooks/retry.ts and tell me what nextDelay does";
const REPLY: &str =
    "`nextDelay` doubles the delay per attempt, capped at 60 s (src/webhooks/retry.ts:47-51).";
const ANSWER: &str = "{\"title\": \"How nextDelay backs off\", \"description\": \"What the webhook retry delay does, and its cap\"}";

fn user(entry_id: &str, text: &str) -> Value {
    json!({ "entry_id": entry_id, "message": {
        "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": 1 } })
}

fn assistant(entry_id: &str, text: &str) -> Value {
    json!({ "entry_id": entry_id, "message": {
        "role": "assistant", "content": [{ "type": "text", "text": text }],
        "stop_reason": "end", "model": "claude-haiku-5-5", "provider": "anthropic", "timestamp": 2 } })
}

fn entries(values: &[Value]) -> Vec<LoadedEntry> {
    values
        .iter()
        .map(|v| serde_json::from_value(v.clone()).unwrap())
        .collect()
}

fn summary(title: &str, metadata: Value) -> SessionSummary {
    SessionSummary {
        session_id: "s_main".into(),
        title: title.into(),
        metadata: metadata.as_object().cloned(),
        ..SessionSummary::default()
    }
}

fn turn() -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = "s_main".into();
    record.turn_id = "t_1".into();
    record.options.model = "claude-haiku-5-5".into();
    record.options.provider = Some("anthropic".into());
    record
}

#[test]
fn who_named_it_decides() {
    assert!(wants_title(&summary("", json!({}))));
    assert!(wants_title(&summary(
        "Read src/webhooks…",
        json!({ "title_by": "client" })
    )));
    assert!(
        !wants_title(&summary("Retry delays", json!({}))),
        "an older client's title"
    );
    assert!(!wants_title(&summary(
        "Retry delays",
        json!({ "title_by": "agent" })
    )));
    assert!(!wants_title(&summary(
        "Retry delays",
        json!({ "title_by": "harness" })
    )));
    assert!(!wants_title(&summary(
        "Retry delays",
        json!({ "title_by": "client", "title_manual": true })
    )));
}

#[test]
fn the_first_exchange_is_only_the_first_turn() {
    let first = entries(&[
        user("e_u1", FIRST),
        assistant("e_t_1_0_assistant", "Reading it."),
        assistant("e_t_1_1_assistant", REPLY),
    ]);
    assert_eq!(
        first_exchange(&first, "t_1"),
        Some(Exchange {
            first_message: FIRST.into(),
            reply: REPLY.into()
        })
    );
    let second = entries(&[
        user("e_u1", FIRST),
        assistant("e_t_1_1_assistant", REPLY),
        user("e_u2", "And the cap?"),
        assistant("e_t_2_0_assistant", "60 s."),
    ]);
    assert_eq!(first_exchange(&second, "t_2"), None);
    let long = entries(&[user("e_u1", &"x".repeat(9_000))]);
    let exchange = first_exchange(&long, "t_1").unwrap();
    assert_eq!(exchange.first_message.chars().count(), CUT_CHARS);
    assert_eq!(exchange.reply, "");
    assert_eq!(first_exchange(&entries(&[user("e_u1", "  ")]), "t_1"), None);
}

#[test]
fn the_answer_is_read_and_cut() {
    assert_eq!(
        parse(&format!("Here you go:\n```json\n{ANSWER}\n```")),
        Some(Named {
            title: "How nextDelay backs off".into(),
            description: Some("What the webhook retry delay does, and its cap".into()),
        })
    );
    let named = parse(&format!(
        "{{\"title\": \"\\\"{}.\\\"\", \"description\": \"\"}}",
        "a".repeat(90)
    ))
    .unwrap();
    assert_eq!(named.title.chars().count(), MAX_TITLE_CHARS);
    assert_eq!(named.description, None);
    assert_eq!(parse("{\"title\": \"  \"}"), None);
    assert_eq!(parse("Retry delays"), None);
}

#[test]
fn the_request_uses_the_session_model() {
    let mut record = turn();
    crate::accounts::set_account_option(&mut record.options.provider_options, "work");
    record
        .options
        .provider_options
        .as_mut()
        .unwrap()
        .insert("anthropic".into(), json!({ "effort": "high" }));
    let request = request(
        &record,
        &Exchange {
            first_message: FIRST.into(),
            reply: REPLY.into(),
        },
    );
    assert_eq!(request["model"], "claude-haiku-5-5");
    assert_eq!(request["provider"], "anthropic");
    assert_eq!(request["session_id"], "s_main");
    assert_eq!(request["system_prompt"], SYSTEM_PROMPT);
    assert_eq!(request["max_output_tokens"], 300);
    assert_eq!(
        request["provider_options"],
        json!({ "claude-code": { "account": "work" } }),
        "the account only, no reasoning knobs"
    );
    let text = request["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(text.contains(FIRST) && text.contains(REPLY));
    assert!(request.get("thinking_level").is_none());
}

#[test]
fn skips_subagents_and_side_chats() {
    let mut child = turn();
    child.depth = 1;
    assert!(!turn_qualifies(&child));
    let mut shown_under = turn();
    shown_under.display_parent_session_id = Some("s_root".into());
    assert!(!turn_qualifies(&shown_under));
    let mut structured = turn();
    structured.options.output = crate::types::output::OutputContract::Json { schema: None };
    assert!(!turn_qualifies(&structured));
    assert!(turn_qualifies(&turn()));
    assert!(!wants_title(&summary(
        "",
        json!({ "side_chat_of": "s_root" })
    )));
    assert!(!wants_title(&summary(
        "",
        json!({ "parent_session_id": "s_root" })
    )));
}

// ── the whole job, over a fake engine ──

#[derive(Default)]
struct Data {
    meta: Value,
    messages: Vec<Value>,
    /// What `router::complete` answers; `Err` fails the call.
    complete: Option<Result<Value, String>>,
    state: BTreeMap<(String, String), Value>,
    calls: Vec<(String, Value)>,
}

impl Data {
    fn rpc(&mut self, function: &str, p: &Value) -> Result<Value, (String, String)> {
        self.calls.push((function.into(), p.clone()));
        let scope = p["scope"].as_str().unwrap_or_default().to_string();
        let key = p["key"].as_str().unwrap_or_default().to_string();
        Ok(match function {
            "state::get" | "harness::state::get" => self
                .state
                .get(&(scope, key))
                .cloned()
                .unwrap_or(Value::Null),
            "state::set" | "harness::state::set" => {
                self.state.insert((scope, key), p["value"].clone());
                json!({ "ok": true })
            }
            "session::get" => json!({ "meta": self.meta }),
            "session::messages" => json!({ "messages": self.messages }),
            "session::patch-meta" => {
                for key in ["title", "description"] {
                    if let Some(value) = p.get(key) {
                        self.meta[key] = value.clone();
                    }
                }
                if let Some(set) = p["set"].as_object() {
                    for (key, value) in set {
                        self.meta["metadata"][key] = value.clone();
                    }
                }
                json!({ "meta": self.meta })
            }
            "router::complete" => match self.complete.clone() {
                Some(Ok(answer)) => answer,
                Some(Err(message)) => return Err(("router/unavailable".into(), message)),
                None => Value::Null,
            },
            _ => Value::Null,
        })
    }
}

struct Fake {
    deps: Deps,
    data: Arc<Mutex<Data>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

impl Fake {
    async fn new(meta: Value) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(Data {
            meta,
            messages: vec![
                user("e_u1", FIRST),
                assistant("e_t_1_0_assistant", "Reading it."),
                assistant("e_t_1_1_assistant", REPLY),
            ],
            complete: Some(Ok(completed(ANSWER))),
            ..Data::default()
        }));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "titles-offline",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] });
            socket
                .send(Frame::Text(hello.to_string().into()))
                .await
                .unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let reply = if request["type"] == "registerfunction" {
                    revision += 1;
                    json!({ "type": "functionregistered", "id": request["id"],
                        "namespace": "default", "revision": revision,
                        "local_dispatch": true, "observers": [] })
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap_or_default();
                    let result = shared.lock().unwrap().rpc(function, &request["data"]);
                    if request["invocation_id"].is_null() {
                        continue;
                    }
                    let mut reply = json!({ "type": "invocationresult",
                        "invocation_id": request["invocation_id"], "function_id": function });
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err((code, message)) => {
                            reply["error"] = json!({ "code": code, "message": message })
                        }
                    }
                    reply
                } else {
                    continue;
                };
                if socket
                    .send(Frame::Text(reply.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let cfg = crate::config::WorkerConfig {
            session_timeout_ms: 2_000,
            ..crate::config::WorkerConfig::default()
        };
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(cfg))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Self { deps, data, server }
    }

    fn calls_to(&self, function: &str) -> Vec<Value> {
        self.data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, p)| p.clone())
            .collect()
    }

    fn meta(&self) -> Value {
        self.data.lock().unwrap().meta.clone()
    }
}

fn completed(text: &str) -> Value {
    json!({
        "message": {
            "role": "assistant",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": "end",
            "usage": { "input": 412, "output": 31, "cache_read": 0, "cache_write": 0,
                       "cost_usd": 0.000_57 },
            "model": "claude-haiku-5-5",
            "provider": "anthropic",
            "timestamp": 3,
        },
        "provider": "anthropic",
        "model": "claude-haiku-5-5",
    })
}

fn untitled() -> Value {
    json!({ "session_id": "s_main", "title": "", "description": "", "metadata": {},
            "message_count": 3, "created_at": 1, "updated_at": 2 })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn titles_after_first_turn() {
    let fake = Fake::new(untitled()).await;
    let outcome = run(&fake.deps, &turn()).await;
    assert_eq!(
        outcome,
        Outcome::Written(Named {
            title: "How nextDelay backs off".into(),
            description: Some("What the webhook retry delay does, and its cap".into()),
        })
    );
    let completes = fake.calls_to("router::complete");
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0]["model"], "claude-haiku-5-5");
    let patches = fake.calls_to("session::patch-meta");
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0]["title"], "How nextDelay backs off");
    assert_eq!(patches[0]["set"]["title_by"], "harness");
    assert_eq!(
        patches[0]["description"],
        "What the webhook retry delay does, and its cap"
    );
    assert_eq!(patches[0]["set"]["description_by"], "agent");
    // The call's cost is in the conversation's daily usage row.
    let usage = fake
        .calls_to("state::set")
        .into_iter()
        .chain(fake.calls_to("harness::state::set"))
        .find(|p| p["key"].as_str().is_some_and(|k| k.contains("s_main")))
        .expect("a daily usage row");
    assert!(
        usage["value"]
            .to_string()
            .contains("anthropic::claude-haiku-5-5")
    );
}

/// With agent descriptions off, or a description already there, only the
/// title is written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_description_is_written_only_when_empty() {
    let mut meta = untitled();
    meta["description"] = json!("Webhook retries");
    let fake = Fake::new(meta).await;
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    let patch = &fake.calls_to("session::patch-meta")[0];
    assert!(patch.get("description").is_none());
    assert_eq!(fake.meta()["description"], "Webhook retries");

    let named = Named {
        title: "T".into(),
        description: Some("D".into()),
    };
    let off = super::patch(&named, &summary("", json!({})), false, 1);
    assert!(off.description.is_none());
    let manual = super::patch(
        &named,
        &summary("", json!({ "description_manual": true })),
        true,
        1,
    );
    assert!(manual.description.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skips_manual_title() {
    let mut meta = untitled();
    meta["title"] = json!("My webhook notes");
    meta["metadata"] = json!({ "title_manual": true, "title_by": "client" });
    let fake = Fake::new(meta).await;
    assert_eq!(run(&fake.deps, &turn()).await, Outcome::Skipped("named"));
    assert!(fake.calls_to("router::complete").is_empty());
    assert!(fake.calls_to("session::patch-meta").is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skips_agent_title() {
    for by in ["agent", "harness"] {
        let mut meta = untitled();
        meta["title"] = json!("Retry delays");
        meta["metadata"] = json!({ "title_by": by });
        let fake = Fake::new(meta).await;
        assert_eq!(
            run(&fake.deps, &turn()).await,
            Outcome::Skipped("named"),
            "{by}"
        );
        assert!(fake.calls_to("router::complete").is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replaces_client_title_once() {
    let mut meta = untitled();
    meta["title"] = json!("Read src/webhooks/retry.ts and tell me what…");
    meta["metadata"] = json!({ "title_by": "client" });
    let fake = Fake::new(meta).await;
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    assert_eq!(fake.meta()["title"], "How nextDelay backs off");
    assert_eq!(fake.meta()["metadata"]["title_by"], "harness");
    // Run again (a redelivered step): the harness's own title stays.
    assert_eq!(run(&fake.deps, &turn()).await, Outcome::Skipped("named"));
    assert_eq!(fake.calls_to("router::complete").len(), 1);
    // A later turn is not the first one.
    fake.data.lock().unwrap().meta["metadata"]["title_by"] = json!("client");
    let mut second = turn();
    second.turn_id = "t_2".into();
    assert_eq!(
        run(&fake.deps, &second).await,
        Outcome::Skipped("not the first turn")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failure_keeps_title() {
    let mut meta = untitled();
    meta["title"] = json!("Read src/webhooks/retry.ts…");
    meta["metadata"] = json!({ "title_by": "client" });
    let fake = Fake::new(meta.clone()).await;
    fake.data.lock().unwrap().complete = Some(Err("no provider".into()));
    assert!(matches!(run(&fake.deps, &turn()).await, Outcome::Failed(_)));
    assert!(fake.calls_to("session::patch-meta").is_empty());
    assert_eq!(fake.meta()["title"], "Read src/webhooks/retry.ts…");

    // An answer without a title, and an error message, write nothing either.
    fake.data.lock().unwrap().complete = Some(Ok(completed("Retry delays")));
    assert!(matches!(run(&fake.deps, &turn()).await, Outcome::Failed(_)));
    let mut errored = completed("");
    errored["message"]["stop_reason"] = json!("error");
    errored["message"]["error_message"] = json!("overloaded");
    fake.data.lock().unwrap().complete = Some(Ok(errored));
    assert_eq!(
        run(&fake.deps, &turn()).await,
        Outcome::Failed("overloaded".into())
    );
    assert!(fake.calls_to("session::patch-meta").is_empty());
    assert_eq!(fake.meta()["metadata"]["title_by"], "client");
}

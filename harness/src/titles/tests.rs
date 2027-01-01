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
fn a_file_goes_into_the_title_by_its_name() {
    let first = json!({ "entry_id": "u1", "message": { "role": "user", "timestamp": 1, "content": [
        { "type": "text", "text": "compare @attachment(id=\"a_1\") with the plan" },
        { "type": "file", "attachment_id": "a_1", "name": "report.pdf", "mime": "application/pdf", "size": 1 },
    ] } });
    let entries = entries(&[first, assistant("e_t_1_0_assistant", REPLY)]);
    for exchange in [first_exchange, latest_exchange] {
        let exchange = exchange(&entries, "t_1").unwrap();
        assert_eq!(exchange.first_message, "compare report.pdf with the plan");
    }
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

// Prevents: a conversation named after another session's message instead of
// what the person asked (held-messages §2).
#[test]
fn another_sessions_message_names_nothing() {
    let mut peer = user(
        "e_p1",
        "[notification] Message from Release checklist\n\nThe staging build is ready.",
    );
    peer["origin"] = json!({ "notification": true, "peer_message": { "v": 1 } });
    let path = entries(&[
        peer.clone(),
        user("e_u1", FIRST),
        assistant("e_t_1_1_assistant", REPLY),
    ]);
    assert_eq!(
        first_exchange(&path, "t_1").unwrap().first_message,
        FIRST.to_string()
    );
    assert_eq!(
        latest_exchange(&path, "t_1").unwrap().first_message,
        FIRST.to_string()
    );
    let alone = entries(&[peer, assistant("e_t_1_1_assistant", REPLY)]);
    assert_eq!(first_exchange(&alone, "t_1"), None);
}

// Prevents: a chat that another chat's agent started talking to losing its
// name: that message counts, sender or not, as it always did.
#[test]
fn a_sender_changes_no_name() {
    let mut first = user("e_u1", FIRST);
    let reply = assistant("e_t_1_1_assistant", REPLY);
    let without = entries(&[first.clone(), reply.clone()]);
    first["sender"] = json!({ "kind": "session", "session_id": "s_2", "title": "Other" });
    let with = entries(&[first, reply]);
    assert!(with[0].sender.is_some());
    let exchange = first_exchange(&with, "t_1");
    assert!(exchange.is_some());
    assert_eq!(exchange, first_exchange(&without, "t_1"));
    assert_eq!(
        latest_exchange(&with, "t_1"),
        latest_exchange(&without, "t_1")
    );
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

/// Conversations a person did not start are not named: imported or channel
/// ones (`external_source`) and automations.
#[test]
fn skips_external_and_automation_conversations() {
    assert!(wants_title(&summary("", json!({}))));
    assert!(!wants_title(&summary(
        "",
        json!({ "external_source": "codex" })
    )));
    assert!(!wants_title(&summary(
        "",
        json!({ "external_source": null })
    )));
    let automation = SessionSummary {
        kind: Some("automation".into()),
        ..summary("", json!({}))
    };
    assert!(!wants_title(&automation));
    for kind in ["user", "e2e"] {
        let person = SessionSummary {
            kind: Some(kind.into()),
            ..summary("", json!({}))
        };
        assert!(wants_title(&person), "{kind}");
    }
}

// ── the whole job, over a fake engine ──

#[derive(Default)]
struct Data {
    meta: Value,
    messages: Vec<Value>,
    /// What `router::complete` answers; `Err` fails the call.
    complete: Option<Result<Value, String>>,
    /// Answers taken before `complete`, one per call.
    queued: Vec<Result<Value, String>>,
    /// What `session::list` lists (the children).
    sessions: Vec<Value>,
    /// The `next_cursor` every `session::list` page carries.
    list_cursor: Option<String>,
    /// Applied to `meta` when `router::complete` is called (top-level keys,
    /// `metadata` merged): someone writing while the model answers.
    on_complete: Option<Value>,
    /// What the IDE worker answers about a branch; an error by its code.
    branch: Option<Result<Value, &'static str>>,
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
            NAME_BRANCH_FN => match self.branch.clone() {
                Some(Ok(answer)) => answer,
                Some(Err(code)) => return Err((code.into(), "no".into())),
                None => return Err(("function_not_found".into(), "no".into())),
            },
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
            "session::list" => {
                json!({ "sessions": self.sessions, "next_cursor": self.list_cursor })
            }
            "router::complete" if self.on_complete.is_some() => {
                let written = self.on_complete.take().unwrap_or_default();
                for (key, value) in written.as_object().into_iter().flatten() {
                    if key == "metadata" {
                        for (field, value) in value.as_object().into_iter().flatten() {
                            self.meta["metadata"][field] = value.clone();
                        }
                    } else {
                        self.meta[key] = value.clone();
                    }
                }
                self.calls.pop();
                return self.rpc(function, p);
            }
            "router::complete" if !self.queued.is_empty() => match self.queued.remove(0) {
                Ok(answer) => answer,
                Err(message) => return Err(("router/unavailable".into(), message)),
            },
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
    assert_eq!(
        patches[0]["set"]["harness_description_at_ms"],
        patches[0]["set"]["description_at_ms"]
    );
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

/// An answer without a title is asked once more; the log shows its stop
/// reason and length, never its text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_without_a_title_is_asked_again_once() {
    let fake = Fake::new(untitled()).await;
    fake.data.lock().unwrap().queued = vec![Ok(completed("Sure! Here is a title: Retry delays"))];
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    assert_eq!(fake.calls_to("router::complete").len(), 2);
    assert_eq!(fake.meta()["title"], "How nextDelay backs off");

    // Two answers without a title: the error says how the second ended.
    let fake = Fake::new(untitled()).await;
    let long = format!("No JSON here. pasted-secret-{}", "x".repeat(400));
    fake.data.lock().unwrap().complete = Some(Ok(completed(&long)));
    let Outcome::Failed(error) = run(&fake.deps, &turn()).await else {
        panic!("expected a failure");
    };
    assert_eq!(fake.calls_to("router::complete").len(), 2);
    assert_eq!(
        error,
        "the answer held no title (stop_reason End, 428 characters)"
    );
    assert!(fake.calls_to("session::patch-meta").is_empty());
}

/// The daily usage row counts only what a title call reports: a failed call
/// without usage, or an answer without usage, adds no row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_call_without_usage_adds_no_usage_row() {
    let rows = |fake: &Fake| {
        fake.data
            .lock()
            .unwrap()
            .state
            .keys()
            .filter(|(scope, _)| scope == crate::usage_daily::DAILY_SCOPE)
            .count()
    };
    let fake = Fake::new(untitled()).await;
    let mut errored = completed("");
    errored["message"]["stop_reason"] = json!("error");
    errored["message"]["error_message"] = json!("overloaded");
    errored["message"].as_object_mut().unwrap().remove("usage");
    fake.data.lock().unwrap().complete = Some(Ok(errored));
    assert_eq!(
        run(&fake.deps, &turn()).await,
        Outcome::Failed("overloaded".into())
    );
    assert_eq!(fake.calls_to("router::complete").len(), 2);
    assert_eq!(rows(&fake), 0, "a failed call without usage adds no row");

    let mut unreported = completed(ANSWER);
    unreported["message"]
        .as_object_mut()
        .unwrap()
        .remove("usage");
    fake.data.lock().unwrap().complete = Some(Ok(unreported));
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    assert_eq!(rows(&fake), 0, "an answer without usage adds no row");

    // A failed call that reports usage counts it.
    let fake = Fake::new(untitled()).await;
    let mut errored = completed("");
    errored["message"]["stop_reason"] = json!("error");
    errored["message"]["error_message"] = json!("overloaded");
    fake.data.lock().unwrap().queued = vec![Ok(errored)];
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    assert_eq!(rows(&fake), 1);
}

/// A rename while the model answers is seen by the re-read: nothing is
/// written. (A rename after that re-read is the known window.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rename_while_the_model_answers_is_kept() {
    let fake = Fake::new(untitled()).await;
    fake.data.lock().unwrap().on_complete = Some(json!({
        "title": "My retry notes",
        "metadata": { "title_manual": true, "title_by": "user" },
    }));
    assert_eq!(
        run(&fake.deps, &turn()).await,
        Outcome::Skipped("named meanwhile")
    );
    assert_eq!(fake.calls_to("router::complete").len(), 1);
    assert!(fake.calls_to("session::patch-meta").is_empty());
    assert_eq!(fake.meta()["title"], "My retry notes");
    assert_eq!(fake.meta()["metadata"]["title_manual"], true);

    // The refresh: a description written while the model answers stays.
    let fake = with_children(described(10, 10), "done").await;
    fake.data.lock().unwrap().on_complete = Some(json!({
        "description": "My notes on the checks",
        "metadata": { "description_by": "user", "description_manual": true,
                      "description_at_ms": 30 },
    }));
    assert_eq!(
        refresh(&fake.deps, &notified_turn()).await,
        Outcome::Skipped("changed meanwhile")
    );
    assert!(fake.calls_to("session::patch-meta").is_empty());
    assert_eq!(fake.meta()["description"], "My notes on the checks");
}

fn described(description_at_ms: i64, harness_at_ms: i64) -> Value {
    json!({ "session_id": "s_main", "title": "Three checks", "description": "Starting three sub-agents",
            "metadata": { "title_by": "harness", "description_by": "agent",
                          "description_at_ms": description_at_ms,
                          "harness_description_at_ms": harness_at_ms },
            "message_count": 6, "created_at": 1, "updated_at": 2 })
}

fn notified_turn() -> TurnRecord {
    let mut record = turn();
    record.turn_id = "t_2".into();
    record
}

const NOTIFIED_REPLY: &str =
    "All three sub-agents have finished: no TODOs, one lint finding, Node 26 ends 2029-04-30.";

async fn with_children(meta: Value, status: &str) -> Fake {
    let fake = Fake::new(meta).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.messages = vec![
            user("e_u1", FIRST),
            assistant("e_t_1_0_assistant", "Starting three sub-agents."),
            user("e_fire_1", "[notification] child Lint finished"),
            assistant("e_t_2_0_assistant", NOTIFIED_REPLY),
        ];
        data.sessions = vec![json!({ "session_id": "s_child", "status": status,
            "metadata": { "parent_session_id": "s_main", "parent_turn_id": "t_1" } })];
    }
    fake
}

#[test]
fn only_the_harness_s_own_description_is_refreshed() {
    let summary = |description_at_ms: i64, extra: Value| {
        let mut meta = described(description_at_ms, 10);
        for (key, value) in extra.as_object().unwrap() {
            meta["metadata"][key] = value.clone();
        }
        serde_json::from_value::<SessionSummary>(meta).unwrap()
    };
    assert!(harness_description(&summary(10, json!({}))));
    assert!(
        !harness_description(&summary(20, json!({}))),
        "the agent wrote one since"
    );
    assert!(!harness_description(&summary(
        10,
        json!({ "description_manual": true })
    )));
    assert!(!harness_description(&summary(
        10,
        json!({ "description_by": "user" })
    )));
    assert!(!harness_description(&summary(
        10,
        json!({ "title_by": "agent" })
    )));
    let mut stampless = summary(10, json!({}));
    stampless
        .metadata
        .as_mut()
        .unwrap()
        .remove("harness_description_at_ms");
    assert!(
        !harness_description(&stampless),
        "written before the stamp existed"
    );
}

#[test]
fn the_latest_exchange_is_the_first_message_and_this_turn_s_reply() {
    let list = entries(&[
        user("e_u1", FIRST),
        assistant("e_t_1_0_assistant", "Starting three sub-agents."),
        user("e_fire_1", "[notification] child Lint finished"),
        assistant("e_t_2_0_assistant", NOTIFIED_REPLY),
    ]);
    let exchange = latest_exchange(&list, "t_2").unwrap();
    assert_eq!(exchange.first_message, FIRST);
    assert_eq!(exchange.reply, NOTIFIED_REPLY);
    assert_eq!(
        latest_exchange(&list, "t_1").unwrap().reply,
        "Starting three sub-agents."
    );
    assert!(latest_exchange(&list, "t_3").is_none());
}

/// The first terminal turn after the subagents rewrites the harness's
/// description once, from that turn's reply; the old one goes to the history.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_description_is_refreshed_once_after_the_subagents() {
    let fake = with_children(described(10, 10), "done").await;
    assert!(matches!(
        refresh(&fake.deps, &notified_turn()).await,
        Outcome::Written(_)
    ));
    let completes = fake.calls_to("router::complete");
    assert_eq!(completes.len(), 1);
    let asked = completes[0]["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(asked.contains(NOTIFIED_REPLY), "{asked}");
    let patches = fake.calls_to("session::patch-meta");
    assert_eq!(patches.len(), 1);
    assert_eq!(
        patches[0]["description"],
        "What the webhook retry delay does, and its cap"
    );
    assert!(patches[0].get("title").is_none(), "the title stays");
    assert_eq!(patches[0]["set"]["description_by"], "agent");
    assert_eq!(
        patches[0]["set"]["description_history"],
        json!([{ "text": "Starting three sub-agents", "by": "agent", "at_ms": 10 }])
    );
    assert!(patches[0]["set"].get("harness_description_at_ms").is_none());
    // Once: the description moved past the title job's stamp.
    assert_eq!(
        refresh(&fake.deps, &notified_turn()).await,
        Outcome::Skipped("not the harness's description")
    );
    assert_eq!(fake.calls_to("router::complete").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_refresh_while_a_subagent_works_or_someone_wrote_one() {
    let fake = with_children(described(10, 10), "working").await;
    assert_eq!(
        refresh(&fake.deps, &notified_turn()).await,
        Outcome::Skipped("a subagent is working")
    );
    let mut manual = described(30, 10);
    manual["description"] = json!("My notes on the checks");
    manual["metadata"]["description_by"] = json!("user");
    manual["metadata"]["description_manual"] = json!(true);
    let fake_manual = with_children(manual, "done").await;
    assert_eq!(
        refresh(&fake_manual.deps, &notified_turn()).await,
        Outcome::Skipped("not the harness's description")
    );
    let fake_none = with_children(described(10, 10), "done").await;
    fake_none.data.lock().unwrap().sessions.clear();
    assert_eq!(
        refresh(&fake_none.deps, &notified_turn()).await,
        Outcome::Skipped("no subagents")
    );
    for fake in [&fake, &fake_manual, &fake_none] {
        assert!(fake.calls_to("router::complete").is_empty());
        assert!(fake.calls_to("session::patch-meta").is_empty());
    }
}

// ── the usage answer's titles (W1.9), over the same fake ──

/// One `session::list` page, whatever is missing: a deleted conversation's
/// title reads null instead of walking every page of roots.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn root_summaries_read_one_page() {
    let fake = Fake::new(untitled()).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.sessions = vec![
            json!({ "session_id": "s_a", "title": "Retry policy" }),
            json!({ "session_id": "s_b", "title": "Other" }),
        ];
        data.list_cursor = Some("c_more".into());
    }
    let wanted = ["s_a", "s_gone"].map(String::from).into_iter().collect();
    let found = fake
        .deps
        .session()
        .await
        .root_summaries(&wanted)
        .await
        .unwrap();
    assert_eq!(found.keys().collect::<Vec<_>>(), ["s_a"]);
    assert_eq!(found["s_a"].title, "Retry policy");
    let lists = fake.calls_to("session::list");
    assert_eq!(
        lists.len(),
        1,
        "one page, even with a cursor and an id missing"
    );
    assert_eq!(lists[0]["limit"], crate::clients::session::ROOT_PAGE);
    assert_eq!(lists[0]["roots"], true);
    assert!(lists[0].get("cursor").is_none());
}

// Prevents: a chat that only ever answers in JSON, named by the person, whose
// branch keeps `chat-1a2b3c4d`.
#[tokio::test]
async fn a_chat_that_answers_in_json_has_its_branch_named_too() {
    let fake = Fake::new(json!({ "session_id": "s_main", "title": "Retry delays",
        "metadata": { "title_by": "client", "title_manual": true,
            "fs_scope": { "root": "/w/shop.chat-1a2b3c4d" } } }))
    .await;
    let renamed = json!({ "branch": "retry-delays", "renamed": true });
    fake.data.lock().unwrap().branch = Some(Ok(renamed));
    let mut record = turn();
    record.options.output = crate::types::output::OutputContract::Json { schema: None };
    after_turn(&fake.deps, &record, true);
    for _ in 0..200 {
        if !fake.calls_to(NAME_BRANCH_FN).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);
}

// Prevents: the IDE worker asked after every turn of every chat, or for a title
// that is only the beginning of the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chats_branch_is_named_once_after_its_title() {
    let meta = |title: &str, by: &str| {
        json!({ "session_id": "s_main", "title": title, "description": "",
            "metadata": { "title_by": by, "fs_scope": { "root": "/w/shop.chat-1a2b3c4d" } } })
    };
    let fake = Fake::new(meta("Retry delays", "agent")).await;
    let renamed = json!({ "branch": "retry-delays", "renamed": true });
    fake.data.lock().unwrap().branch = Some(Ok(renamed));
    name_branch(&fake.deps, "s_main").await;
    let asked = json!({ "path": "/w/shop.chat-1a2b3c4d", "title": "Retry delays" });
    assert_eq!(fake.calls_to(NAME_BRANCH_FN), [asked]);
    name_branch(&fake.deps, "s_main").await;
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);
    // In the worktree it moves to later it has another branch.
    fake.data.lock().unwrap().meta["metadata"]["fs_scope"]["root"] = json!("/w/shop.chat-5e6f7a8b");
    for _ in 0..2 {
        name_branch(&fake.deps, "s_main").await;
    }
    let asked = fake.calls_to(NAME_BRANCH_FN);
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["path"], "/w/shop.chat-5e6f7a8b");

    // A side chat works on its chat's branch, which is not called after it.
    let mut side = meta("Why is this slow?", "agent");
    side["metadata"]["side_chat_of"] = json!("s_other");
    let fake = Fake::new(side).await;
    name_branch(&fake.deps, "s_main").await;
    assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());

    // The person's own, over the console's provisional one.
    let mut own = meta("Retry delays", "client");
    own["metadata"]["title_manual"] = json!(true);
    let fake = Fake::new(own).await;
    name_branch(&fake.deps, "s_main").await;
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);

    // One that works in no worktree is not asked about again either.
    let fake = Fake::new(meta("Retry delays", "harness")).await;
    fake.data.lock().unwrap().branch = Some(Err("S210"));
    for _ in 0..2 {
        name_branch(&fake.deps, "s_main").await;
    }
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);

    // An IDE worker that is not there, or not new enough: perhaps later.
    let fake = Fake::new(meta("Retry delays", "harness")).await;
    for _ in 0..2 {
        name_branch(&fake.deps, "s_main").await;
    }
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 2);
    // Once the harness knows that nobody has the function, nobody is asked.
    let mut known = crate::discovery::snapshot_of(Vec::new());
    known.generation = 1;
    *fake.deps.functions.write().await = Arc::new(known);
    name_branch(&fake.deps, "s_main").await;
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 2);

    let fake = Fake::new(meta("Read src/webhooks", "client")).await;
    name_branch(&fake.deps, "s_main").await;
    let fake2 = Fake::new(
        json!({ "session_id": "s_main", "title": "Retry delays", "description": "",
        "metadata": { "title_by": "agent" } }),
    )
    .await;
    name_branch(&fake2.deps, "s_main").await;
    assert!(fake.calls_to(NAME_BRANCH_FN).is_empty() && fake2.calls_to(NAME_BRANCH_FN).is_empty());
}

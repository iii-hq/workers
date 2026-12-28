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
const ANSWER: &str = "{\"title\": \"How nextDelay backs off\"}";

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
    let exchange = first_exchange(&entries, "t_1").unwrap();
    assert_eq!(exchange.first_message, "compare report.pdf with the plan");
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

// Prevents: a conversation that keeps its provisional title for good because
// its first turn was stopped or failed after the agent had begun to write.
#[test]
fn a_stopped_or_failed_turn_is_not_the_first_completed_one() {
    let ending = |entry_id: &str, text: &str, stop: &str| {
        let mut entry = assistant(entry_id, text);
        entry["message"]["stop_reason"] = json!(stop);
        entry
    };
    for stop in ["aborted", "error", "function_call"] {
        let path = entries(&[
            user("e_u1", FIRST),
            assistant("e_t_1_0_assistant", "Steered on after this."),
            ending("e_t_1_1_assistant", "Reading", stop),
            user("e_u2", "Go on"),
            assistant("e_t_2_0_assistant", REPLY),
        ]);
        assert_eq!(
            first_exchange(&path, "t_2"),
            Some(Exchange {
                first_message: FIRST.into(),
                reply: REPLY.into()
            }),
            "{stop}"
        );
    }
    // A stop or a failure right after a whole reply leaves only its notice; a
    // harness that died leaves a reply still marked as streaming.
    for notice in ["e_t_1_stopped", "e_t_1_error"] {
        let path = entries(&[
            user("e_u1", FIRST),
            assistant("e_t_1_0_assistant", "Reading it."),
            json!({ "entry_id": notice }),
            assistant("e_t_2_0_assistant", REPLY),
        ]);
        assert_eq!(
            first_exchange(&path, "t_2").unwrap().reply,
            REPLY,
            "{notice}"
        );
    }
    let mut cut_off = assistant("e_t_1_0_assistant", "Reading");
    cut_off["message"]["streaming"] = json!(true);
    let path = entries(&[
        user("e_u1", FIRST),
        cut_off,
        assistant("e_t_2_0_assistant", REPLY),
    ]);
    assert_eq!(first_exchange(&path, "t_2").unwrap().reply, REPLY);
    // Two stopped ones, then a completed one; the turn after it names nothing.
    let mut path = vec![
        user("e_u1", FIRST),
        ending("e_t_1_0_assistant", "Reading", "aborted"),
        ending("e_t_2_0_assistant", "Reading", "error"),
        assistant("e_t_3_0_assistant", REPLY),
    ];
    assert_eq!(first_exchange(&entries(&path), "t_3").unwrap().reply, REPLY);
    // The next turn may have begun, or even ended, when the job reads.
    path.push(assistant("e_t_4_0_assistant", "60 s."));
    assert_eq!(first_exchange(&entries(&path), "t_3").unwrap().reply, REPLY);
    assert_eq!(first_exchange(&entries(&path), "t_4"), None);
    // A completed turn that wrote no message of its own is not the first either.
    assert_eq!(first_exchange(&entries(&path), "t_5"), None);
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
    let alone = entries(&[peer, assistant("e_t_1_1_assistant", REPLY)]);
    assert_eq!(first_exchange(&alone, "t_1"), None);
}

#[test]
fn the_answer_is_read_and_cut() {
    let named = Some(Named {
        title: "How nextDelay backs off".into(),
    });
    assert_eq!(
        parse(&format!("Here you go:\n```json\n{ANSWER}\n```")),
        named
    );
    // A model that still writes a description names the conversation too.
    for description in [json!("What the webhook retry delay does"), Value::Null] {
        let answer = json!({ "title": "How nextDelay backs off", "description": description });
        assert_eq!(parse(&answer.to_string()), named, "{answer}");
    }
    let named = parse(&format!("{{\"title\": \"\\\"{}.\\\"\"}}", "a".repeat(90))).unwrap();
    assert_eq!(named.title.chars().count(), MAX_TITLE_CHARS);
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
    /// What `session::list` lists.
    sessions: Vec<Value>,
    /// The `next_cursor` every `session::list` page carries.
    list_cursor: Option<String>,
    /// Applied to `meta` when `router::complete` is called (top-level keys,
    /// `metadata` merged): someone writing while the model answers.
    on_complete: Option<Value>,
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
        })
    );
    let completes = fake.calls_to("router::complete");
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0]["model"], "claude-haiku-5-5");
    let patches = fake.calls_to("session::patch-meta");
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0]["title"], "How nextDelay backs off");
    assert_eq!(patches[0]["set"], json!({ "title_by": "harness" }));
    assert!(patches[0].get("description").is_none(), "{}", patches[0]);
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

/// A description the model still answers is not written, and an old one stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_title_is_written() {
    let mut meta = untitled();
    meta["description"] = json!("Webhook retries");
    let fake = Fake::new(meta).await;
    fake.data.lock().unwrap().complete = Some(Ok(completed(
        "{\"title\": \"How nextDelay backs off\", \"description\": \"The retry delay\"}",
    )));
    assert!(matches!(
        run(&fake.deps, &turn()).await,
        Outcome::Written(_)
    ));
    let patch = &fake.calls_to("session::patch-meta")[0];
    assert!(patch.get("description").is_none(), "{patch}");
    assert_eq!(patch["set"], json!({ "title_by": "harness" }));
    assert_eq!(fake.meta()["description"], "Webhook retries");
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
        Outcome::Skipped("not the first completed turn")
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

//! Titles from the first message: the rules pure, and the whole job over an
//! isolated SDK transport (a fake engine with a session store,
//! `router::title` and state). No live engine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message as Frame;

use super::*;
use crate::types::turn::TurnStatus;

const FIRST: &str = "Read src/webhooks/retry.ts and tell me what nextDelay does";
const REPLY: &str =
    "`nextDelay` doubles the delay per attempt, capped at 60 s (src/webhooks/retry.ts:47-51).";
const TITLE: &str = "How nextDelay backs off";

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

#[test]
fn a_file_goes_into_the_title_by_its_name() {
    let first = json!({ "entry_id": "u1", "message": { "role": "user", "timestamp": 1, "content": [
        { "type": "text", "text": "compare @attachment(id=\"a_1\") with the plan" },
        { "type": "file", "attachment_id": "a_1", "name": "report.pdf", "mime": "application/pdf", "size": 1 },
    ] } });
    let entries = entries(&[first, assistant("e_t_1_0_assistant", REPLY)]);
    assert_eq!(
        first_message(&entries).as_deref(),
        Some("compare report.pdf with the plan")
    );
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
fn the_first_message_with_text_counts() {
    let path = entries(&[
        user("e_u0", "/compact"),
        user("e_u1", "  "),
        user("e_u2", FIRST),
        assistant("e_t_1_1_assistant", REPLY),
        user("e_u3", "And the cap?"),
    ]);
    assert_eq!(first_message(&path).as_deref(), Some(FIRST));
    assert_eq!(first_message(&entries(&[user("e_u1", "  ")])), None);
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
    assert_eq!(first_message(&path).as_deref(), Some(FIRST));
    let alone = entries(&[peer, assistant("e_t_1_1_assistant", REPLY)]);
    assert_eq!(first_message(&alone), None);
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
    assert_eq!(first_message(&with).as_deref(), Some(FIRST));
    assert_eq!(first_message(&with), first_message(&without));
}

#[test]
fn skips_subagents_and_side_chats() {
    for key in ["side_chat_of", "parent_session_id"] {
        for title_by in ["client", "agent"] {
            let child = summary("", json!({ key: "s_root", "title_by": title_by }));
            assert!(!wants_title(&child) && !may_replace(&child), "{key}");
        }
    }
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
    // An attached one, whose client asks for a title.
    assert!(wants_title(&summary(
        "app · Dec 11",
        json!({ "external_source": "acp-opencode", "title_by": "client" })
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
    /// What `router::title` answers; `Err` is the error's code.
    written: Option<Result<Value, String>>,
    /// What `session::list` lists.
    sessions: Vec<Value>,
    /// The `next_cursor` every `session::list` page carries.
    list_cursor: Option<String>,
    /// Applied to `meta` when `router::title` is called (top-level keys,
    /// `metadata` merged): someone writing while the model answers.
    on_write: Option<Value>,
    /// What the IDE worker answers about a branch; an error by its code.
    branch: Option<Result<Value, &'static str>>,
    state: BTreeMap<(String, String), Value>,
    calls: Vec<(String, Value)>,
    /// What `secrets` keeps.
    private: Option<&'static str>,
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
            "session::get" => {
                let other = |chat: &&Value| {
                    chat["session_id"] == p["session_id"] && p["session_id"] != "s_main"
                };
                let meta = self.sessions.iter().find(other).unwrap_or(&self.meta);
                json!({ "meta": meta })
            }
            NAME_BRANCH_FN => match self.branch.clone() {
                Some(Ok(answer)) => answer,
                Some(Err(code)) => return Err((code.into(), "no".into())),
                None => return Err(("function_not_found".into(), "no".into())),
            },
            "session::messages" => json!({ "messages": self.messages }),
            "session::patch-meta"
                if p["expected_title"].is_string() && p["expected_title"] != self.meta["title"] =>
            {
                json!({ "meta": self.meta })
            }
            "session::patch-meta" => {
                for key in p["unset"].as_array().into_iter().flatten() {
                    let key = key.as_str().unwrap();
                    self.meta["metadata"].as_object_mut().unwrap().remove(key);
                }
                for key in ["title", "description"] {
                    if let Some(value) = p.get(key) {
                        self.meta[key] = value.clone();
                    }
                }
                for key in p["unset"].as_array().into_iter().flatten() {
                    let key = key.as_str().unwrap();
                    self.meta["metadata"].as_object_mut().unwrap().remove(key);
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
            "router::title" if self.on_write.is_some() => {
                let written = self.on_write.take().unwrap_or_default();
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
            "router::title" => match self.written.clone() {
                Some(Ok(answer)) => answer,
                Some(Err(code)) => return Err((code, "no title".into())),
                None => Value::Null,
            },
            "secrets::form::scrub" => crate::private_form::tests::scrubbed(p, self.private),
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
            written: Some(Ok(written(TITLE))),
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

fn written(title: &str) -> Value {
    json!({ "title": title, "model": "openai-codex::codex/gpt-6-luna",
            "usage": { "input": 412, "output": 31, "cost_usd": 0.000_57 } })
}

fn provisional() -> Value {
    let mut meta = untitled();
    meta["title"] = json!("Read src/webhooks/retry.ts and tell me what…");
    meta["metadata"] = json!({ "title_by": "client" });
    meta
}

fn untitled() -> Value {
    json!({ "session_id": "s_main", "title": "", "description": "", "metadata": {},
            "message_count": 3, "created_at": 1, "updated_at": 2 })
}

fn title(text: &str) -> Outcome {
    Outcome::Written(text.into())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_is_named_once_from_its_first_message() {
    for meta in [untitled(), provisional()] {
        let words = meta["title"].clone();
        let fake = Fake::new(meta).await;
        assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));
        assert_eq!(
            fake.calls_to("router::title"),
            [json!({ "kind": "chat", "text": FIRST })]
        );
        let patches = fake.calls_to("session::patch-meta");
        // Before them, a client's title is noted as provisional.
        let [.., mark, stored] = patches.as_slice() else {
            panic!("{patches:?}")
        };
        assert!(mark["set"][WRITING_AT].is_i64());
        assert_eq!(
            *stored,
            json!({ "session_id": "s_main", "title": TITLE, "expected_title": words,
                    "set": { "title_by": "harness" }, "unset": [WRITING_AT, LEFT], "touch": false })
        );
        assert_eq!(fake.meta()["metadata"], json!({ "title_by": "harness" }));
        // The next message: the title stays, and nothing is asked.
        assert_eq!(run(&fake.deps, "s_main").await, Outcome::Skipped("named"));
        assert_eq!(fake.calls_to("router::title").len(), 1);
        assert!(fake.calls_to("router::complete").is_empty());
    }
}

/// Prevents: a chat called "Continue the chat", because the model that names it
/// sees only the id of the one it goes on with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_goes_on_with_another_is_named_with_that_name_in_sight() {
    let fake = Fake::new(untitled()).await;
    let chat = |id: &str, title: &str, metadata: Value| {
        let mut chat = untitled();
        chat["session_id"] = json!(id);
        chat["title"] = json!(title);
        chat["metadata"] = metadata;
        chat
    };
    let said = r#"Go on with @session(id="s_dark"), not with @session(id="s_new") or @session(id="s_main")."#;
    {
        let mut data = fake.data.lock().unwrap();
        data.sessions = vec![
            chat("s_dark", "Dark \"mode\" by the system", json!({})),
            // Only its opening words: they say nothing yet.
            chat("s_new", "Hello there", json!({ "title_by": "client" })),
        ];
        data.messages = vec![user("e_u1", said)];
    }
    assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));
    let asked = r#"Go on with the chat "Dark \"mode\" by the system", not with @session(id="s_new") or @session(id="s_main")."#;
    assert_eq!(
        fake.calls_to("router::title"),
        [json!({ "kind": "chat", "text": asked })]
    );
}

/// Prevents: a key from another chat's title, or a part of it where that is
/// shortened, sent to the model that names this one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_name_of_another_chat_comes_without_a_private_value() {
    use crate::private_form::tests::KEY;
    for (theirs, told) in [
        (format!("Pay with {KEY}"), "Pay with [private]".to_string()),
        (
            format!("{} {KEY}", "x".repeat(50)),
            format!("{} [private]", "x".repeat(50)),
        ),
    ] {
        let fake = Fake::new(untitled()).await;
        {
            let mut other = untitled();
            (other["session_id"], other["title"]) = (json!("s_pay"), json!(theirs));
            let mut data = fake.data.lock().unwrap();
            (data.sessions, data.private) = (vec![other], Some(KEY));
            data.messages = vec![user("e_u1", r#"Go on with @session(id="s_pay")"#)];
        }
        assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));
        let asked = fake.calls_to("router::title")[0]["text"].to_string();
        assert!(asked.contains(&told), "{asked}");
        assert!(!asked.contains("qy_"), "{asked}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_somebody_gave_stays() {
    for metadata in [
        json!({ "title_manual": true, "title_by": "client" }),
        json!({ "title_by": "agent" }),
        json!({ "title_by": "harness" }),
    ] {
        let mut meta = untitled();
        meta["title"] = json!("Retry delays");
        meta["metadata"] = metadata.clone();
        let fake = Fake::new(meta).await;
        assert_eq!(
            run(&fake.deps, "s_main").await,
            Outcome::Skipped("named"),
            "{metadata}"
        );
        assert!(fake.calls_to("router::title").is_empty());
    }
}

/// Nothing can write now, or the router is older than `router::title`: the
/// opening words stay provisional, and the next message tries again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_model_the_next_message_tries_again() {
    for code in ["router/no_model", "function_not_found"] {
        let fake = Fake::new(provisional()).await;
        fake.data.lock().unwrap().written = Some(Err(code.into()));
        assert!(matches!(
            run(&fake.deps, "s_main").await,
            Outcome::Failed(_)
        ));
        assert_eq!(fake.meta()["title"], provisional()["title"]);
        assert_eq!(fake.meta()["metadata"]["title_by"], "client");
        assert!(fake.meta()["metadata"].get(WRITING_AT).is_none());
        fake.data.lock().unwrap().written = Some(Ok(written(TITLE)));
        assert_eq!(run(&fake.deps, "s_main").await, title(TITLE), "{code}");
        assert_eq!(fake.meta()["metadata"], json!({ "title_by": "harness" }));
    }
}

/// An older client renames without a mark, between two messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rename_after_a_failed_title_is_kept() {
    let fake = Fake::new(provisional()).await;
    fake.data.lock().unwrap().written = Some(Err("router/no_model".into()));
    assert!(matches!(
        run(&fake.deps, "s_main").await,
        Outcome::Failed(_)
    ));
    {
        let mut data = fake.data.lock().unwrap();
        data.meta["title"] = json!("My retry notes");
        data.written = Some(Ok(written(TITLE)));
    }
    assert_eq!(run(&fake.deps, "s_main").await, Outcome::Skipped("named"));
    assert_eq!(fake.meta()["title"], "My retry notes");
}

/// A model that answers without a title would do so again: the opening words
/// become the title.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rename_of_the_agents_name_is_kept() {
    let fake = Fake::new(provisional()).await;
    fake.data.lock().unwrap().on_write = Some(json!({
        "title": "My retry notes",
        "metadata": { "title_by": "agent", LEFT: "retry.ts" },
    }));
    assert_eq!(
        run(&fake.deps, "s_main").await,
        Outcome::Skipped("named meanwhile")
    );
    assert_eq!(fake.meta()["title"], "My retry notes");
}

#[test]
fn a_clients_opening_words_are_told_from_a_name() {
    let mention = "#file(/work/app/retry.ts:1-9) explain it";
    for (title, text, opening) in [
        ("Read src/webhooks/retry.ts and…", FIRST, true),
        ("Fix the login", "Fix\n the  login", true),
        ("@retry.ts:1-9 explain it", mention, true),
        ("Ask @KAN-12", "Ask @kanban(id=\"6ac4\")", true),
        ("Webhook retry delays", FIRST, false),
        ("Read src", FIRST, false),
        ("Retry…", FIRST, false),
        ("Mail @ana", "Mail @ana about it", false),
        ("🚀", FIRST, false),
    ] {
        assert_eq!(opens(title, text), opening, "{title}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_from_before_this_harness_is_kept() {
    let picture = json!({ "entry_id": "e_u2", "message": {
        "role": "user", "content": [], "timestamp": 3 } });
    for (name, second, outcome) in [
        (
            "Webhook retry delays",
            Some(user("e_u2", "And the tests?")),
            Outcome::Skipped("named"),
        ),
        (
            "Webhook retry delays",
            Some(picture),
            Outcome::Skipped("named"),
        ),
        // Still the opening words: nobody named this one.
        (
            "Read src/webhooks/retry.ts and…",
            Some(user("e_u2", "And the tests?")),
            title(TITLE),
        ),
        // It began with a picture, before the harness noted anything.
        (
            "New chat",
            Some(user("e_u2", "And the tests?")),
            title(TITLE),
        ),
        // The first message: a client's words, however it shortened them.
        ("retry.ts", None, title(TITLE)),
    ] {
        let mut meta = provisional();
        meta["title"] = json!(name);
        let fake = Fake::new(meta).await;
        fake.data.lock().unwrap().messages.extend(second);
        assert_eq!(run(&fake.deps, "s_main").await, outcome, "{name}");
        if outcome == Outcome::Skipped("named") {
            assert_eq!(fake.meta()["title"], name);
            assert!(fake.calls_to("router::title").is_empty());
            // The next message changes nothing either.
            assert_eq!(run(&fake.deps, "s_main").await, outcome);
            assert_eq!(fake.meta()["title"], name);
            assert!(fake.calls_to("router::title").is_empty());
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_that_begins_with_a_picture_is_named_by_the_first_text() {
    let mut meta = provisional();
    meta["title"] = json!("New chat");
    let fake = Fake::new(meta).await;
    let text = std::mem::replace(
        &mut fake.data.lock().unwrap().messages,
        vec![json!({ "entry_id": "e_u0", "message": {
            "role": "user", "content": [], "timestamp": 1 } })],
    );
    assert!(matches!(
        run(&fake.deps, "s_main").await,
        Outcome::Skipped("no message to name it after")
    ));
    fake.data.lock().unwrap().messages.extend(text);
    assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_answer_settles_the_opening_words() {
    for (meta, words) in [
        (
            provisional(),
            "Read src/webhooks/retry.ts and tell me what…",
        ),
        (untitled(), FIRST),
    ] {
        let fake = Fake::new(meta).await;
        fake.data.lock().unwrap().written = Some(Err("router/bad_answer".into()));
        assert_eq!(run(&fake.deps, "s_main").await, title(words));
        assert_eq!(fake.meta()["metadata"]["title_by"], "harness");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rename_while_the_model_answers_is_kept() {
    // The second is an older client's: the chat keeps its provisional mark.
    for metadata in [json!({ "title_manual": true }), json!({})] {
        let fake = Fake::new(provisional()).await;
        fake.data.lock().unwrap().on_write =
            Some(json!({ "title": "My retry notes", "metadata": metadata }));
        assert_eq!(
            run(&fake.deps, "s_main").await,
            Outcome::Skipped("named meanwhile")
        );
        // The next message changes nothing either.
        assert_eq!(run(&fake.deps, "s_main").await, Outcome::Skipped("named"));
        assert_eq!(fake.calls_to("router::title").len(), 1);
        assert_eq!(fake.meta()["title"], "My retry notes");
        assert!(fake.meta()["metadata"].get(WRITING_AT).is_none());
    }
}

/// The agent's own name only fills in when nothing better came.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_the_agent_gave_meanwhile_gives_way_to_a_title_only() {
    let agent = json!({ "title": "retry.ts",
        "metadata": { "title_by": "agent", LEFT: "retry.ts" } });
    let fake = Fake::new(provisional()).await;
    fake.data.lock().unwrap().on_write = Some(agent.clone());
    assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));

    let fake = Fake::new(provisional()).await;
    {
        let mut data = fake.data.lock().unwrap();
        data.on_write = Some(agent);
        data.written = Some(Err("router/bad_answer".into()));
    }
    assert_eq!(
        run(&fake.deps, "s_main").await,
        Outcome::Skipped("named meanwhile")
    );
    assert_eq!(fake.meta()["title"], "retry.ts");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_counts_in_the_daily_usage_when_its_cost_is_known() {
    let rows = |fake: &Fake| {
        let data = fake.data.lock().unwrap();
        data.state
            .iter()
            .filter(|((scope, _), _)| scope == crate::usage_daily::DAILY_SCOPE)
            .map(|(_, row)| row.to_string())
            .collect::<Vec<_>>()
    };
    let fake = Fake::new(untitled()).await;
    run(&fake.deps, "s_main").await;
    let counted = rows(&fake);
    assert_eq!(counted.len(), 1);
    assert!(counted[0].contains("openai-codex::codex/gpt-6-luna"));

    let fake = Fake::new(untitled()).await;
    let mut unreported = written(TITLE);
    unreported.as_object_mut().unwrap().remove("usage");
    fake.data.lock().unwrap().written = Some(Ok(unreported));
    assert_eq!(run(&fake.deps, "s_main").await, title(TITLE));
    assert!(rows(&fake).is_empty());
}

async fn again(fake: &Fake) -> Result<regenerate::Status, String> {
    let request = regenerate::RegenerateTitleRequest {
        session_id: "s_main".into(),
    };
    regenerate::handle(&fake.deps, request)
        .await
        .map(|answer| answer.status)
        .map_err(|error| error.rejected_code().unwrap_or_default())
}

fn renamed() -> Value {
    let mut meta = untitled();
    meta["title"] = json!("My notes");
    meta["metadata"] = json!({ "title_manual": true, "project_id": "prj_1" });
    meta
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_is_written_again_from_the_whole_conversation() {
    let fake = Fake::new(renamed()).await;
    assert_eq!(again(&fake).await, Ok(regenerate::Status::Renamed));
    let asked = &fake.calls_to("router::title")[0];
    assert_eq!(asked["previous_title"], "My notes");
    assert_eq!(asked["scope"], json!(["project:prj_1"]));
    let text = asked["text"].as_str().unwrap();
    assert!(text.starts_with("USER:\nRead src/webhooks") && text.contains(REPLY));
    assert_eq!(fake.meta()["title"], TITLE);
    assert!(fake.meta()["metadata"].get(WRITING_AT).is_none());

    // The same title again: nothing changes.
    let before = fake.meta();
    assert_eq!(again(&fake).await, Ok(regenerate::Status::Unchanged));
    assert_eq!(fake.meta(), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rename_while_a_title_is_written_again_wins() {
    let fake = Fake::new(renamed()).await;
    fake.data.lock().unwrap().on_write = Some(json!({ "title": "Webhooks" }));
    assert_eq!(again(&fake).await, Ok(regenerate::Status::Superseded));
    assert_eq!(fake.meta()["title"], "Webhooks");
    assert!(fake.meta()["metadata"].get(WRITING_AT).is_none());
}

/// "Title kept" settles a provisional title: the next message leaves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_provisional_title_that_still_fits_is_settled() {
    let fake = Fake::new(provisional()).await;
    let words = provisional()["title"].as_str().unwrap().to_string();
    fake.data.lock().unwrap().written = Some(Ok(written(&words)));
    assert_eq!(again(&fake).await, Ok(regenerate::Status::Unchanged));
    assert_eq!(fake.meta()["metadata"], json!({ "title_by": "harness" }));
    assert_eq!(run(&fake.deps, "s_main").await, Outcome::Skipped("named"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn why_there_is_no_new_title_is_said() {
    let fake = Fake::new(renamed()).await;
    for code in ["router/no_model", "router/bad_answer", "function_not_found"] {
        fake.data.lock().unwrap().written = Some(Err(code.into()));
        assert_eq!(again(&fake).await, Err("no_title".into()), "{code}");
        assert_eq!(fake.meta(), renamed(), "{code}");
    }
    {
        let _running = fake.deps.titling.enter("s_main");
        assert_eq!(again(&fake).await, Err("title_running".into()));
    }
    fake.data.lock().unwrap().messages.clear();
    assert_eq!(again(&fake).await, Err("no_messages".into()));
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

impl Fake {
    fn turn_status(&self, status: TurnStatus) -> crate::types::turn::TurnRecord {
        let mut record = crate::types::turn::tests::record();
        record.session_id = "s_main".into();
        record.status = status;
        let key = (crate::state::TURN_SCOPE.into(), record.session_id.clone());
        self.data.lock().unwrap().state.insert(key, json!(record));
        record
    }

    async fn finished(meta: Value) -> Self {
        let fake = Self::new(meta).await;
        fake.turn_status(TurnStatus::Completed);
        fake
    }

    async fn worktree(foreign: bool) -> Self {
        let mut meta = provisional();
        meta["metadata"]["fs_scope"] = json!({ "root": "/w/shop.chat-1a2b3c4d" });
        if foreign {
            meta["harness"] = json!("acp-fake");
        }
        let fake = Self::new(meta).await;
        let mut known = crate::discovery::snapshot_of(Vec::new());
        known.generation = 1;
        known.internal_ids.insert(NAME_BRANCH_FN.into());
        *fake.deps.functions.write().await = Arc::new(known);
        fake.data.lock().unwrap().branch = Some(Ok(json!({ "renamed": true })));
        fake
    }

    fn foreign_status(&self, status: TurnStatus) {
        let key = (crate::functions::ext_turn::SCOPE.into(), "s_main".into());
        let row = json!({ "session_id": "s_main", "turn_id": "t_1", "harness": "acp-fake",
            "namespace": "acp-fake", "name": "Fake", "worker": "fake", "started_at": 1,
            "status": status });
        self.data.lock().unwrap().state.insert(key, row);
    }

    async fn expect_branch(&self, title: &str) {
        for _ in 0..200 {
            if self.meta()["metadata"][BRANCH_NAMED].is_string() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert_eq!(
            self.calls_to(NAME_BRANCH_FN),
            [json!({ "path": "/w/shop.chat-1a2b3c4d", "title": title })]
        );
        assert_eq!(
            self.meta()["metadata"][BRANCH_NAMED],
            "/w/shop.chat-1a2b3c4d"
        );
    }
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
    let mut record = fake.turn_status(TurnStatus::Completed);
    record.options.output = crate::types::output::OutputContract::Json { schema: None };
    after_turn(&fake.deps, &record);
    fake.expect_branch("Retry delays").await;
    assert!(fake.calls_to(WRITE_ID).is_empty());
}

#[tokio::test]
async fn a_title_ready_during_a_turn_leaves_the_branch_until_the_end() {
    for status in [TurnStatus::Running, TurnStatus::AwaitingFunctions] {
        let fake = Fake::worktree(false).await;
        fake.turn_status(status);
        title_job(&fake.deps, "s_main").unwrap().await;
        assert_eq!(fake.meta()["title"], TITLE);
        assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());
        let done = fake.turn_status(TurnStatus::Completed);
        after_turn(&fake.deps, &done);
        fake.expect_branch(TITLE).await;
    }
}

#[tokio::test]
async fn a_foreign_turn_keeps_its_branch_until_it_ends() {
    let fake = Fake::worktree(true).await;
    fake.foreign_status(TurnStatus::Running);
    title_job(&fake.deps, "s_main").unwrap().await;
    assert_eq!(fake.meta()["title"], TITLE);
    assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());
    fake.foreign_status(TurnStatus::Completed);
    after_foreign_turn(&fake.deps, "s_main").await;
    fake.expect_branch(TITLE).await;
}

#[tokio::test]
async fn a_title_that_finishes_after_the_turn_names_the_branch() {
    let fake = Fake::worktree(false).await;
    let done = fake.turn_status(TurnStatus::Completed);
    after_send(&fake.deps, &done.session_id);
    after_turn(&fake.deps, &done);
    fake.expect_branch(TITLE).await;
}

#[tokio::test]
async fn a_missing_or_unreadable_turn_leaves_the_branch_alone() {
    for foreign in [false, true] {
        let fake = Fake::worktree(foreign).await;
        title_job(&fake.deps, "s_main").unwrap().await;
        assert_eq!(fake.meta()["title"], TITLE);
        assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());
        let scope = if foreign {
            crate::functions::ext_turn::SCOPE
        } else {
            crate::state::TURN_SCOPE
        };
        let key = (scope.into(), "s_main".into());
        fake.data.lock().unwrap().state.insert(key, json!({}));
        title_job(&fake.deps, "s_main").unwrap().await;
        assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());
    }
}

// Prevents: the IDE worker asked after every turn of every chat, or for a title
// that is only the beginning of the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chats_branch_is_named_once_after_its_title() {
    let meta = |title: &str, by: &str| {
        json!({ "session_id": "s_main", "title": title, "description": "",
            "metadata": { "title_by": by, "fs_scope": { "root": "/w/shop.chat-1a2b3c4d" } } })
    };
    let fake = Fake::finished(meta("Retry delays", "agent")).await;
    let renamed = json!({ "branch": "retry-delays", "renamed": true });
    fake.data.lock().unwrap().branch = Some(Ok(renamed));
    tokio::join!(
        name_branch(&fake.deps, "s_main"),
        name_branch(&fake.deps, "s_main")
    );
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
    let fake = Fake::finished(side).await;
    name_branch(&fake.deps, "s_main").await;
    assert!(fake.calls_to(NAME_BRANCH_FN).is_empty());

    // The person's own, over the console's provisional one.
    let mut own = meta("Retry delays", "client");
    own["metadata"]["title_manual"] = json!(true);
    let fake = Fake::finished(own).await;
    name_branch(&fake.deps, "s_main").await;
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);

    // One that works in no worktree is not asked about again either.
    let fake = Fake::finished(meta("Retry delays", "harness")).await;
    fake.data.lock().unwrap().branch = Some(Err("S210"));
    for _ in 0..2 {
        name_branch(&fake.deps, "s_main").await;
    }
    assert_eq!(fake.calls_to(NAME_BRANCH_FN).len(), 1);

    // An IDE worker that is not there, or not new enough: perhaps later.
    let fake = Fake::finished(meta("Retry delays", "harness")).await;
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

    let fake = Fake::finished(meta("Read src/webhooks", "client")).await;
    name_branch(&fake.deps, "s_main").await;
    let fake2 = Fake::finished(
        json!({ "session_id": "s_main", "title": "Retry delays", "description": "",
        "metadata": { "title_by": "agent" } }),
    )
    .await;
    name_branch(&fake2.deps, "s_main").await;
    assert!(fake.calls_to(NAME_BRANCH_FN).is_empty() && fake2.calls_to(NAME_BRANCH_FN).is_empty());
}

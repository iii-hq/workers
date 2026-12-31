use super::*;
use crate::ask::AskClass;
use futures_util::{SinkExt, StreamExt};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::Message;

pub(crate) mod secret;

#[derive(Default)]
struct Store {
    rows: BTreeMap<String, Value>,
    sends: BTreeMap<String, String>,
    state: BTreeMap<(String, String), Value>,
    events: Vec<Value>,
    fail_sends: usize,
    expire_on_reserve: bool,
    idem_reads: Vec<String>,
    fail_close: bool,
    fail_send: bool,
    gone: bool,
    calls: Vec<String>,
    withdrawn: Option<Value>,
    metadata: Option<Value>,
    statuses: Vec<Value>,
    /// What `acp-fake::harness::answer` answers; null answers an error.
    worker_answer: Value,
    worker_answers: Vec<Value>,
    /// A relay state the worker reports while its answer is being handed
    /// over: set on the stored entry when `acp-fake::harness::answer` runs.
    relay_on_answer: Option<Value>,
    /// The worker that registered a function, by its name: what
    /// `engine::workers::info` answers, with `conn-<name>` as the
    /// connection id. Unset, the function is not registered.
    registrants: BTreeMap<String, String>,
    /// `session::get`'s `meta` by session, in place of the default.
    sessions: BTreeMap<String, Value>,
    /// What `approval::list-pending` answers; null answers an error,
    /// `"absent"` that the function is not registered.
    pending: Value,
    /// `approval::list-pending` always names a next page.
    endless_pages: bool,
    /// `session::get` answers an error.
    fail_session_get: bool,
    /// `session::get` answers an error for these sessions.
    failing_sessions: std::collections::BTreeSet<String>,
    /// `harness::on-ask` events.
    ask_events: Vec<Value>,
    pending_calls: usize,
    relay_events: Vec<Value>,
    needs_you_events: Vec<Value>,
    /// This many reads of an ask entry answer an error.
    fail_ask_reads: usize,
    /// This many reads of an ask entry (a `session/question` key, not a
    /// legacy settlements row) answer an error.
    fail_entry_reads: usize,
    /// This many of those reads go through before the failing ones.
    pass_entry_reads: usize,
    /// This many listings of the ask store answer an error.
    fail_ask_lists: usize,
    /// This many reads of the Needs-you revision mark answer an error.
    fail_mark_reads: usize,
    /// `session::messages`' active path by session; a session without one
    /// answers no entries.
    transcripts: BTreeMap<String, Vec<Value>>,
    /// This many `session::messages` reads answer an error.
    fail_transcripts: usize,
    /// `session::messages` answers an error for these sessions.
    failing_transcripts: std::collections::BTreeSet<String>,
    /// The session of every `session::messages` read.
    transcript_reads: Vec<String>,
    /// This many compare-and-sets of an ask entry lose to a write that
    /// leaves it as it was.
    ask_cas_conflicts: usize,
    /// Compare-and-sets of an ask entry.
    ask_cas_calls: usize,
    /// Every frame this worker sent.
    frames: Vec<String>,
    /// What `secrets::once::status` answers by `request_id`; `unknown` for
    /// any other id.
    once: BTreeMap<String, Value>,
    /// What `engine::functions::info` answers for `shell::exec`; null when no
    /// worker has it.
    shell: Value,
    /// The `secrets` worker answers every call with an error.
    secrets_down: bool,
    /// The ids it was told to forget.
    forgotten: Vec<String>,
}

async fn fixture() -> (Deps, Arc<Mutex<Store>>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let store = Arc::new(Mutex::new(Store::default()));
    let db = store.clone();
    let server = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
        socket.send(Message::Text(json!({"type":"workerregistered", "worker_id":"ask-test", "features":["observe.v2"]}).to_string().into())).await.unwrap();
        while let Some(Ok(frame)) = socket.next().await {
            let Ok(msg) = serde_json::from_str::<Value>(frame.to_text().unwrap_or("")) else {
                continue;
            };
            db.lock()
                .unwrap()
                .frames
                .push(frame.to_text().unwrap().to_owned());
            if msg["type"] == "registerfunction"
                && [
                    crate::events::ON_ASK_FN,
                    crate::events::ON_ASK_SETTLED_FN,
                    crate::events::ON_ASK_RELAY_FN,
                    crate::events::ON_NEEDS_YOU_FN,
                ]
                .contains(&msg["id"].as_str().unwrap_or_default())
            {
                let registered = json!({"type":"functionregistered", "id":msg["id"],
                    "revision":1, "observers":[{"id":"settled", "target":"test::settled"}]});
                socket
                    .send(Message::Text(registered.to_string().into()))
                    .await
                    .unwrap();
                continue;
            }
            if msg["type"] != "invokefunction" {
                continue;
            }
            let function = msg["function_id"].as_str().unwrap();
            let data = &msg["data"];
            let mut rejected = false;
            let mut not_found = false;
            let mut off_path = false;
            let result = {
                let mut db = db.lock().unwrap();
                db.calls.push(function.into());
                let key = data["key"].as_str().unwrap_or_default().to_owned();
                let scope = data["scope"].as_str().unwrap_or_default().to_owned();
                if scope == crate::state::IDEM_SCOPE && function.ends_with("::get") {
                    db.idem_reads.push(key.clone());
                    if db.fail_send || db.fail_sends > 0 {
                        db.fail_send = false;
                        db.fail_sends = db.fail_sends.saturating_sub(1);
                        rejected = true;
                    }
                }
                if scope == SCOPE && function.ends_with("::get") && db.fail_ask_reads > 0 {
                    db.fail_ask_reads -= 1;
                    rejected = true;
                }
                if scope == SCOPE
                    && function.ends_with("::get")
                    && key.contains('/')
                    && db.fail_entry_reads > 0
                {
                    if db.pass_entry_reads > 0 {
                        db.pass_entry_reads -= 1;
                    } else {
                        db.fail_entry_reads -= 1;
                        rejected = true;
                    }
                }
                if scope == SCOPE && function.ends_with("::list") && db.fail_ask_lists > 0 {
                    db.fail_ask_lists -= 1;
                    rejected = true;
                }
                if scope == crate::needs_you::REVISION_SCOPE
                    && function.ends_with("::get")
                    && db.fail_mark_reads > 0
                {
                    db.fail_mark_reads -= 1;
                    rejected = true;
                }
                match function {
                    "state::get" | "harness::state::get" if scope == SCOPE => {
                        db.rows.get(&key).cloned().unwrap_or(Value::Null)
                    }
                    "state::get" | "harness::state::get" => {
                        db.state.get(&(scope, key)).cloned().unwrap_or(Value::Null)
                    }
                    "harness::state::list" if scope == SCOPE => {
                        json!({"values": db.rows.values().collect::<Vec<_>>()})
                    }
                    "state::list" | "harness::state::list" => json!([]),
                    "state::set" if scope == SCOPE => {
                        db.rows.insert(key, data["value"].clone());
                        json!({})
                    }
                    "state::set" => {
                        record_message(&mut db, data);
                        db.state.insert((scope, key), data["value"].clone());
                        json!({})
                    }
                    "harness::state::compare-and-set" => {
                        let current = if scope == SCOPE {
                            db.rows.get(&key).cloned()
                        } else {
                            db.state.get(&(scope.clone(), key.clone())).cloned()
                        }
                        .unwrap_or(Value::Null);
                        if scope == SCOPE {
                            db.ask_cas_calls += 1;
                        }
                        if scope == SCOPE && db.ask_cas_conflicts > 0 {
                            db.ask_cas_conflicts -= 1;
                            json!({"swapped": false, "current": current})
                        } else if scope == SCOPE
                            && db.expire_on_reserve
                            && data["value"]["state"] == "answering"
                        {
                            db.expire_on_reserve = false;
                            let mut expired = current;
                            expired["state"] = json!("expired");
                            expired["by"] = json!({"channel":"expiry"});
                            db.rows.insert(key, expired.clone());
                            json!({"swapped":false, "current":expired})
                        } else if scope == SCOPE
                            && db.fail_close
                            && data["value"]["state"] == "answered"
                        {
                            db.fail_close = false;
                            rejected = true;
                            Value::Null
                        } else if data.get("expected").unwrap_or(&Value::Null) == &current {
                            if scope == SCOPE {
                                if data["value"].is_null() {
                                    db.rows.remove(&key);
                                } else {
                                    db.rows.insert(key, data["value"].clone());
                                }
                            } else {
                                db.state.insert((scope, key), data["value"].clone());
                            }
                            json!({"swapped": true})
                        } else {
                            json!({"swapped": false, "current": current})
                        }
                    }
                    "session::get"
                        if db
                            .failing_sessions
                            .contains(data["session_id"].as_str().unwrap_or_default()) =>
                    {
                        rejected = true;
                        Value::Null
                    }
                    "session::get" if db.fail_session_get => {
                        rejected = true;
                        Value::Null
                    }
                    "session::get" if db.gone => Value::Null,
                    "session::get"
                        if db
                            .sessions
                            .contains_key(data["session_id"].as_str().unwrap_or_default()) =>
                    {
                        json!({"meta": db.sessions[data["session_id"].as_str().unwrap()]})
                    }
                    "session::get" => {
                        let metadata = db
                            .metadata
                            .clone()
                            .unwrap_or_else(|| json!({"kanban_ticket":"KAN-597"}));
                        json!({"meta":{"session_id":data["session_id"],"metadata":metadata}})
                    }
                    "engine::workers::list" => json!({"workers":[]}),
                    "engine::workers::register" => json!({"success":true}),
                    "engine::functions::list" => json!({"functions":[]}),
                    "harness::ask::withdraw" => {
                        db.withdrawn = Some(data.clone());
                        data.clone()
                    }
                    "session::append" => {
                        record_message(&mut db, data);
                        json!({"entry_id":data["entry_id"]})
                    }
                    "session::messages"
                        if {
                            let session = data["session_id"].as_str().unwrap_or_default();
                            db.transcript_reads.push(session.into());
                            db.failing_transcripts.contains(session)
                        } =>
                    {
                        rejected = true;
                        Value::Null
                    }
                    "session::messages" if db.fail_transcripts > 0 => {
                        db.fail_transcripts -= 1;
                        rejected = true;
                        Value::Null
                    }
                    "session::messages" => {
                        let session = data["session_id"].as_str().unwrap_or_default();
                        match (db.transcripts.get(session), data["after_entry_id"].as_str()) {
                            (None, _) => json!({"messages":[]}),
                            (Some(entries), None) => json!({ "messages": entries }),
                            (Some(entries), Some(after)) => {
                                match entries.iter().position(|e| e["entry_id"] == after) {
                                    Some(at) => json!({ "messages": entries[at + 1..] }),
                                    None => {
                                        off_path = true;
                                        Value::Null
                                    }
                                }
                            }
                        }
                    }
                    "session::get-message" => {
                        let entry = db
                            .transcripts
                            .get(data["session_id"].as_str().unwrap_or_default())
                            .and_then(|rows| {
                                rows.iter().find(|row| row["entry_id"] == data["entry_id"])
                            });
                        json!({ "entry": entry })
                    }
                    "session::ensure" => {
                        let metadata = db
                            .metadata
                            .clone()
                            .unwrap_or_else(|| json!({"kanban_ticket":"KAN-597"}));
                        json!({"created":false,"meta":{"session_id":data["session_id"],"metadata":metadata}})
                    }
                    "session::set-status" => {
                        db.statuses.push(data.clone());
                        json!({})
                    }
                    "session::set-meta" => json!({}),
                    "harness::turn" => json!({}),
                    "engine::workers::info" => {
                        let name = data["name"].as_str().unwrap_or_default();
                        assert_eq!(data["namespace"], "default", "the harness's namespace");
                        let functions: Vec<Value> = db
                            .registrants
                            .iter()
                            .filter(|(_, worker)| worker.as_str() == name)
                            .map(|(function_id, _)| {
                                json!({"function_id": function_id,
                                "namespace": "default", "worker_name": name})
                            })
                            .collect();
                        if functions.is_empty() {
                            not_found = true;
                            Value::Null
                        } else {
                            json!({"worker": {"name": name, "id": format!("conn-{name}"),
                                "namespace": "default"}, "functions": functions, "observers": []})
                        }
                    }
                    "approval::list-pending" if db.pending == "absent" => {
                        not_found = true;
                        Value::Null
                    }
                    "approval::list-pending" => {
                        db.pending_calls += 1;
                        rejected = db.pending.is_null();
                        let mut page = db.pending.clone();
                        if db.endless_pages {
                            page["next_cursor"] = json!(format!("c{}", db.pending_calls));
                        }
                        page
                    }
                    crate::events::ON_ASK_RELAY_FN => {
                        db.relay_events.push(data.clone());
                        data.clone()
                    }
                    crate::events::ON_NEEDS_YOU_FN => {
                        db.needs_you_events.push(data.clone());
                        data.clone()
                    }
                    "acp-fake::harness::answer" => {
                        if let Some(relay) = db.relay_on_answer.take() {
                            let key = format!(
                                "{}/{}",
                                data["session_id"].as_str().unwrap(),
                                data["question_id"].as_str().unwrap()
                            );
                            db.rows.get_mut(&key).unwrap()["relay"] = relay;
                        }
                        db.worker_answers.push(data.clone());
                        rejected = db.worker_answer.is_null();
                        db.worker_answer.clone()
                    }
                    crate::events::ON_ASK_SETTLED_FN => {
                        db.events.push(data.clone());
                        data.clone()
                    }
                    crate::events::ON_ASK_FN => {
                        db.ask_events.push(data.clone());
                        data.clone()
                    }
                    "engine::functions::info" => {
                        assert_eq!(data["function_ids"], json!(["shell::exec"]));
                        let missing = json!({"function_id": "shell::exec", "error": "not_found"});
                        let row = if db.shell.is_null() {
                            missing
                        } else {
                            db.shell.clone()
                        };
                        json!({ "functions": [row] })
                    }
                    f if f.starts_with("secrets::") && db.secrets_down => {
                        rejected = true;
                        Value::Null
                    }
                    "secrets::once::status" => {
                        let id = data["request_id"].as_str().unwrap();
                        let unknown = || json!({"state": "unknown"});
                        db.once.get(id).cloned().unwrap_or_else(unknown)
                    }
                    "secrets::once::forget" => {
                        let id = data["request_id"].as_str().unwrap().to_owned();
                        db.forgotten.push(id);
                        json!({"forgotten": true})
                    }
                    other => panic!("unexpected function {other}"),
                }
            };
            if msg["invocation_id"].is_null() {
                continue;
            }
            let mut reply = json!({"type":"invocationresult", "function_id":function, "invocation_id":msg["invocation_id"]});
            if not_found {
                reply["error"] = json!({"code":"NOT_FOUND", "message":"not registered"});
            } else if off_path {
                reply["error"] = json!({"code":"session/invalid_cursor",
                    "message":"session/invalid_cursor: after_entry_id is not on the requested path"});
            } else if rejected {
                reply["error"] = json!({"code":"rejected", "message":"injected close failure"});
            } else {
                reply["result"] = result;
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
    let iii = Arc::new(iii_sdk::register_worker(
        &url,
        iii_sdk::InitOptions::default(),
    ));
    let deps = Deps::new(
        iii.clone(),
        Arc::new(tokio::sync::RwLock::new(Arc::new(
            crate::config::WorkerConfig::default(),
        ))),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        crate::events::TurnEvents::register(&iii),
        crate::hooks::HookRegistry::register(&iii),
    );
    for session in ["s", "other"] {
        let mut record = crate::types::turn::tests::record();
        record.session_id = session.into();
        record.status = crate::types::turn::TurnStatus::Completed;
        record.options.system_prompt =
            Some(format!("Frozen ask test prompt {}", uuid::Uuid::new_v4()));
        crate::state::put_turn(&deps.iii, &record, 1000)
            .await
            .unwrap();
    }
    (deps, store, server)
}

fn record_message(db: &mut Store, data: &Value) {
    let row = data.get("value").unwrap_or(data);
    let Some(id) = row["entry_id"].as_str() else {
        return;
    };
    if !row["custom"].is_null() {
        let session = row["session_id"].as_str().unwrap_or_default();
        let path = db.transcripts.entry(session.into()).or_default();
        if !path.iter().any(|row| row["entry_id"] == id) {
            path.push(json!({"entry_id": id, "custom": row["custom"]}));
        }
        return;
    }
    let keys = db
        .rows
        .values()
        .filter_map(|value| serde_json::from_value::<Entry>(value.clone()).ok())
        .flat_map(|entry| {
            [
                format!("ask:{}", entry.key()),
                format!("ask-expiry:{}", entry.key()),
            ]
        });
    if let Some(key) = keys
        .into_iter()
        .find(|key| crate::ids::idem_user_entry_id(key) == id)
    {
        let text = row["message"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned();
        db.sends.entry(key).or_insert(text);
    }
}

fn request(extra: Value) -> AskRequest {
    let mut req = json!({"questions":[{"header":"Builds","question":"How?","options":[{"label":"Isolate"},{"label":"Allow-list"}]}]});
    req.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::from_value(req).unwrap()
}

fn response(session: &str, question: &str) -> AnswerRequest {
    serde_json::from_value(json!({"session_id":session,"question_id":question,
        "answers":[{"header":"Builds","choice":"Isolate"}],"by":{"channel":"control-plane","user":"person"}})).unwrap()
}

#[tokio::test]
async fn asking_profile_is_stored_and_preserved_when_settled() {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().metadata = Some(json!({
        "agent_profile":{"id":"backend-engineer", "name":"Backend engineer"},
        "kanban_ticket":"KAN-597"
    }));
    // An explicit card must not skip looking up the asking profile.
    let req = request(json!({"about":{"ticket":"KAN-598"}}));
    accept(&deps, "s", "t", "q", &req).await.unwrap();
    let entry = get(&deps, "s", "q").await.unwrap();
    assert_eq!(entry.asked_by.as_deref(), Some("backend-engineer"));
    assert_eq!(entry.about.ticket.as_deref(), Some("KAN-598"));
    assert_eq!(
        db.lock().unwrap().rows["s/q"]["asked_by"],
        "backend-engineer"
    );
    db.lock().unwrap().metadata = Some(json!({"agent_profile":{"id":"other"}}));
    accept(&deps, "s", "t", "q", &req).await.unwrap();
    let settled = answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(settled.asked_by.as_deref(), Some("backend-engineer"));
    let payload = serde_json::to_value(&settled).unwrap();
    assert_eq!(payload["asked_by"], "backend-engineer");
    // Older entries and sessions without profiles omit attribution.
    let mut legacy = payload;
    legacy.as_object_mut().unwrap().remove("asked_by");
    assert!(
        serde_json::from_value::<Entry>(legacy)
            .unwrap()
            .asked_by
            .is_none()
    );
    server.abort();
}

#[tokio::test]
async fn accepts_lists_counts_and_preserves_closed_entries_until_purge() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    accept(&deps, "other", "t", "q", &request(json!({})))
        .await
        .unwrap();
    assert_eq!(open_count(&deps, "s").await.unwrap(), 1);
    let page = list(
        &deps,
        ListRequest {
            limit: Some(1),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].about.ticket.as_deref(), Some("KAN-597"));
    assert!(page.entries[0].asked_by.is_none());
    assert!(db.lock().unwrap().rows["s/q"].get("asked_by").is_none());
    let page = list(
        &deps,
        ListRequest {
            cursor: page.cursor,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(page.entries[0].session_id, "s");
    answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(open_count(&deps, "s").await.unwrap(), 0);
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().state,
        AskState::Answered
    );
    // Legacy settlement arrays remain readable by their original functions.
    db.lock().unwrap().rows.insert("s".into(), json!([]));
    purge(&deps, "s").await.unwrap();
    assert!(get(&deps, "s", "q").await.is_err());
    assert_eq!(
        get(&deps, "other", "q").await.unwrap().state,
        AskState::Open
    );
    assert!(
        db.lock()
            .unwrap()
            .calls
            .iter()
            .filter(|id| id.contains("state::")
                && !matches!(id.as_str(), "state::set" | "state::get" | "state::list"))
            .all(|id| id.starts_with("harness::state::"))
    );
    server.abort();
}

#[tokio::test]
async fn concurrent_answers_reserve_once_and_report_the_winning_channel() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        answer(&deps, response("s", "q")),
        answer(&deps, response("s", "q"))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let err = a.err().or(b.err()).unwrap().to_string();
    assert!(err.contains("already answered by control-plane"), "{err}");
    let store = db.lock().unwrap();
    assert_eq!(store.idem_reads, ["ask:s/q", "ask:s/q"]);
    assert_eq!(store.sends["ask:s/q"], "Builds: Isolate");
    server.abort();
}

/// The row a turn recorded for an ask made before entries were stored.
fn asked_before_entries(question: &str) -> Value {
    json!({
        "entry_id": crate::ids::function_result_entry_id("t", question),
        "message": {
            "role": "function_result", "function_call_id": question,
            "function_id": crate::functions::ASK_ID, "content": [], "is_error": false,
            "timestamp": 1,
            "details": {
                "status": "awaiting_answer", "question_id": question,
                "session_id": "s", "turn_id": "t",
                "questions": request(json!({})).questions,
            },
        },
    })
}

// Prevents: a card with no entry going out through the chat's composer, where
// two clicks were two answers.
#[tokio::test]
async fn a_question_without_an_entry_takes_one_answer() {
    let (deps, db, server) = fixture().await;
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), vec![asked_before_entries("q")]);
    let pick = |choice: &str| -> AnswerRequest {
        serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
            "answers":[{"header":"Builds","choice":choice}],"by":{"channel":"chat"}}))
        .unwrap()
    };
    let (a, b) = tokio::join!(
        answer(&deps, pick("Isolate")),
        answer(&deps, pick("Allow-list"))
    );
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    let won = a.as_ref().ok().or(b.as_ref().ok()).unwrap().clone();
    let refused = a.err().or(b.err()).unwrap().to_string();
    assert!(
        refused.contains("already answered by chat"),
        "the loser must hear it: {refused}"
    );
    assert_eq!(won.state, AskState::Answered);
    assert_eq!(get(&deps, "s", "q").await.unwrap(), won);
    assert_eq!(
        Some(&db.lock().unwrap().sends["ask:s/q"]),
        won.answer_text.as_ref()
    );
    let later = answer(&deps, pick("Isolate")).await.unwrap_err();
    assert!(later.to_string().contains("already answered"), "{later}");
    assert_eq!(db.lock().unwrap().sends.len(), 1);
    server.abort();
}

#[tokio::test]
async fn a_question_without_an_entry_is_only_the_chats_own_and_unsettled() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        // A copied chat holds the row of the chat it came from.
        db.transcripts
            .insert("other".into(), vec![asked_before_entries("q")]);
        db.transcripts
            .insert("s".into(), vec![asked_before_entries("q")]);
        db.rows.insert(
            "s".into(),
            json!([{"question_id":"q","outcome":"answered","settled_at":1}]),
        );
    }
    let ask = |session: &str, turn: Option<&str>| -> AnswerRequest {
        AnswerRequest {
            turn_id: turn.map(str::to_owned),
            ..response(session, "q")
        }
    };
    for (req, why) in [
        (ask("other", Some("t")), "ask entry not found"),
        (ask("s", Some("t")), "already answered"),
        (ask("s", None), "send the `turn_id` of its card"),
    ] {
        let error = answer(&deps, req).await.unwrap_err().to_string();
        assert!(error.contains(why), "{error}");
    }
    // Unsettled, so that only the turn can refuse it.
    db.lock().unwrap().rows.clear();
    let wrong_turn = answer(&deps, ask("s", Some("elsewhere"))).await;
    let error = wrong_turn.unwrap_err().to_string();
    assert!(error.contains("ask entry not found"), "{error}");
    assert!(db.lock().unwrap().sends.is_empty());
    server.abort();
}

// Prevents: a dismissal that is being recorded while the card's first answer
// looks for one, and an agent that gets the answer all the same.
#[tokio::test]
async fn a_dismissal_under_way_is_seen_by_the_first_answer() {
    let (deps, db, server) = fixture().await;
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), vec![asked_before_entries("q")]);
    let req = AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    // The lock its writer holds.
    let writing = crate::ask_settlement::lock(&deps, "s").await;
    let answering = tokio::spawn({
        let deps = deps.clone();
        async move { answer(&deps, req).await }
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while deps.locks.users(&crate::ask_settlement::lock_key("s")) < 2 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the answer waits for the lock");
    assert!(all(&deps).await.unwrap().is_empty(), "nothing is reserved");
    db.lock().unwrap().rows.insert(
        "s".into(),
        json!([{"question_id":"q","outcome":"dismissed","settled_at":1}]),
    );
    drop(writing);
    let error = answering.await.unwrap().unwrap_err().to_string();
    assert!(error.contains("already answered"), "{error}");
    assert!(db.lock().unwrap().sends.is_empty());
    server.abort();
}

// Prevents: an answer that waits for the function the agent runs. The card gives
// up after 30 s and opens again, and the answer it gave up on goes out later in
// place of the one the person picks then.
#[tokio::test]
async fn a_running_step_holds_up_neither_an_answer_nor_a_dismissal() {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().transcripts.insert(
        "s".into(),
        vec![asked_before_entries("q"), asked_before_entries("stale")],
    );
    // A later turn runs a function; `finish_step` holds the lock meanwhile.
    let mut record = crate::state::get_turn(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    record.turn_id = "later".into();
    record.status = crate::types::turn::TurnStatus::Running;
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
    let step = deps.locks.guard("s").await;
    let req = AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    // As the console's notice clears a stale card.
    let dismissal = json!({"session_id":"s","question_id":"stale","outcome":"dismissed",
        "turn_id":"t"});
    let dismissal = serde_json::from_value(dismissal).unwrap();
    let both = async {
        let answered = answer(&deps, req.clone()).await.unwrap();
        crate::functions::ask_settle::settle(&deps, dismissal)
            .await
            .unwrap();
        answered
    };
    let answered = tokio::time::timeout(std::time::Duration::from_secs(10), both)
        .await
        .expect("neither waits for the step");
    assert_eq!(answered.state, AskState::Answered);
    let again = answer(&deps, req).await.unwrap_err().to_string();
    assert!(again.contains("already answered"), "{again}");
    assert_eq!(db.lock().unwrap().sends.len(), 1);
    drop(step);
    server.abort();
}

#[tokio::test]
async fn only_an_accepted_ask_of_the_chats_own_agent_is_found_in_the_conversation() {
    let (deps, db, server) = fixture().await;
    let mut refused = asked_before_entries("refused");
    refused["message"]["is_error"] = json!(true);
    let mut other = asked_before_entries("other");
    other["message"]["function_id"] = json!("shell::exec");
    let mut worker = asked_before_entries("worker");
    worker["message"]["details"]["permission"] = json!({"v": 2});
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), vec![refused, other, worker]);
    for question in ["refused", "other", "worker"] {
        let req = AnswerRequest {
            turn_id: Some("t".into()),
            ..response("s", question)
        };
        let error = answer(&deps, req).await.unwrap_err().to_string();
        assert!(error.contains("ask entry not found"), "{question}: {error}");
    }
    assert!(all(&deps).await.unwrap().is_empty());
    server.abort();
}

// Prevents: a card answered before settlements were kept opening again and
// taking a second answer.
#[tokio::test]
async fn a_question_without_an_entry_answered_by_a_message_takes_no_other() {
    let (deps, db, server) = fixture().await;
    let req = || AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    let with = |text: &str| {
        db.lock().unwrap().transcripts.insert(
            "s".into(),
            vec![
                asked_before_entries("q"),
                user_row("e_later", text, 2, None),
            ],
        );
    };
    for (sent, outcome) in [
        ("Builds: Allow-list", "answered"),
        ("Builds: (skipped)", "answered"),
        (EARLIER_DISMISS_TEXT, "dismissed"),
        (
            dismiss_text(&request(json!({})).questions).as_str(),
            "dismissed",
        ),
    ] {
        with(sent);
        db.lock().unwrap().rows.clear();
        let error = answer(&deps, req()).await.unwrap_err().to_string();
        assert!(error.contains("already answered"), "{sent}: {error}");
        assert!(all(&deps).await.unwrap().is_empty());
        // Kept, or the card would go on offering itself.
        let kept = crate::ask_settlement::list(&deps, "s").await.unwrap();
        assert_eq!(kept.len(), 1, "{sent}");
        assert_eq!(json!(kept[0])["question_id"], "q", "{sent}");
        assert_eq!(json!(kept[0])["outcome"], outcome, "{sent}");
        // Said too: another window still offers the card.
        until_settled_is_said(&db, outcome).await;
    }
    db.lock().unwrap().rows.clear();
    // One the harness delivered, whose entry is lost with the state store.
    let delivered = user_row(
        &crate::ids::idem_user_entry_id("ask:s/q"),
        "Builds: my own words",
        2,
        None,
    );
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), vec![asked_before_entries("q"), delivered]);
    let error = answer(&deps, req()).await.unwrap_err().to_string();
    assert!(error.contains("already answered"), "{error}");
    // Something else the person said is no answer, nor is what another card
    // sent, though this one could have sent the same words.
    with("What is the weather?");
    let of_another = user_row(
        &crate::ids::idem_user_entry_id("ask:s/other"),
        "Builds: Allow-list",
        3,
        None,
    );
    {
        let mut db = db.lock().unwrap();
        db.rows.clear();
        db.transcripts.get_mut("s").unwrap().push(of_another);
    }
    assert_eq!(
        answer(&deps, req()).await.unwrap().state,
        AskState::Answered
    );
    server.abort();
}

// Prevents: an answer typed into one card that closes another with the same
// header, which offers those words as an option.
#[tokio::test]
async fn words_typed_into_another_card_close_none() {
    for (free_text, state) in [(true, None), (false, Some("already answered"))] {
        let (deps, db, server) = fixture().await;
        let mut other = asked_before_entries("other");
        let question = &mut other["message"]["details"]["questions"][0];
        question["options"] = json!([{"label":"Neither","description":"of them"},
            {"label":"Both","description":"of them"}]);
        question["free_text"] = json!(free_text);
        db.lock().unwrap().transcripts.insert(
            "s".into(),
            vec![
                asked_before_entries("q"),
                other,
                user_row("e_later", "Builds: Isolate", 2, None),
            ],
        );
        let req = AnswerRequest {
            turn_id: Some("t".into()),
            ..response("s", "q")
        };
        let answered = answer(&deps, req).await;
        match state {
            None => assert_eq!(answered.unwrap().state, AskState::Answered),
            Some(why) => assert!(answered.unwrap_err().to_string().contains(why)),
        }
        server.abort();
    }
}

async fn until_settled_is_said(db: &Arc<Mutex<Store>>, state: &str) {
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let said = std::mem::take(&mut db.lock().unwrap().events);
            if said
                .iter()
                .any(|event| event["question_id"] == "q" && event["state"] == state)
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("nobody was told");
}

// Prevents: an answer reserved for a conversation whose harness is gone, which
// leaves the card sending for good.
#[tokio::test]
async fn a_question_without_an_entry_is_not_reserved_while_its_harness_is_gone() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.transcripts
            .insert("s".into(), vec![asked_before_entries("q")]);
        db.sessions.insert(
            "s".into(),
            json!({"session_id":"s","harness":"gone","metadata":{}}),
        );
    }
    let req = AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    assert!(answer(&deps, req).await.is_err());
    assert!(all(&deps).await.unwrap().is_empty());
    server.abort();
}

// Prevents: an answer reserved for a chat whose turn record is gone. It names no
// model to go on with, so the card would be sending for good.
#[tokio::test]
async fn a_question_without_an_entry_is_not_reserved_without_a_turn_to_go_on_from() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.transcripts
            .insert("s".into(), vec![asked_before_entries("q")]);
        db.state
            .remove(&(crate::state::TURN_SCOPE.to_owned(), "s".to_owned()))
            .expect("the fixture stores a turn");
    }
    let req = || AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    let error = answer(&deps, req()).await.unwrap_err().to_string();
    assert!(error.contains("no longer stored"), "{error}");
    assert!(all(&deps).await.unwrap().is_empty());
    // One that was answered says so, and asks for nothing.
    db.lock()
        .unwrap()
        .transcripts
        .get_mut("s")
        .unwrap()
        .push(user_row("e_later", "Builds: Isolate", 2, None));
    let error = answer(&deps, req()).await.unwrap_err().to_string();
    assert!(error.contains("already answered"), "{error}");
    server.abort();
}

// Prevents: one old card's dismissal, which names no question, refusing the
// first answer of another open card in the same chat.
#[tokio::test]
async fn an_earlier_dismissal_settles_only_the_card_that_must_have_sent_it() {
    let (deps, db, server) = fixture().await;
    let other = |asked_at: i64| {
        let mut row = asked_before_entries("other");
        row["message"]["timestamp"] = json!(asked_at);
        row["message"]["details"]["questions"][0]["header"] = json!("Region");
        row
    };
    let recorded =
        |outcome: &str| Some(json!([{"question_id":"other","outcome":outcome,"settled_at":3}]));
    let copied = || {
        let mut row = other(1);
        row["message"]["details"]["session_id"] = json!("elsewhere");
        row
    };
    let answered = || user_row("e_answer", "Region: Isolate", 3, None);
    let dismissed = |at: i64| user_row(&format!("e_{at}"), EARLIER_DISMISS_TEXT, at, None);
    for (rows, settlements, refused, why) in [
        (vec![other(9)], None, true, "asked after the dismissal"),
        (vec![other(1)], recorded("answered"), true, "answered"),
        (
            vec![other(1), answered()],
            None,
            false,
            "answered in the chat, but a card could send twice",
        ),
        (vec![copied()], None, true, "of the chat this one copied"),
        (
            vec![other(1), dismissed(4)],
            None,
            false,
            "dismissed twice, or once each",
        ),
        (vec![other(1)], None, false, "still open"),
        (
            vec![dismissed(0), other(1)],
            None,
            false,
            "asked after another dismissal",
        ),
        (vec![other(1)], recorded("dismissed"), false, "dismissed"),
    ] {
        {
            let mut db = db.lock().unwrap();
            db.rows.clear();
            if let Some(settlements) = settlements {
                db.rows.insert("s".into(), settlements);
            }
            let mut path = vec![asked_before_entries("q")];
            path.extend(rows);
            path.push(dismissed(5));
            db.transcripts.insert("s".into(), path);
        }
        let req = AnswerRequest {
            turn_id: Some("t".into()),
            ..response("s", "q")
        };
        match answer(&deps, req).await {
            Ok(_) => assert!(!refused, "the other card: {why}"),
            Err(error) => {
                assert!(refused, "the other card: {why}: {error}");
                assert!(error.to_string().contains("already answered"), "{error}");
            }
        }
    }
    server.abort();
}

// Prevents: entries, kept as long as their chat and listed all at once,
// growing by every preview anybody was ever shown.
#[tokio::test]
async fn a_closed_question_keeps_no_previews_and_is_still_known_as_the_same_card() {
    let (deps, _db, server) = fixture().await;
    let mut asked = request(json!({}));
    asked.questions[0].options[0].preview = Some("```sh\nmake\n```".into());
    let card = CardObjects::default();
    for question in ["answered", "dismissed", "withdrawn"] {
        accept(&deps, "s", "t", question, &asked).await.unwrap();
        let open = get(&deps, "s", question).await.unwrap();
        assert_eq!(open.questions, asked.questions);
        assert!(same_card(&open, "t", &asked, &card, None));
    }
    answer(&deps, response("s", "answered")).await.unwrap();
    let dismissal = json!({"session_id":"s","question_id":"dismissed","by":{"channel":"chat"}});
    dismiss(&deps, serde_json::from_value(dismissal).unwrap())
        .await
        .unwrap();
    let withdrawal = json!({"session_id":"s","question_id":"withdrawn"});
    withdraw(&deps, serde_json::from_value(withdrawal).unwrap())
        .await
        .unwrap();
    for question in ["answered", "dismissed", "withdrawn"] {
        let closed = get(&deps, "s", question).await.unwrap();
        assert_eq!(
            closed.questions,
            request(json!({})).questions,
            "{question} keeps its question, not its previews"
        );
        assert!(same_card(&closed, "t", &asked, &card, None), "{question}");
    }
    server.abort();
}

// Prevents: the answer of one old card, sent through the chat with nothing that
// names it, closing another that asks the same: its answer was then refused and
// never reached the agent.
#[tokio::test]
async fn an_earlier_message_answers_only_the_card_that_must_have_sent_it() {
    let (deps, db, server) = fixture().await;
    let twin = |asked_at: i64| {
        let mut row = asked_before_entries("twin");
        row["message"]["timestamp"] = json!(asked_at);
        row
    };
    let other = |asked_at: i64| {
        let mut row = asked_before_entries("other");
        row["message"]["timestamp"] = json!(asked_at);
        row
    };
    let said = |at: i64| user_row(&format!("e_{at}"), "Builds: Isolate", at, None);
    let delivered = |at: i64| {
        let id = crate::ids::idem_user_entry_id("ask:s/twin");
        user_row(&id, "Builds: Isolate", at, None)
    };
    let recorded =
        |outcome: &str| Some(json!([{"question_id":"twin","outcome":outcome,"settled_at":4}]));
    for (rows, settlements, refused, why) in [
        (
            vec![twin(1), said(3)],
            None,
            false,
            "either may have sent it",
        ),
        (
            vec![twin(1), said(3)],
            recorded("answered"),
            false,
            "recorded as answered, maybe by it",
        ),
        (
            vec![twin(1), said(3), said(4)],
            None,
            false,
            "sent twice, or once each",
        ),
        (vec![twin(9), said(3)], None, true, "asked after it"),
        (
            vec![twin(1), delivered(2), said(3)],
            None,
            true,
            "answered by the harness, which names it",
        ),
        (
            vec![twin(1), other(1), said(3), delivered(5), said(6)],
            None,
            false,
            "closed between two messages: the first may be its, the second the third card's",
        ),
        (
            vec![
                twin(1),
                user_row("e_2", "Builds: Allow-list", 2, None),
                said(4),
            ],
            None,
            false,
            "it sent the other message before this card, and maybe this one too",
        ),
    ] {
        {
            let mut db = db.lock().unwrap();
            db.rows.clear();
            if let Some(settlements) = settlements {
                db.rows.insert("s".into(), settlements);
            }
            let mut ours = asked_before_entries("q");
            if why.contains("before this card") {
                ours["message"]["timestamp"] = json!(3);
            }
            let mut path = vec![ours];
            path.extend(rows);
            db.transcripts.insert("s".into(), path);
        }
        let req = AnswerRequest {
            turn_id: Some("t".into()),
            ..response("s", "q")
        };
        match answer(&deps, req).await {
            Ok(_) => assert!(!refused, "the twin: {why}"),
            Err(error) => {
                assert!(refused, "the twin: {why}: {error}");
                assert!(error.to_string().contains("already answered"), "{error}");
            }
        }
        purge(&deps, "s").await.unwrap();
    }
    server.abort();
}

// Prevents: a card that got an entry since, with its answer, counting as one
// that can't have sent an old message, so that the next card is closed by it.
#[tokio::test]
async fn a_card_answered_since_may_still_have_sent_an_earlier_message() {
    for text in [EARLIER_DISMISS_TEXT, "Builds: Isolate"] {
        let (deps, db, server) = fixture().await;
        let mut twin = asked_before_entries("twin");
        twin["message"]["details"]["question_id"] = json!("twin");
        db.lock().unwrap().transcripts.insert(
            "s".into(),
            vec![
                asked_before_entries("q"),
                twin,
                user_row("e_3", text, 3, None),
            ],
        );
        for question in ["q", "twin"] {
            let req = AnswerRequest {
                turn_id: Some("t".into()),
                ..response("s", question)
            };
            let answered = answer(&deps, req).await;
            assert!(answered.is_ok(), "{text}, {question}: {answered:?}");
        }
        assert_eq!(db.lock().unwrap().sends.len(), 2, "{text}");
        server.abort();
    }
}

// Prevents: a dismissal that is acknowledged although the answer won.
#[tokio::test]
async fn a_dismissal_after_the_answer_is_refused() {
    let (deps, db, server) = fixture().await;
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), vec![asked_before_entries("q")]);
    let settle = |outcome: &str| {
        serde_json::from_value::<crate::functions::ask_settle::SettleRequest>(json!({
            "session_id": "s", "question_id": "q", "outcome": outcome, "turn_id": "t",
        }))
        .unwrap()
    };
    let req = AnswerRequest {
        turn_id: Some("t".into()),
        ..response("s", "q")
    };
    // Reserved, and not delivered yet.
    db.lock().unwrap().fail_close = true;
    assert!(answer(&deps, req).await.is_err());
    let dismissed = crate::functions::ask_settle::settle(&deps, settle("dismissed")).await;
    let error = dismissed.unwrap_err().to_string();
    assert!(error.contains("already answered"), "{error}");
    assert!(
        crate::ask_settlement::list(&deps, "s")
            .await
            .unwrap()
            .is_empty()
    );
    // The console's own record of an answer still goes through.
    crate::functions::ask_settle::settle(&deps, settle("answered"))
        .await
        .unwrap();
    server.abort();
}

// Prevents: every open question keeping an earlier harness from closing its
// card, for a field that says what is true of all of them.
#[tokio::test]
async fn only_a_workers_question_stores_that_it_takes_files() {
    let (deps, _db, server) = fixture().await;
    let asked = request(json!({ "takes_files": true }));
    accept(&deps, "s", "t", "own", &asked).await.unwrap();
    accept_with(&deps, "s", "t", "worker", &asked, Some("codex".into()))
        .await
        .unwrap();
    for (question, stored) in [("own", Value::Null), ("worker", json!(true))] {
        let key = format!("s/{question}");
        let row = crate::state::state_get(&deps.iii, SCOPE, &key, 1000)
            .await
            .unwrap();
        assert_eq!(row["state"], "open", "{question}");
        assert_eq!(row["takes_files"], stored, "{question}");
        assert!(get(&deps, "s", question).await.unwrap().takes_files);
    }
    let listed = list(&deps, ListRequest::default()).await.unwrap().entries;
    assert!(listed.iter().all(|entry| entry.takes_files), "{listed:?}");
    server.abort();
}

// Prevents: an answer with a picture that waits for a lock its own session holds.
#[tokio::test]
async fn pictures_are_counted_under_no_sessions_lock() {
    let (deps, _db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let _held = deps.locks.guard("/ask-pictures").await;
    let req = serde_json::from_value(json!({"session_id":"s","question_id":"q",
        "answers":[{"header":"Builds","choice":"Isolate",
            "attachments":[{"type":"image","mime":"image/png","data":"AAAA"}]}],
        "by":{"channel":"chat"}}))
    .unwrap();
    let answered =
        tokio::time::timeout(std::time::Duration::from_secs(3), answer(&deps, req)).await;
    assert_eq!(
        answered.expect("it waits").unwrap().state,
        AskState::Answered
    );
    server.abort();
}

#[tokio::test]
async fn recovery_replays_a_sent_reservation_with_the_same_key() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().fail_close = true;
    assert!(answer(&deps, response("s", "q")).await.is_err());
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().state,
        AskState::Answering
    );
    recover(&deps).await.unwrap();
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().state,
        AskState::Answered
    );
    let store = db.lock().unwrap();
    assert_eq!(store.idem_reads, ["ask:s/q", "ask:s/q", "ask:s/q"]);
    assert_eq!(store.sends.len(), 1);
    server.abort();
}

#[tokio::test]
async fn expiry_block_is_claimed_once_and_still_accepts_a_late_answer() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({"expires_in_min":1})))
        .await
        .unwrap();
    let due = get(&deps, "s", "q").await.unwrap().expires_at.unwrap();
    let (a, b) = tokio::join!(expire(&deps, "s", "q", due), expire(&deps, "s", "q", due));
    a.unwrap();
    b.unwrap();
    assert_eq!(get(&deps, "s", "q").await.unwrap().state, AskState::Expired);
    assert_eq!(open_count(&deps, "s").await.unwrap(), 1);
    assert_eq!(
        db.lock().unwrap().sends["ask-expiry:s/q"],
        "No answer within 1 min to: Builds. Do not decide it yourself. If you cannot go on without it, finish blocked; the answer will arrive as a message."
    );
    answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(
        db.lock().unwrap().idem_reads,
        ["ask-expiry:s/q", "ask-expiry:s/q", "ask:s/q", "ask:s/q"]
    );
    server.abort();
}

#[tokio::test]
async fn timer_armed_again_at_boot_applies_the_validated_default() {
    let (deps, db, server) = fixture().await;
    let req = request(
        json!({"expires_in_min":1,"about":{"class":"routine"},"on_expiry":{"answer":"Isolate"}}),
    );
    crate::ask::validate(&req).unwrap();
    accept(&deps, "s", "t", "q", &req).await.unwrap();
    deps.ask_timers.cancel("ask-expiry:s/q");
    let mut past = get(&deps, "s", "q").await.unwrap();
    let before = past.clone();
    past.expires_at = Some(AgentMessage::now_ms() - 1);
    assert!(cas(&deps, Some(&before), &past).await.unwrap());
    recover(&deps).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if get(&deps, "s", "q").await.unwrap().state == AskState::Answered {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let entry = get(&deps, "s", "q").await.unwrap();
    assert_eq!(entry.by.unwrap().channel, Channel::Expiry);
    assert_eq!(entry.outcome, Some(Outcome::ExpiredDefault));
    assert_eq!(
        db.lock().unwrap().sends["ask:s/q"],
        "Builds: Isolate (no answer within 1 min; default applied)"
    );
    server.abort();
}

#[tokio::test]
async fn withdrawal_cancels_deadline_and_cannot_close_another_session() {
    let (deps, db, server) = fixture().await;
    let req = request(json!({"expires_in_min":1}));
    accept(&deps, "s", "t", "q", &req).await.unwrap();
    accept(&deps, "other", "t", "q", &req).await.unwrap();
    let due = get(&deps, "s", "q").await.unwrap().expires_at.unwrap();
    let entry = withdraw(
        &deps,
        WithdrawRequest {
            session_id: "s".into(),
            question_id: "q".into(),
            reason: None,
            detail: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(entry.state, AskState::Withdrawn);
    assert_eq!(entry.outcome, Some(Outcome::Withdrawn));
    assert!(!deps.ask_timers.is_armed("ask-expiry:s/q"));
    expire(&deps, "s", "q", due).await.unwrap();
    assert!(db.lock().unwrap().sends.is_empty());
    assert_eq!(
        get(&deps, "other", "q").await.unwrap().state,
        AskState::Open
    );
    assert!(
        answer(&deps, response("s", "q"))
            .await
            .unwrap_err()
            .to_string()
            .contains("withdrawn")
    );
    server.abort();
}

#[tokio::test]
async fn dismissal_tells_the_agent_nothing_and_releases_the_wait_after_the_last_question() {
    let (deps, db, server) = fixture().await;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    record.ask_step = Some(record.step);
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
    // Any class may be dismissed silently, a security question included.
    let sensitive = request(json!({"about":{"class":"security"}, "expires_in_min":1}));
    accept(&deps, "s", "t", "q1", &sensitive).await.unwrap();
    accept(&deps, "s", "t", "q2", &request(json!({})))
        .await
        .unwrap();
    let by = || AnswerBy {
        channel: Channel::Chat,
        user: None,
    };
    let dismiss_one = |question: &str| DismissRequest {
        session_id: "s".into(),
        question_id: question.into(),
        by: by(),
    };

    let first = dismiss(&deps, dismiss_one("q1")).await.unwrap();
    assert_eq!(first.state, AskState::Dismissed);
    assert_eq!(first.outcome, Some(Outcome::Dismissed));
    assert_eq!(first.answer_text, None);
    assert!(!deps.ask_timers.is_armed("ask-expiry:s/q1"));
    // Only q1 closed; q2 still waits, so the turn still ends on a question.
    assert_eq!(get(&deps, "s", "q2").await.unwrap().state, AskState::Open);
    let turn = |deps: &Deps| {
        let deps = deps.clone();
        async move {
            crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
                .await
                .unwrap()
                .unwrap()
        }
    };
    assert_eq!(turn(&deps).await.ask_step, Some(record.step));
    assert!(db.lock().unwrap().statuses.is_empty());

    dismiss(&deps, dismiss_one("q2")).await.unwrap();
    assert_eq!(turn(&deps).await.ask_step, None);
    let statuses = db.lock().unwrap().statuses.clone();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0]["status"], "done");
    assert!(
        statuses[0]
            .get("reason")
            .is_none_or(|reason| reason.is_null()),
        "{statuses:?}"
    );

    // Nothing reached the agent, and a closed question stays closed.
    assert!(db.lock().unwrap().sends.is_empty());
    assert_eq!(db.lock().unwrap().events.len(), 2);
    assert!(dismiss(&deps, dismiss_one("q1")).await.is_err());
    server.abort();
}

// Prevents: a chat that reads "awaiting answer" for good after the agent
// took its last question back.
#[tokio::test]
async fn a_withdrawal_releases_the_wait_after_the_last_question() {
    let (deps, db, server) = fixture().await;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    record.ask_step = Some(record.step);
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
    accept(
        &deps,
        "s",
        "t",
        "q",
        &request(json!({"keep_working": true})),
    )
    .await
    .unwrap();
    assert!(get(&deps, "s", "q").await.unwrap().keep_working);
    let taken_back = WithdrawRequest {
        session_id: "s".into(),
        question_id: "q".into(),
        reason: None,
        detail: None,
    };
    {
        // As from inside the agent's own step, which holds the session lock.
        let _step = deps.locks.guard("s").await;
        let withdrawn = withdraw(&deps, taken_back);
        tokio::time::timeout(std::time::Duration::from_secs(5), withdrawn)
            .await
            .expect("a withdrawal never waits for the session lock")
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while db.lock().unwrap().statuses.is_empty() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the status is written again");
    let statuses = db.lock().unwrap().statuses.clone();
    assert_eq!(statuses[0]["status"], "done");
    assert!(statuses[0].get("reason").is_none_or(Value::is_null));
    server.abort();
}

// Prevents: "Could not dismiss the question" after minutes, for a question
// that is long closed: a step holds the session lock while its calls run.
#[tokio::test]
async fn a_dismissal_never_waits_for_a_running_step() {
    let (deps, _db, server) = fixture().await;
    accept(
        &deps,
        "s",
        "t",
        "q",
        &request(json!({"keep_working": true})),
    )
    .await
    .unwrap();
    let req = json!({"session_id":"s","question_id":"q","by":{"channel":"chat"}});
    let _step = deps.locks.guard("s").await;
    let dismissed = dismiss(&deps, serde_json::from_value(req).unwrap());
    let entry = tokio::time::timeout(std::time::Duration::from_secs(5), dismissed)
        .await
        .expect("a dismissal never waits for the session lock")
        .unwrap();
    assert_eq!(entry.state, AskState::Dismissed);
    server.abort();
}

// Prevents: the answer to the question of an agent that kept working closing
// another question, the one its turn ended on, unanswered.
#[tokio::test]
async fn an_answer_with_lines_closes_only_the_card_it_answers() {
    let (deps, db, server) = fixture().await;
    let working = request(json!({"keep_working": true}));
    accept(&deps, "s", "t", "working", &working).await.unwrap();
    let mut last = request(json!({}));
    last.questions[0].header = "Scope".into();
    accept(&deps, "s", "t", "last", &last).await.unwrap();
    let after = AgentMessage::now_ms() + 60_000;
    let settled = settle_by_message(&deps, "s", after, "Builds: Isolate")
        .await
        .unwrap();
    assert_eq!(settled.len(), 1);
    assert_eq!(state_of(&db, "s", "working"), "answered");
    assert_eq!(state_of(&db, "s", "last"), "open");
    // Two cards with one header: the options say which of them it answers.
    let mut twin = request(json!({"keep_working": true}));
    twin.questions[0].header = "Scope".into();
    accept(&deps, "s", "t", "twin", &twin).await.unwrap();
    let mut other = twin.clone();
    other.questions[0].options[0].label = "Repo".into();
    accept(&deps, "s", "t", "other", &other).await.unwrap();
    settle_by_message(&deps, "s", after, "Scope: Repo")
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "other"), "answered");
    assert_eq!(state_of(&db, "s", "twin"), "open");
    assert_eq!(state_of(&db, "s", "last"), "open");
    // Words of the person's own that fit two cards alike close neither.
    let words = "Scope: only the part that was asked for";
    let settled = settle_by_message(&deps, "s", after, words).await.unwrap();
    assert!(settled.is_empty());
    assert_eq!(state_of(&db, "s", "twin"), "open");
    assert_eq!(state_of(&db, "s", "last"), "open");
    // They close the one card that has a line for more of them.
    let ended_on = json!({"questions":[
        {"header":"Scope","question":"Where?","options":[{"label":"Here"},{"label":"There"}]},
        {"header":"Tests","question":"Which?","options":[{"label":"All"},{"label":"None"}]}]});
    let ended_on = serde_json::from_value(ended_on).unwrap();
    accept(&deps, "s", "t", "both", &ended_on).await.unwrap();
    settle_by_message(&deps, "s", after, "Scope: Here\nTests: only the slow ones")
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "both"), "answered");
    assert_eq!(state_of(&db, "s", "twin"), "open");
    assert_eq!(state_of(&db, "s", "last"), "open");
    accept(&deps, "s", "t", "final", &request(json!({})))
        .await
        .unwrap();
    // Any other message still answers the question the turn ended on.
    settle_by_message(&deps, "s", after, "The whole repository")
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "final"), "answered");
    server.abort();
}

// Prevents: one answer closing two questions of agents that kept working, one of
// them never answered.
#[tokio::test]
async fn an_answer_that_fits_two_working_cards_closes_neither() {
    for text in ["Builds: Isolate", "Builds: whatever is faster"] {
        let (deps, db, server) = fixture().await;
        let working = request(json!({"keep_working": true}));
        for question in ["one", "two"] {
            accept(&deps, "s", "t", question, &working).await.unwrap();
        }
        let after = AgentMessage::now_ms() + 60_000;
        let settled = settle_by_message(&deps, "s", after, text).await.unwrap();
        assert!(settled.is_empty(), "{text}");
        assert_eq!(state_of(&db, "s", "one"), "open");
        assert_eq!(state_of(&db, "s", "two"), "open");
        // Closed by name, the other is the only one left that it fits.
        let req = json!({"session_id":"s","question_id":"one","by":{"channel":"chat"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        answer(&deps, serde_json::from_value(req).unwrap())
            .await
            .unwrap();
        let later = AgentMessage::now_ms() + 120_000;
        let settled = settle_by_message(&deps, "s", later, text).await.unwrap();
        assert_eq!(settled.len(), 1, "{text}");
        assert_eq!(state_of(&db, "s", "two"), "answered");
        server.abort();
    }
}

// Prevents: the message that closed a working agent's card closing another one
// too, when it is looked at again: by a second try, or by the boot heal.
#[tokio::test]
async fn a_message_stays_the_answer_of_the_card_it_closed() {
    let (deps, db, server) = fixture().await;
    let working = request(json!({"keep_working": true}));
    accept(&deps, "s", "t", "working", &working).await.unwrap();
    let mut last = request(json!({}));
    last.questions[0].header = "Scope".into();
    accept(&deps, "s", "t", "last", &last).await.unwrap();
    let say = async |key: &str, text: &str| {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let at = AgentMessage::now_ms();
        let row = user_row(&sent_with_key(&db, key, "s", true), text, at, None);
        let mut db = db.lock().unwrap();
        db.transcripts.entry("s".into()).or_default().push(row);
        at
    };
    let at = say("k1", "Builds: Isolate").await;
    for closed in [1, 0] {
        let settled = settle_by_message(&deps, "s", at, "Builds: Isolate").await;
        assert_eq!(settled.unwrap().len(), closed);
        assert_eq!(state_of(&db, "s", "last"), "open");
    }
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 0);
    assert_eq!(state_of(&db, "s", "working"), "answered");
    assert_eq!(state_of(&db, "s", "last"), "open");
    // Edited while it waited in the queue, it has a later stamp than its card.
    {
        let mut db = db.lock().unwrap();
        let row = &mut db.transcripts.get_mut("s").unwrap()[0]["message"];
        row["timestamp"] = json!(AgentMessage::now_ms() + 1);
        row["content"][0]["text"] = json!("Builds: Isolate, but cache it");
    }
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 0);
    assert_eq!(state_of(&db, "s", "last"), "open");
    // The next message is the answer to the card that is left.
    say("k2", "The whole repository").await;
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 1);
    let last = get(&deps, "s", "last").await.unwrap();
    assert_eq!(last.answer_text.as_deref(), Some("The whole repository"));
    server.abort();
}

// Prevents: the same question asked twice, and the second answer lost when the
// harness stops before it closes the card. Where a message closed the first one,
// it may be that message, edited in the queue, that stands behind the second.
#[tokio::test]
async fn an_earlier_card_that_no_message_closed_holds_no_later_answer_back() {
    for (closed_by, healed) in [("its card", 1), ("the asker", 1), ("a message", 0)] {
        let (deps, db, server) = fixture().await;
        let working = request(json!({"keep_working": true}));
        let pause = || tokio::time::sleep(std::time::Duration::from_millis(5));
        accept(&deps, "s", "t", "one", &working).await.unwrap();
        pause().await;
        match closed_by {
            "its card" => {
                answer(&deps, response("s", "one")).await.unwrap();
            }
            "the asker" => {
                let req = json!({"session_id": "s", "question_id": "one"});
                withdraw(&deps, serde_json::from_value(req).unwrap())
                    .await
                    .unwrap();
            }
            _ => {
                let at = AgentMessage::now_ms();
                let settle = settle_by_message(&deps, "s", at, "Builds: Isolate");
                assert_eq!(settle.await.unwrap().len(), 1);
            }
        }
        assert_ne!(state_of(&db, "s", "one"), "open", "{closed_by}");
        pause().await;
        accept(&deps, "s", "t", "two", &working).await.unwrap();
        pause().await;
        let entry = sent_with_key(&db, "k", "s", true);
        let said = user_row(&entry, "Builds: Isolate", AgentMessage::now_ms(), None);
        let rows = vec![card_result("t", "one"), card_result("t", "two"), said];
        db.lock().unwrap().transcripts.insert("s".into(), rows);
        let pass = heal_answered(&deps, None).await.unwrap();
        assert_eq!(pass.settled, healed, "{closed_by}");
        let state = if healed == 1 { "answered" } else { "open" };
        assert_eq!(state_of(&db, "s", "two"), state, "{closed_by}");
        server.abort();
    }
}

// Prevents: a message that fitted two cards alike closing one of them after all
// once the other is dismissed and the harness starts again.
#[tokio::test]
async fn a_message_that_closed_neither_card_stays_no_answer() {
    let (deps, db, server) = fixture().await;
    let working = request(json!({"keep_working": true}));
    for question in ["one", "two"] {
        accept(&deps, "s", "t", question, &working).await.unwrap();
    }
    let say = async |key: &str| {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let at = AgentMessage::now_ms();
        let row = user_row(
            &sent_with_key(&db, key, "s", true),
            "Builds: Isolate",
            at,
            None,
        );
        let mut db = db.lock().unwrap();
        db.transcripts.entry("s".into()).or_default().push(row);
        at
    };
    let at = say("k1").await;
    let settle = settle_by_message(&deps, "s", at, "Builds: Isolate");
    assert!(settle.await.unwrap().is_empty());
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let req = json!({"session_id":"s","question_id":"one","by":{"channel":"chat"}});
    dismiss(&deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "one"), "dismissed");
    // Looked at again: by a second try, and by the boot heal.
    let settle = settle_by_message(&deps, "s", at, "Builds: Isolate");
    assert!(settle.await.unwrap().is_empty());
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 0);
    assert_eq!(state_of(&db, "s", "two"), "open");
    // Said once more, it can only mean the card that is left.
    say("k2").await;
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 1);
    assert_eq!(state_of(&db, "s", "two"), "answered");
    server.abort();
}

// Prevents: a remark to a working agent closing the question it still has
// open; the apps' own answer (one line per question) does close it.
#[tokio::test]
async fn only_an_answer_closes_the_card_of_an_agent_that_kept_working() {
    let (deps, db, server) = fixture().await;
    accept(
        &deps,
        "s",
        "t",
        "q",
        &request(json!({"keep_working": true})),
    )
    .await
    .unwrap();
    let after = AgentMessage::now_ms() + 1_000;
    for remark in [
        "Also update the README",
        "Buildscripts: gone",
        "Scope: Repo",
    ] {
        let settled = settle_by_message(&deps, "s", after, remark).await.unwrap();
        assert!(settled.is_empty(), "{remark}");
        assert_eq!(state_of(&db, "s", "q"), "open");
    }
    assert_eq!(
        waits_for_answer(&deps, "s").await.unwrap(),
        Some(Awaited::Person)
    );
    let settled = settle_by_message(&deps, "s", after, "Builds: my own words")
        .await
        .unwrap();
    assert_eq!(settled.len(), 1);
    assert_eq!(state_of(&db, "s", "q"), "answered");
    assert_eq!(waits_for_answer(&deps, "s").await.unwrap(), None);
    server.abort();
}

#[tokio::test]
async fn a_dismissed_settlement_for_the_ending_turn_releases_the_wait() {
    // A card with no ask entry (asked before entries existed): only a
    // settlement records its dismissal, with the turn that asked.
    let (deps, db, server) = fixture().await;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    record.ask_step = Some(record.step);
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
    let settle = |turn_id: Option<&str>, outcome: &str| {
        serde_json::from_value::<crate::functions::ask_settle::SettleRequest>(json!({
            "session_id": "s", "question_id": "legacy", "outcome": outcome, "turn_id": turn_id,
        }))
        .unwrap()
    };
    let ask_step = |deps: &Deps| {
        let deps = deps.clone();
        async move {
            crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
                .await
                .unwrap()
                .unwrap()
                .ask_step
        }
    };
    // Another turn's card, the card's own buttons (no turn id) and an
    // answer leave the wait alone.
    for req in [
        settle(Some("an-earlier-turn"), "dismissed"),
        settle(None, "dismissed"),
        settle(Some(&record.turn_id), "answered"),
    ] {
        crate::functions::ask_settle::settle(&deps, req)
            .await
            .unwrap();
        assert_eq!(ask_step(&deps).await, Some(record.step));
    }
    assert!(db.lock().unwrap().statuses.is_empty());
    // A new-style question still open keeps it waiting too.
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    crate::functions::ask_settle::settle(&deps, settle(Some(&record.turn_id), "dismissed"))
        .await
        .unwrap();
    assert_eq!(ask_step(&deps).await, Some(record.step));
    // Once nothing is open, dismissing the ending turn's card releases it.
    withdraw(
        &deps,
        WithdrawRequest {
            session_id: "s".into(),
            question_id: "q".into(),
            reason: None,
            detail: None,
        },
    )
    .await
    .unwrap();
    crate::functions::ask_settle::settle(&deps, settle(Some(&record.turn_id), "dismissed"))
        .await
        .unwrap();
    assert_eq!(ask_step(&deps).await, None);
    let statuses = db.lock().unwrap().statuses.clone();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0]["status"], "done");
    assert!(db.lock().unwrap().sends.is_empty());
    server.abort();
}

#[tokio::test]
async fn missing_session_does_not_get_recreated_by_an_answer() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().gone = true;
    let entry = answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(entry.outcome, Some(Outcome::NotDelivered));
    assert!(db.lock().unwrap().sends.is_empty());
    recover(&deps).await.unwrap();
    assert!(all(&deps).await.unwrap().is_empty());
    server.abort();
}

#[test]
fn structured_answers_match_the_chat_formatter_and_reject_invalid_answers() {
    let entry: Entry = serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
        "questions":[{"header":"Builds","question":"How?","options":[{"label":"Isolate"},{"label":"Allow-list"}]},
        {"header":"Channels","question":"Where?","multi_select":true,"options":[{"label":"Console"},{"label":"CLI"}]},
        {"header":"Region","question":"Which?","options":[{"label":"US"},{"label":"EU"}]},
        {"header":"Budget","question":"How much?","options":[{"label":"Low"},{"label":"High"}]}],
        "about":{},"asked_at":0,"on_expiry":"block","state":"open"})).unwrap();
    let answers = serde_json::from_value::<Vec<Answer>>(json!([
        {"header":"Builds","choice":"Isolate"},
        {"header":"Channels","choices":["CLI","Console"],"other":"  Mobile  "},
        {"header":"Region","other":"  eu-west-2  "},
        {"header":"Budget","skipped":true}
    ]))
    .unwrap();
    assert_eq!(
        answer_text(&entry, &answers).unwrap(),
        "Builds: Isolate\nChannels: Console, CLI, Mobile\nRegion: eu-west-2\nBudget: (skipped)"
    );
    let mut bad = answers.clone();
    bad[0].choice = Some("invented".into());
    assert!(answer_text(&entry, &bad).is_err());
    bad = answers.clone();
    bad[0].choices = Some(vec!["Isolate".into()]);
    assert!(answer_text(&entry, &bad).is_err());
    bad = answers.clone();
    bad[1].choices = Some(vec!["CLI".into(), "CLI".into()]);
    assert!(answer_text(&entry, &bad).is_err());
    bad = answers.clone();
    bad[0].header = "Wrong".into();
    assert!(answer_text(&entry, &bad).is_err());
    bad = answers.clone();
    bad[3].choice = Some("Low".into());
    assert!(answer_text(&entry, &bad).is_err());
    assert!(answer_text(&entry, &answers[..3]).is_err());
}

// Prevents: text typed for a question that takes only its options reaching
// the worker, which has nowhere to put it; and a free-text question having no answer.
#[test]
fn a_text_question_is_answered_with_text_and_a_fixed_choice_refuses_it() {
    let entry: Entry = serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
        "questions":[{"header":"Replicas","question":"How many?","options":[]},
        {"header":"TLS","question":"Use TLS?","free_text":false,"options":[{"label":"Yes"},{"label":"No"}]}],
        "about":{},"asked_at":0,"on_expiry":"block","state":"open"})).unwrap();
    let answers = |value: Value| serde_json::from_value::<Vec<Answer>>(value).unwrap();
    assert_eq!(
        answer_text(
            &entry,
            &answers(json!([{"header":"Replicas","other":" 3 "},{"header":"TLS","choice":"Yes"}]))
        )
        .unwrap(),
        "Replicas: 3\nTLS: Yes"
    );
    let typed =
        answers(json!([{"header":"Replicas","other":"3"},{"header":"TLS","other":"maybe"}]));
    assert!(answer_text(&entry, &typed).is_err());
    let empty = answers(json!([{"header":"Replicas","other":"  "},{"header":"TLS","choice":"No"}]));
    assert!(answer_text(&entry, &empty).is_err());
}

fn with_files(attachments: Value) -> Result<AnswerRequest, serde_json::Error> {
    serde_json::from_value(
        json!({"session_id":"s","question_id":"q","by":{"channel":"chat"},
        "answers":[{"header":"Builds","choice":"Isolate","attachments":attachments}]}),
    )
}

const PDF: &str = r#"{"type":"file","attachment_id":"a_1","name":"build plan.pdf","mime":"application/pdf","size":12}"#;
const PICTURE: &str = r#"{"type":"image","mime":"image/png","data":"aGk=","attachment_id":"a_2"}"#;

fn block(json: &str) -> Value {
    serde_json::from_str(json).unwrap()
}

#[test]
fn an_answer_takes_only_pictures_and_files() {
    for other in [
        json!({"type":"text","text":"hi"}),
        json!({"type":"function_call","id":"c","function_id":"f","arguments":{}}),
        json!({"type":"file","name":"no id","mime":"text/plain","size":1}),
    ] {
        assert!(with_files(json!([other])).is_err(), "{other}");
    }
    assert!(with_files(json!([block(PDF), block(PICTURE)])).is_ok());
}

// Prevents: an answer of only files refused as empty, files on a question
// that takes only its options, and a worker's card swallowing files its
// agent never gets.
#[test]
fn files_answer_a_question_that_takes_them() {
    let entry = |deliver_to: Value, takes_files: bool, free_text: bool| -> Entry {
        let mut questions = json!(request(json!({})).questions);
        questions[0]["free_text"] = json!(free_text);
        serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
            "questions":questions,"about":{},"asked_at":0,"on_expiry":"block","state":"open",
            "deliver_to":deliver_to,"takes_files":takes_files}))
        .unwrap()
    };
    let text = |entry: &Entry, answer: Value| {
        let answers: Vec<Answer> = serde_json::from_value(json!([answer])).unwrap();
        answer_text(entry, &answers)
    };
    let only = json!({"header":"Builds","attachments":[block(PDF), block(PICTURE)]});
    let own = entry(Value::Null, true, true);
    assert_eq!(
        text(&own, only.clone()).unwrap(),
        "Builds: (attached: build plan.pdf, image)"
    );
    let picked = json!({"header":"Builds","choice":"Isolate","attachments":[block(PDF)]});
    assert_eq!(
        text(&own, picked).unwrap(),
        "Builds: Isolate (attached: build plan.pdf)"
    );
    let skipped = json!({"header":"Builds","skipped":true,"attachments":[block(PDF)]});
    assert!(text(&own, skipped).is_err());
    let empty =
        json!({"header":"Builds","attachments":[{"type":"image","mime":"image/png","data":""}]});
    assert!(text(&own, empty).is_err());
    assert!(text(&entry(Value::Null, true, false), only.clone()).is_err());
    let refused = text(&entry(json!("acp-fake"), false, true), only.clone()).unwrap_err();
    assert!(refused.to_string().contains("takes no files"), "{refused}");
    assert!(text(&entry(json!("acp-fake"), true, true), only).is_ok());
}

// Prevents: pictures that make a frame larger than the engine takes, for the
// swap that closes the entry or for the listing every other chat reads.
#[tokio::test]
async fn a_pictures_bytes_stay_out_of_listings_and_of_a_deleted_chats_entry() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let picture = |bytes: usize| json!({"type":"image","mime":"image/png","data":"a".repeat(bytes),"attachment_id":"a_2"});
    let half = MAX_ANSWER_IMAGE_BYTES / 2;
    let too_large = with_files(json!([picture(half), picture(half + 1)])).unwrap();
    let refused = answer(&deps, too_large).await.unwrap_err().to_string();
    assert!(refused.contains("send some of them as files"), "{refused}");
    assert_eq!(state_of(&db, "s", "q"), "open");

    // An answer still on its way when its chat is deleted.
    let before = get(&deps, "s", "q").await.unwrap();
    let reserved = reserve(&before, with_files(json!([block(PICTURE)])).unwrap()).unwrap();
    assert!(cas(&deps, Some(&before), &reserved).await.unwrap());
    let kept = get(&deps, "s", "q").await.unwrap();
    assert_eq!(kept, reserved, "a retry still has the bytes");
    let bytes = |entry: &Entry| json!(entry)["answers"][0]["attachments"][0]["data"].clone();
    let listed = list(&deps, ListRequest::default()).await.unwrap().entries;
    assert_eq!(
        (bytes(&kept), bytes(&listed[0])),
        (json!("aGk="), json!(""))
    );
    purge(&deps, "s").await.unwrap();
    let event = db.lock().unwrap().events[0].clone();
    let file = &event["answers"][0]["attachments"][0];
    assert_eq!(
        (&file["data"], &file["attachment_id"]),
        (&json!(""), &json!("a_2"))
    );
    server.abort();
}

// Prevents: answers with pictures that can't be delivered adding up to a listing
// the engine doesn't take, which every chat and the next start need.
#[tokio::test]
async fn pictures_on_their_way_leave_room_for_the_listing() {
    let (deps, db, server) = fixture().await;
    let picture =
        |bytes: usize| json!([{"type":"image","mime":"image/png","data":"a".repeat(bytes)}]);
    let send = |question: &str, bytes: usize| AnswerRequest {
        question_id: question.into(),
        ..with_files(picture(bytes)).unwrap()
    };
    for question in ["one", "two", "three"] {
        accept(&deps, "s", "t", question, &request(json!({})))
            .await
            .unwrap();
    }
    // Two answers whose delivery hangs.
    for (question, bytes) in [
        ("one", MAX_ANSWER_IMAGE_BYTES),
        ("two", MAX_WAITING_IMAGE_BYTES - MAX_ANSWER_IMAGE_BYTES),
    ] {
        let before = get(&deps, "s", question).await.unwrap();
        let next = reserve(&before, send(question, bytes)).unwrap();
        let room = room_for_images(&deps, &next).await.unwrap();
        assert!(room.is_some(), "{question}");
        assert!(cas(&deps, Some(&before), &next).await.unwrap());
    }
    let refused = answer(&deps, send("three", 1)).await.unwrap_err();
    assert!(
        refused.to_string().contains("send them as files"),
        "{refused}"
    );
    assert_eq!(state_of(&db, "s", "three"), "open");
    // Once they have arrived there is room again.
    recover(&deps).await.unwrap();
    settles_to(&db, "s", "one", "answered").await;
    answer(&deps, send("three", MAX_ANSWER_IMAGE_BYTES))
        .await
        .unwrap();
    server.abort();
}

// Prevents: a refused file closing the card, so the answer is lost.
#[tokio::test]
async fn a_worker_card_that_takes_no_files_stays_open() {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().worker_answer = json!({"delivered": true});
    for (question, takes_files) in [("none", false), ("files", true)] {
        let req = request(json!({ "takes_files": takes_files }));
        accept_with(&deps, "s", "t", question, &req, Some("acp-fake".into()))
            .await
            .unwrap();
    }
    let send = |question: &str| AnswerRequest {
        question_id: question.into(),
        ..with_files(json!([block(PDF), block(PICTURE)])).unwrap()
    };
    assert!(answer(&deps, send("none")).await.is_err());
    assert_eq!(state_of(&db, "s", "none"), "open");
    assert!(db.lock().unwrap().worker_answers.is_empty());

    let closed = answer(&deps, send("files")).await.unwrap();
    assert_eq!(closed.outcome, Some(Outcome::Answered));
    let handed = db.lock().unwrap().worker_answers[0].clone();
    assert_eq!(
        handed["answers"][0]["attachments"],
        json!([block(PDF), block(PICTURE)])
    );
    // The closed entry keeps the picture's id, not its bytes.
    let kept = json!(get(&deps, "s", "files").await.unwrap());
    let kept = &kept["answers"][0]["attachments"];
    assert_eq!(kept[0], block(PDF));
    assert_eq!(
        (&kept[1]["data"], &kept[1]["attachment_id"]),
        (&json!(""), &json!("a_2"))
    );
    server.abort();
}

/// The same cases as harness/ui `lib/ask.test.ts` `dismissText`: the two
/// must build the same text.
#[test]
fn a_dismissal_names_the_cards_questions() {
    let questions: Vec<crate::ask::AskQuestion> = serde_json::from_value(json!([
        {"header":"Colour","question":"Which colour?  It sets the theme.\nPick one.","options":[{"label":"Red"},{"label":"Blue"}]},
        {"header":" Days ","question":"Pick days","options":[{"label":"Mon"},{"label":"Tue"}]},
        {"header":"Long","question":"x".repeat(130),"options":[{"label":"A"},{"label":"B"}]},
    ]))
    .unwrap();
    assert_eq!(
        dismiss_text(&questions),
        format!(
            "I dismissed your question card without answering it:\n\
             - Colour: \"Which colour?\"\n\
             - Days: \"Pick days\"\n\
             - Long: \"{}…\"\n\
             Go on with your best judgement on these; ask again later only if you really must.",
            "x".repeat(119)
        )
    );
}

#[test]
fn dismissal_only_allows_the_three_approved_classes() {
    let req = response("s", "q");
    let mut entry: Entry = serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
        "questions":request(json!({})).questions,"about":{},"asked_at":0,"on_expiry":"block","state":"open"})).unwrap();
    let dismiss = || AnswerRequest {
        answers: None,
        dismissed: true,
        ..req.clone()
    };
    for class in [AskClass::Scope, AskClass::Routine, AskClass::RunHealth] {
        entry.about.class = class;
        assert_eq!(
            reserve(&entry, dismiss()).unwrap().answer_text.as_deref(),
            Some(dismiss_text(&entry.questions).as_str())
        );
    }
    for class in [
        AskClass::Security,
        AskClass::Publish,
        AskClass::ExternalCost,
        AskClass::Data,
    ] {
        entry.about.class = class;
        assert!(reserve(&entry, dismiss()).is_err());
    }
}

#[tokio::test]
async fn an_agent_cannot_forge_the_withdrawal_session() {
    let (deps, db, server) = fixture().await;
    deps.liveness.remember_live("mine", deps.liveness.stamp());
    let policy = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec![],
        expose: Default::default(),
        ..Default::default()
    }));
    let result = crate::functions::observe::invoke(
        &deps,
        &deps.engine().await,
        &policy,
        WITHDRAW_ID,
        None,
        &json!({"session_id":"someone-else", "question_id":"q"}),
        "mine",
        false,
        None,
    )
    .await;
    assert!(!result.is_error, "{result:?}");
    assert_eq!(
        db.lock().unwrap().withdrawn,
        Some(json!({"session_id":"mine", "question_id":"q"}))
    );
    server.abort();
}

#[tokio::test]
async fn a_transient_delivery_error_retries_without_a_reboot_or_worker_event() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().fail_send = true;
    assert!(answer(&deps, response("s", "q")).await.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if get(&deps, "s", "q").await.unwrap().state == AskState::Answered {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        db.lock().unwrap().idem_reads,
        ["ask:s/q", "ask:s/q", "ask:s/q"]
    );
    assert_eq!(db.lock().unwrap().sends.len(), 1);
    server.abort();
}

#[tokio::test]
async fn delivery_keeps_retrying_after_more_than_five_failures() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let before = get(&deps, "s", "q").await.unwrap();
    let reserved = reserve(&before, response("s", "q")).unwrap();
    assert!(cas(&deps, Some(&before), &reserved).await.unwrap());
    db.lock().unwrap().fail_sends = 7;
    // Zero delay exercises successive retries without waiting out the backoff.
    retry(&deps, &reserved, 0);
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if get(&deps, "s", "q").await.unwrap().state == AskState::Answered {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    // Seven failed lookups, then delivery lookup and the private ledger write read.
    assert_eq!(db.lock().unwrap().idem_reads.len(), 9);
    assert_eq!(db.lock().unwrap().sends.len(), 1);
    assert!(!deps.ask_timers.is_armed("ask-retry:s/q"));
    server.abort();
}

#[tokio::test]
async fn failed_recovery_delivery_keeps_booting_and_retries() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let before = get(&deps, "s", "q").await.unwrap();
    let reserved = reserve(&before, response("s", "q")).unwrap();
    assert!(cas(&deps, Some(&before), &reserved).await.unwrap());
    db.lock().unwrap().fail_send = true;
    recover(&deps).await.unwrap();
    assert!(deps.ask_timers.is_armed("ask-retry:s/q"));
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        loop {
            if get(&deps, "s", "q").await.unwrap().state == AskState::Answered {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(db.lock().unwrap().idem_reads.len(), 3);
    assert_eq!(db.lock().unwrap().sends.len(), 1);
    server.abort();
}

#[tokio::test]
async fn purge_withdraws_open_expired_and_reserved_questions_before_removing_them() {
    let (deps, db, server) = fixture().await;
    for (id, state) in [
        ("open", AskState::Open),
        ("expired", AskState::Expired),
        ("reserved", AskState::Answering),
    ] {
        accept(&deps, "s", "t", id, &request(json!({"expires_in_min":1})))
            .await
            .unwrap();
        db.lock().unwrap().rows.get_mut(&format!("s/{id}")).unwrap()["state"] = json!(state);
    }
    purge(&deps, "s").await.unwrap();
    assert_eq!(open_count(&deps, "s").await.unwrap(), 0);
    let store = db.lock().unwrap();
    assert!(store.rows.is_empty());
    assert_eq!(store.events.len(), 3);
    for payload in &store.events {
        assert_eq!(payload["state"], "withdrawn");
        assert_eq!(payload["outcome"], "withdrawn");
        assert_eq!(payload["about"]["ticket"], "KAN-597");
        assert!(payload["settled_at"].is_i64());
    }
    assert!(deps.ask_timers.is_empty());
    server.abort();
}

#[tokio::test]
async fn malformed_rows_do_not_break_listing_counts_recovery_or_deletion() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock()
        .unwrap()
        .rows
        .insert("broken".into(), json!({"state":"unknown"}));
    assert_eq!(
        list(&deps, ListRequest::default())
            .await
            .unwrap()
            .entries
            .len(),
        1
    );
    assert_eq!(open_count(&deps, "s").await.unwrap(), 1);
    recover(&deps).await.unwrap();
    purge(&deps, "s").await.unwrap();
    assert!(all(&deps).await.unwrap().is_empty());
    assert!(db.lock().unwrap().rows.contains_key("broken"));
    server.abort();
}

/// The row of `question` as a later harness could have written it.
fn has_more_than_is_read(db: &Arc<Mutex<Store>>, question: &str) {
    let mut db = db.lock().unwrap();
    let row = db.rows.get_mut(&format!("s/{question}")).unwrap();
    row["of_later"] = json!(true);
    row["questions"][0]["options"][0]["of_later"] = json!("more");
}

/// What `work` answers. It fails here where it would try again without end.
async fn ends<T>(work: impl Future<Output = T>) -> T {
    let limit = std::time::Duration::from_secs(5);
    tokio::time::timeout(limit, work).await.expect("it ends")
}

// Prevents: after going back to an earlier harness, a card that nobody can close.
#[tokio::test]
async fn a_card_of_a_later_harness_can_be_closed() {
    let (deps, db, server) = fixture().await;
    for question in ["answered", "dismissed", "withdrawn"] {
        accept(&deps, "s", "t", question, &request(json!({})))
            .await
            .unwrap();
        has_more_than_is_read(&db, question);
    }
    let dismissal = json!({"session_id":"s","question_id":"dismissed","by":{"channel":"chat"}});
    dismiss(&deps, serde_json::from_value(dismissal).unwrap())
        .await
        .unwrap();
    let withdrawal = json!({"session_id":"s","question_id":"withdrawn"});
    withdraw(&deps, serde_json::from_value(withdrawal).unwrap())
        .await
        .unwrap();
    ends(answer(&deps, response("s", "answered")))
        .await
        .unwrap();
    for question in ["answered", "dismissed", "withdrawn"] {
        assert_eq!(state_of(&db, "s", question), question);
    }
    server.abort();
}

// Prevents: a harness that never gets ready, because it goes on delivering an
// answer a later one had begun to.
#[tokio::test]
async fn an_answer_a_later_harness_was_delivering_arrives() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().fail_close = true;
    assert!(answer(&deps, response("s", "q")).await.is_err());
    assert_eq!(state_of(&db, "s", "q"), "answering");
    has_more_than_is_read(&db, "q");
    ends(recover(&deps)).await.unwrap();
    assert_eq!(state_of(&db, "s", "q"), "answered");
    server.abort();
}

// Prevents: a chat whose deletion never ends.
#[tokio::test]
async fn a_card_of_a_later_harness_goes_with_its_chat() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    has_more_than_is_read(&db, "q");
    ends(purge(&deps, "s")).await.unwrap();
    assert!(db.lock().unwrap().rows.is_empty());
    server.abort();
}

// Prevents: a card that changed meanwhile being taken for the one that was read.
#[tokio::test]
async fn a_card_of_a_later_harness_that_changed_is_not_overwritten() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let read = get(&deps, "s", "q").await.unwrap();
    has_more_than_is_read(&db, "q");
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["state"] = json!("expired");
    let next = Entry {
        state: AskState::Withdrawn,
        ..read.clone()
    };
    assert!(!cas(&deps, Some(&read), &next).await.unwrap());
    assert_eq!(state_of(&db, "s", "q"), "expired");
    server.abort();
}

#[tokio::test]
async fn purge_preserves_reserved_answers_and_dismissals_as_not_delivered() {
    let (deps, db, server) = fixture().await;
    for dismissed in [false, true] {
        let id = if dismissed { "dismissed" } else { "answered" };
        accept(&deps, "s", "t", id, &request(json!({})))
            .await
            .unwrap();
        let before = get(&deps, "s", id).await.unwrap();
        let mut req = response("s", id);
        if dismissed {
            req.answers = None;
            req.dismissed = true;
        }
        let reserved = reserve(&before, req).unwrap();
        assert!(cas(&deps, Some(&before), &reserved).await.unwrap());
    }
    purge(&deps, "s").await.unwrap();
    assert!(all(&deps).await.unwrap().is_empty());
    let store = db.lock().unwrap();
    assert_eq!(store.events.len(), 2);
    for event in &store.events {
        assert_eq!(event["outcome"], "not_delivered");
        assert_eq!(
            event["by"],
            json!({"channel":"control-plane", "user":"person"})
        );
        if event["question_id"] == "dismissed" {
            assert_eq!(event["state"], "dismissed");
            assert_eq!(
                event["answer_text"],
                dismiss_text(&request(json!({})).questions)
            );
        } else {
            assert_eq!(event["state"], "answered");
            assert_eq!(event["answer_text"], "Builds: Isolate");
        }
    }
    server.abort();
}

#[tokio::test]
async fn answer_during_block_expiry_delivery_is_busy_then_accepts_retry() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({"expires_in_min":1})))
        .await
        .unwrap();
    let before = get(&deps, "s", "q").await.unwrap();
    let reserved = expiry_reservation(&before).unwrap();
    assert!(cas(&deps, Some(&before), &reserved).await.unwrap());
    let error = answer(&deps, response("s", "q")).await.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("ask_busy: expiry notice in delivery, retry")
    );
    assert_eq!(open_count(&deps, "s").await.unwrap(), 1);
    deliver_once(&deps, reserved).await.unwrap();
    let answered = answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(answered.outcome, Some(Outcome::Answered));
    assert_eq!(
        db.lock().unwrap().idem_reads,
        ["ask-expiry:s/q", "ask-expiry:s/q", "ask:s/q", "ask:s/q"]
    );
    server.abort();
}

#[tokio::test]
async fn answer_retries_reservation_when_expiry_completed_after_its_read() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({"expires_in_min":1})))
        .await
        .unwrap();
    db.lock().unwrap().expire_on_reserve = true;
    let entry = answer(&deps, response("s", "q")).await.unwrap();
    assert_eq!(entry.outcome, Some(Outcome::Answered));
    assert_eq!(db.lock().unwrap().idem_reads, ["ask:s/q", "ask:s/q"]);
    server.abort();
}

#[test]
fn answer_request_tolerates_the_engine_caller_stamp() {
    // kanban::question::answer forwards worker-to-worker; the engine stamps
    // _caller_worker_id on the payload, which must not fail the parse.
    let request: AnswerRequest = serde_json::from_value(serde_json::json!({
        "session_id": "s",
        "question_id": "q",
        "dismissed": true,
        "by": { "channel": "kanban", "user": "user" },
        "_caller_worker_id": "kanban-1",
    }))
    .unwrap();
    assert!(request.dismissed);
}

#[test]
fn an_answer_from_a_notification_names_its_channel() {
    // permission-requests D2/D171: the apps answer from a notification's
    // Allow once / Deny with `by.channel: "notification"`.
    let request: AnswerRequest = serde_json::from_value(serde_json::json!({
        "session_id": "s",
        "question_id": "q",
        "answers": [{ "header": "Permission", "choice": "Allow once" }],
        "by": { "channel": "notification", "user": "Pixel · 3f2a" },
    }))
    .unwrap();
    let by = request.by;
    assert_eq!(by.channel, Channel::Notification);
    assert_eq!(serde_json::to_value(&by.channel).unwrap(), "notification");
}

#[tokio::test]
async fn an_answer_being_delivered_still_counts_as_open() {
    // Board dispatch reads open_asks when a turn ends; a reservation not yet
    // delivered must keep the card in progress.
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().rows.get_mut("s/q").unwrap()["state"] = json!("answering");
    assert_eq!(open_count(&deps, "s").await.unwrap(), 1);
    server.abort();
}

fn permission_request() -> AskRequest {
    serde_json::from_value(
        json!({"questions":[{"header":"Permission","question":"Run ls",
        "options":[{"label":"Allow once"},{"label":"Reject"}]}],"about":{"class":"security"}}),
    )
    .unwrap()
}

fn permission_answer(question: &str) -> AnswerRequest {
    serde_json::from_value(json!({"session_id":"s","question_id":question,
        "answers":[{"header":"Permission","choice":"Allow once"}],"by":{"channel":"chat"}}))
    .unwrap()
}

// Prevents: the answer to a harness worker's card starting an iii turn on a
// session another harness runs, instead of reaching the waiting agent.
#[tokio::test]
async fn an_answer_to_a_worker_card_goes_to_its_namespace() {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().worker_answer = json!({"delivered": true});
    accept_with(
        &deps,
        "s",
        "t",
        "q",
        &permission_request(),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();

    let entry = answer(&deps, permission_answer("q")).await.unwrap();

    assert_eq!(entry.state, AskState::Answered);
    assert_eq!(entry.outcome, Some(Outcome::Answered));
    assert_eq!(get(&deps, "s", "q").await.unwrap(), entry);
    let store = db.lock().unwrap();
    assert_eq!(
        store.worker_answers,
        [json!({"session_id":"s","turn_id":"t","question_id":"q",
            "answers":[{"header":"Permission","choice":"Allow once"}],
            "answer_text":"Permission: Allow once","dismissed":false,
            "by":{"channel":"chat"}})]
    );
    assert!(store.idem_reads.is_empty() && store.sends.is_empty());
    assert!(
        !store
            .calls
            .iter()
            .any(|id| id == "harness::send" || id == "session::append"),
        "{:?}",
        store.calls
    );
    assert_eq!(store.events.len(), 1);
    assert_eq!(store.events[0]["outcome"], "answered");
    server.abort();
}

// Prevents: an answer retried into an agent whose request is gone, or
// replayed as a message the worker never asked for.
#[tokio::test]
async fn an_undelivered_answer_settles_not_delivered_without_retry() {
    let (deps, db, server) = fixture().await;
    for (question, reply) in [
        ("refused", json!({"delivered": false})),
        ("failed", Value::Null),
    ] {
        db.lock().unwrap().worker_answer = reply;
        accept_with(
            &deps,
            "s",
            "t",
            question,
            &permission_request(),
            Some("acp-fake".into()),
        )
        .await
        .unwrap();

        let entry = answer(&deps, permission_answer(question)).await.unwrap();

        assert_eq!(entry.state, AskState::Answered, "{question}");
        assert_eq!(entry.outcome, Some(Outcome::NotDelivered), "{question}");
        assert!(!deps.ask_timers.is_armed(&format!("ask-retry:s/{question}")));
        // A read after the fire-and-forget settle event orders it before the checks.
        assert_eq!(get(&deps, "s", question).await.unwrap(), entry);
    }
    let store = db.lock().unwrap();
    assert_eq!(store.worker_answers.len(), 2);
    assert!(store.idem_reads.is_empty() && store.sends.is_empty());
    assert_eq!(store.events.len(), 2);
    server.abort();
}

#[test]
fn stored_entries_without_deliver_to_still_parse() {
    let entry: Entry = serde_json::from_value(json!({"session_id":"s","question_id":"q","turn_id":"t",
        "questions":request(json!({})).questions,"about":{},"asked_at":0,"on_expiry":"block","state":"open"})).unwrap();
    assert_eq!(entry.deliver_to, None);
    assert!(
        serde_json::to_value(&entry)
            .unwrap()
            .get("deliver_to")
            .is_none()
    );
}

// Prevents: a reservation not yet delivered, or a "no answer within N min"
// notice, rendered to the next agent as the person's answer.
#[tokio::test]
async fn answer_texts_keep_only_settled_answers_of_the_session() {
    let (deps, db, server) = fixture().await;
    let row = |session: &str, question: &str, state: &str, outcome: Value, answer: Option<&str>| {
        let mut row = json!({"session_id": session, "question_id": question, "turn_id": "t",
            "questions": [{"header": "Builds", "question": "How?",
                "options": [{"label": "Isolate"}, {"label": "Allow-list"}]}],
            "about": {}, "asked_at": 0, "on_expiry": "block", "state": state, "outcome": outcome});
        if let Some(text) = answer {
            row["answer_text"] = json!(text);
        }
        (format!("{session}/{question}"), row)
    };
    db.lock().unwrap().rows.extend([
        row(
            "s",
            "answered",
            "answered",
            json!("answered"),
            Some("Builds: Isolate"),
        ),
        row(
            "s",
            "default",
            "answered",
            json!("expired_default"),
            Some("Builds: Isolate (default)"),
        ),
        row(
            "s",
            "go_on",
            "dismissed",
            json!("dismissed"),
            Some("Go on with your judgement"),
        ),
        row("s", "cleared", "dismissed", json!("dismissed"), None),
        row(
            "s",
            "reserved",
            "answering",
            json!("answered"),
            Some("Builds: Allow-list"),
        ),
        row(
            "s",
            "blocked",
            "expired",
            Value::Null,
            Some("No answer within 5 min to: Builds."),
        ),
        row(
            "s",
            "lost",
            "answered",
            json!("not_delivered"),
            Some("Builds: Isolate"),
        ),
        row(
            "other",
            "answered",
            "answered",
            json!("answered"),
            Some("Builds: Isolate"),
        ),
    ]);
    assert_eq!(
        answer_texts(&deps, "s").await.unwrap(),
        HashMap::from([
            ("answered".to_string(), "Builds: Isolate".to_string()),
            (
                "default".to_string(),
                "Builds: Isolate (default)".to_string()
            ),
            ("go_on".to_string(), "Go on with your judgement".to_string()),
        ])
    );
    server.abort();
}

fn owner() -> RelayCaller {
    RelayCaller {
        worker_id: Some("conn-acp-worker".into()),
        worker_name: Some("acp-worker".into()),
        activation: false,
    }
}

fn relay_req(question: &str, state: RelayState) -> RelayRequest {
    RelayRequest {
        session_id: "s".into(),
        question_id: question.into(),
        state,
        choice: None,
        attach: None,
        detail: None,
    }
}

/// The permission object of a v2 card, at `level` risk.
fn permission_card(level: &str) -> CardObjects {
    serde_json::from_value(json!({"permission": {"v": 2, "kind": "shell",
        "plain": "Run ls in acme-web", "risk": {"level": level, "marks": []},
        "choices": [{"id": "allow_once", "label": "Allow once", "kind": "allow_once"},
                    {"id": "deny", "label": "Reject", "kind": "deny"}]}}))
    .unwrap()
}

/// `acp-fake`'s card `question`, answered "Allow once" and delivered, with
/// `acp-worker` as the worker that registers `acp-fake::harness::answer`.
async fn answered_worker_card(deps: &Deps, db: &Arc<Mutex<Store>>, question: &str) -> Entry {
    {
        let mut db = db.lock().unwrap();
        db.worker_answer = json!({"delivered": true});
        db.registrants
            .insert("acp-fake::harness::answer".into(), "acp-worker".into());
    }
    accept_card(
        deps,
        "s",
        "t",
        question,
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    answer(deps, permission_answer(question)).await.unwrap()
}

fn needs_you(deps: &Deps) -> Vec<crate::needs_you::Item> {
    deps.needs_you
        .list(&crate::needs_you::ListRequest::default())
        .items
}

// Prevents: a worker's v2 object lost between harness::ask::open and what
// every client reads (ask::list, the ask events), or dropped when the card
// settles.
#[tokio::test]
async fn a_worker_cards_v2_object_is_kept_through_its_life() {
    let (deps, db, server) = fixture().await;
    let entry = answered_worker_card(&deps, &db, "q").await;
    assert_eq!(entry.card, permission_card("normal"));
    let listed = list(
        &deps,
        ListRequest {
            session_id: Some("s".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(listed.entries[0].card, permission_card("normal"));
    let settled = db.lock().unwrap().events[0].clone();
    assert_eq!(settled["permission"]["plain"], "Run ls in acme-web");
    server.abort();
}

// Prevents: the worker not knowing which device answered, so what it records
// cannot say who allowed the call (permission-requests §5, O8).
#[tokio::test]
async fn a_worker_answer_says_who_answered() {
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().worker_answer = json!({"delivered": true});
    accept_with(
        &deps,
        "s",
        "t",
        "q",
        &permission_request(),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    let mut req = permission_answer("q");
    req.by.user = Some("Pixel · 3f2a".into());
    answer(&deps, req).await.unwrap();
    assert_eq!(
        db.lock().unwrap().worker_answers[0]["by"],
        json!({"channel": "chat", "user": "Pixel · 3f2a"})
    );
    server.abort();
}

// Prevents: a card that reads answered while the agent still waits in its
// terminal: the worker's relay state reaches the entry and every client,
// and never as a second settle.
#[tokio::test]
async fn the_owning_worker_relays_how_its_answer_landed() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;

    let applying = relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    let state = applying.relay.clone().unwrap();
    assert_eq!(
        (state.state, state.choice.as_deref()),
        (RelayState::Applying, Some("Allow once"))
    );
    assert_eq!(applying.state, AskState::Answered);
    let failed = relay(
        &deps,
        RelayRequest {
            attach: Some("claude attach 4f2c".into()),
            ..relay_req("q", RelayState::Failed)
        },
        owner(),
    )
    .await
    .unwrap();
    let state = failed.relay.clone().unwrap();
    assert_eq!(state.attach.as_deref(), Some("claude attach 4f2c"));
    // The choice carries over from the last state.
    assert_eq!(state.choice.as_deref(), Some("Allow once"));
    assert_eq!(get(&deps, "s", "q").await.unwrap(), failed);

    let store = db.lock().unwrap();
    assert_eq!(store.relay_events.len(), 2);
    assert_eq!(
        store.relay_events[1],
        json!({"session_id": "s", "question_id": "q", "root_session_id": "s",
            "relay": serde_json::to_value(&state).unwrap()})
    );
    assert_eq!(store.events.len(), 1, "settled once, by the answer");
    server.abort();
}

// Prevents: anyone but the worker the answer went to marking a card applied
// or failed: another worker, an observer's activation, a call without an
// engine-stamped caller, a card that is not answered, or an iii card.
#[tokio::test]
async fn only_the_owning_worker_relays_an_answered_card() {
    let (deps, db, server) = fixture().await;
    let code = |result: Result<Entry, HarnessError>| result.unwrap_err().rejected_code();
    db.lock()
        .unwrap()
        .registrants
        .insert("acp-fake::harness::answer".into(), "acp-worker".into());
    accept_with(
        &deps,
        "s",
        "t",
        "q",
        &permission_request(),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    let not_owner = Some("ask.relay_not_owner".to_string());
    assert_eq!(
        code(relay(&deps, relay_req("q", RelayState::Applied), owner()).await),
        not_owner,
        "an open card"
    );

    db.lock().unwrap().worker_answer = json!({"delivered": true});
    answer(&deps, permission_answer("q")).await.unwrap();
    // `decoy` is connected, and registers another worker's functions.
    db.lock()
        .unwrap()
        .registrants
        .insert("decoy::harness::answer".into(), "decoy".into());
    for caller in [
        RelayCaller {
            worker_id: Some("conn-other-worker".into()),
            worker_name: Some("other-worker".into()),
            ..owner()
        },
        RelayCaller {
            worker_id: Some("conn-decoy".into()),
            worker_name: Some("decoy".into()),
            ..owner()
        },
        RelayCaller {
            activation: true,
            ..owner()
        },
        // The provider's name on another connection: a worker of another
        // namespace may carry it.
        RelayCaller {
            worker_id: Some("conn-elsewhere".into()),
            ..owner()
        },
        // No engine-stamped connection id.
        RelayCaller {
            worker_id: None,
            ..owner()
        },
        RelayCaller::default(),
    ] {
        let result = relay(&deps, relay_req("q", RelayState::Applied), caller.clone()).await;
        assert_eq!(code(result), not_owner, "{caller:?}");
    }
    let too_long = relay(
        &deps,
        RelayRequest {
            detail: Some("x".repeat(MAX_RELAY_TEXT_BYTES + 1)),
            ..relay_req("q", RelayState::Applied)
        },
        owner(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&too_long, HarnessError::InvalidRequest(m) if m.starts_with("detail must be at most")),
        "{too_long}"
    );

    accept(&deps, "s", "t", "iii-q", &request(json!({})))
        .await
        .unwrap();
    for question in ["iii-q", "missing"] {
        let result = relay(&deps, relay_req(question, RelayState::Applied), owner()).await;
        assert_eq!(code(result), not_owner, "{question}");
    }
    // Once the answer function is gone, no worker owns the card.
    db.lock().unwrap().registrants.clear();
    let result = relay(&deps, relay_req("q", RelayState::Applied), owner()).await;
    assert_eq!(code(result), not_owner, "unregistered");

    assert!(get(&deps, "s", "q").await.unwrap().relay.is_none());
    assert!(db.lock().unwrap().relay_events.is_empty());
    server.abort();
}

// Prevents: an "Open terminal" button that runs more than one command line:
// `attach` with a newline, a control character or a script's length.
#[tokio::test]
async fn attach_is_one_short_line() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    let failed = |attach: String| RelayRequest {
        attach: Some(attach),
        ..relay_req("q", RelayState::Failed)
    };
    for attach in [
        "claude attach 4f2c\nrm -rf ~".to_string(),
        "claude attach 4f2c\r".to_string(),
        "claude attach \u{1b}[2J".to_string(),
        "tmux attach -t\u{0}x".to_string(),
        "   ".to_string(),
        "x".repeat(MAX_ATTACH_BYTES + 1),
    ] {
        let error = relay(&deps, failed(attach.clone()), owner())
            .await
            .unwrap_err();
        assert!(
            matches!(&error, HarnessError::InvalidRequest(m) if m.starts_with("attach must be")),
            "{attach:?}: {error}"
        );
    }
    assert!(get(&deps, "s", "q").await.unwrap().relay.is_none());
    let longest = "x".repeat(MAX_ATTACH_BYTES);
    let kept = relay(&deps, failed(longest.clone()), owner())
        .await
        .unwrap();
    assert_eq!(kept.relay.unwrap().attach, Some(longest));
    server.abort();
}

// Prevents: a card stuck answering when its worker reports `applying` from
// the answer handler, before the harness closes the card.
#[tokio::test]
async fn a_relay_state_set_during_delivery_survives_the_close() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.worker_answer = json!({"delivered": true});
        db.relay_on_answer = Some(json!({"state": "applying", "at_ms": 5, "choice": "Allow once"}));
    }
    accept_with(
        &deps,
        "s",
        "t",
        "q",
        &permission_request(),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();

    let entry = answer(&deps, permission_answer("q")).await.unwrap();

    assert_eq!(
        (entry.state, entry.outcome),
        (AskState::Answered, Some(Outcome::Answered))
    );
    assert_eq!(
        entry.relay.as_ref().map(|relay| relay.state),
        Some(RelayState::Applying)
    );
    assert_eq!(get(&deps, "s", "q").await.unwrap(), entry);
    assert_eq!(db.lock().unwrap().events.len(), 1);
    server.abort();
}

// Prevents: a withdrawn card that cannot say why ("Answered in the
// terminal", "the turn was stopped"), and a newer worker's reason leaving
// the card open.
#[tokio::test]
async fn a_withdrawal_keeps_its_reason() {
    let (deps, db, server) = fixture().await;
    for question in ["q1", "q2", "q3", "q4"] {
        accept_with(
            &deps,
            "s",
            "t",
            question,
            &permission_request(),
            Some("acp-fake".into()),
        )
        .await
        .unwrap();
    }
    let req = |value: Value| serde_json::from_value::<WithdrawRequest>(value).unwrap();

    let terminal = withdraw(
        &deps,
        req(json!({"session_id": "s", "question_id": "q1",
            "reason": "answered_in_terminal", "detail": "allowed"})),
    )
    .await
    .unwrap();
    assert_eq!(
        terminal.withdraw,
        Some(Withdrawal {
            reason: Some(WithdrawReason::AnsweredInTerminal),
            detail: Some("allowed".into()),
        })
    );
    let too_long = withdraw(
        &deps,
        req(json!({"session_id": "s", "question_id": "q2",
            "detail": "x".repeat(MAX_RELAY_TEXT_BYTES + 1)})),
    )
    .await;
    assert!(too_long.is_err());
    assert_eq!(get(&deps, "s", "q2").await.unwrap().state, AskState::Open);
    let newer = withdraw(
        &deps,
        req(json!({"session_id": "s", "question_id": "q2", "reason": "rule_changed"})),
    )
    .await
    .unwrap();
    assert_eq!(newer.state, AskState::Withdrawn);
    assert_eq!(
        newer.withdraw.and_then(|w| w.reason),
        Some(WithdrawReason::Other)
    );
    // A held message nobody answered in time (held-messages §1.3).
    let expired = withdraw(
        &deps,
        req(json!({"session_id": "s", "question_id": "q4", "reason": "expired"})),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(&expired).unwrap()["withdraw"],
        json!({"reason": "expired"})
    );
    // No reason: the entry is what it always was.
    let plain = withdraw(&deps, req(json!({"session_id": "s", "question_id": "q3"})))
        .await
        .unwrap();
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("withdraw")
            .is_none()
    );

    let events = db.lock().unwrap().events.clone();
    assert_eq!(
        events[0]["withdraw"],
        json!({"reason": "answered_in_terminal", "detail": "allowed"})
    );
    server.abort();
}

// Prevents: a card nobody counts: an open card is a Needs-you item from the
// moment it opens until it settles, and each change is announced once.
#[tokio::test]
async fn an_open_card_needs_you_until_it_settles() {
    use crate::needs_you::{ItemKind, Risk};
    let (deps, db, server) = fixture().await;
    db.lock().unwrap().worker_answer = json!({"delivered": true});
    accept_card(
        &deps,
        "s",
        "t",
        "q",
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();

    let items = needs_you(&deps);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(
        (
            item.id.as_str(),
            item.kind,
            item.risk,
            item.summary.as_str()
        ),
        (
            "ny_q_1_s.q",
            ItemKind::Permission,
            Risk::Normal,
            "Run ls in acme-web"
        )
    );
    assert_eq!(
        (item.root_session_id.as_str(), item.harness.as_str()),
        ("s", "acp-fake")
    );
    let quick = item.quick.clone().unwrap();
    assert_eq!(quick.allow.function_id, ANSWER_ID);
    assert_eq!(
        quick.deny.payload,
        json!({"session_id": "s", "question_id": "q",
            "answers": [{"header": "Permission", "choice": "Reject"}], "dismissed": false})
    );

    answer(&deps, permission_answer("q")).await.unwrap();
    assert!(needs_you(&deps).is_empty());

    get(&deps, "s", "q").await.unwrap();
    let events = db.lock().unwrap().needs_you_events.clone();
    let ops: Vec<&str> = events.iter().map(|e| e["op"].as_str().unwrap()).collect();
    assert_eq!(
        ops,
        ["set", "set", "clear"],
        "the reserved answer drops the quick answers, then the card settles: {events:?}"
    );
    assert_eq!(events[0]["item_id"], "ny_q_1_s.q");
    assert_eq!(events[0]["root_session_id"], "s");
    assert!(events[1]["revision"].as_u64() > events[0]["revision"].as_u64());
    assert!(events[2]["revision"].as_u64() > events[1]["revision"].as_u64());
    server.abort();
}

// Prevents: an answer the agent never took going unnoticed once the card
// reads answered: a failed relay needs the person again, until it applies.
#[tokio::test]
async fn a_failed_relay_needs_you_again() {
    use crate::needs_you::ItemKind;
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    assert!(needs_you(&deps).is_empty());

    relay(&deps, relay_req("q", RelayState::Failed), owner())
        .await
        .unwrap();
    let items = needs_you(&deps);
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].kind, items[0].summary.as_str()),
        (ItemKind::RelayFailed, "The agent didn't take your answer")
    );

    relay(&deps, relay_req("q", RelayState::Applied), owner())
        .await
        .unwrap();
    assert!(needs_you(&deps).is_empty());
    server.abort();
}

// Prevents: a card that spins "applying" forever when its worker never
// says how the answer landed: after RELAY_STALE_MS the harness fails the
// relay, and the person is told.
#[tokio::test]
async fn an_applying_relay_that_goes_quiet_fails() {
    use crate::needs_you::ItemKind;
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    let applying = relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    let since = applying.relay.as_ref().unwrap().at_ms;
    assert!(deps.ask_timers.is_armed("ask-relay:s/q"));
    // A watch armed for an older state does nothing.
    assert_eq!(
        relay_went_quiet(&deps, "s", "q", since - 1).await.unwrap(),
        None
    );

    let failed = relay_went_quiet(&deps, "s", "q", since)
        .await
        .unwrap()
        .unwrap();
    let state = failed.relay.clone().unwrap();
    assert_eq!(
        (
            state.state,
            state.detail.as_deref(),
            state.attach.as_deref(),
            state.choice.as_deref()
        ),
        (
            RelayState::Failed,
            Some(RELAY_STALE_DETAIL),
            None,
            Some("Allow once")
        )
    );
    assert_eq!(get(&deps, "s", "q").await.unwrap(), failed);
    assert_eq!(db.lock().unwrap().relay_events.len(), 2);
    assert_eq!(needs_you(&deps)[0].kind, ItemKind::RelayFailed);

    // The worker's own later state still lands, and ends any watch.
    relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    relay(&deps, relay_req("q", RelayState::Applied), owner())
        .await
        .unwrap();
    assert!(!deps.ask_timers.is_armed("ask-relay:s/q"));
    assert!(needs_you(&deps).is_empty());

    // A restart watches a relay left applying.
    relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    deps.ask_timers.cancel("ask-relay:s/q");
    recover(&deps).await.unwrap();
    assert!(deps.ask_timers.is_armed("ask-relay:s/q"));
    server.abort();
}

// Prevents: a card left `applying` for good because the watch's one try hit
// a state error: it tries again until the state answers, and a watch a newer
// state replaced still does nothing.
#[tokio::test]
async fn a_quiet_relay_still_fails_after_a_state_error() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    let wait = std::time::Duration::from_millis(5);
    let applying = relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    let since = applying.relay.as_ref().unwrap().at_ms;
    db.lock().unwrap().fail_ask_reads = 2;
    fail_quiet_relay(&deps, "s", "q", since, wait).await;
    assert_eq!(db.lock().unwrap().fail_ask_reads, 0, "both errors were met");
    let relay_state = get(&deps, "s", "q").await.unwrap().relay.unwrap();
    assert_eq!(
        (relay_state.state, relay_state.detail.as_deref()),
        (RelayState::Failed, Some(RELAY_STALE_DETAIL))
    );

    let applying = relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    let since = applying.relay.as_ref().unwrap().at_ms;
    relay(&deps, relay_req("q", RelayState::Applied), owner())
        .await
        .unwrap();
    db.lock().unwrap().fail_ask_reads = 1;
    fail_quiet_relay(&deps, "s", "q", since, wait).await;
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().relay.unwrap().state,
        RelayState::Applied
    );
    server.abort();
}

// Prevents: an older relay handler cancelling (or replacing) the watch a
// newer `applying` armed, so the card spins with no deadline: a relay write
// and its watch change hold the card's relay lock, so the watch follows the
// last state written.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_relay_watch_follows_the_last_state_written() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;

    let held = deps.locks.guard("ask-relay:s/q").await;
    let waiting = {
        let deps = deps.clone();
        tokio::spawn(
            async move { relay(&deps, relay_req("q", RelayState::Applying), owner()).await },
        )
    };
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().relay,
        None,
        "waits for the lock"
    );
    drop(held);
    waiting.await.unwrap().unwrap();
    assert!(deps.ask_timers.is_armed("ask-relay:s/q"));

    // Boot recovery reads the card again under the lock, so a snapshot
    // older than the last state cannot undo its watch.
    let stale = get(&deps, "s", "q").await.unwrap();
    relay(&deps, relay_req("q", RelayState::Applied), owner())
        .await
        .unwrap();
    relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    rewatch_relay(
        &deps,
        &Entry {
            relay: Some(Relay {
                state: RelayState::Applied,
                ..stale.relay.clone().unwrap()
            }),
            ..stale
        },
    )
    .await
    .unwrap();
    assert!(deps.ask_timers.is_armed("ask-relay:s/q"));
    server.abort();
}

// Prevents: a boot stopped by one failed read of a relay's card: recovery
// goes on (a saved answer is still delivered) and the watch is set later
// from the card as it is then, never from the listed snapshot.
#[tokio::test]
async fn a_failed_relay_read_does_not_stop_recovery() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    deps.ask_timers.cancel("ask-relay:s/q");
    accept(&deps, "s", "t", "r", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().fail_close = true;
    assert!(answer(&deps, response("s", "r")).await.is_err());
    db.lock().unwrap().fail_ask_reads = 1;
    Box::pin(recover(&deps)).await.unwrap();
    assert_eq!(db.lock().unwrap().fail_ask_reads, 0);
    assert_eq!(
        get(&deps, "s", "r").await.unwrap().state,
        AskState::Answered
    );
    assert!(
        eventually(|| deps.ask_timers.is_armed("ask-relay:s/q")).await,
        "watched again"
    );

    deps.ask_timers.cancel("ask-relay:s/q");
    db.lock().unwrap().fail_ask_reads = 1;
    Box::pin(recover(&deps)).await.unwrap();
    relay(&deps, relay_req("q", RelayState::Applied), owner())
        .await
        .unwrap();
    assert!(eventually(|| !deps.ask_timers.is_armed("ask-relay-rewatch:s/q")).await);
    assert!(
        !deps.ask_timers.is_armed("ask-relay:s/q"),
        "the listed applying state is not watched"
    );
    server.abort();
}

// Prevents: a relay of a multi-select answer that names no choice, so the
// card cannot say what the person picked.
#[tokio::test]
async fn a_multi_select_answer_gives_the_relay_its_pick() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.worker_answer = json!({"delivered": true});
        db.registrants
            .insert("acp-fake::harness::answer".into(), "acp-worker".into());
    }
    let request: AskRequest = serde_json::from_value(json!({"questions": [{"header": "Permission",
        "question": "Allow which?", "multi_select": true,
        "options": [{"label": "Allow once"}, {"label": "Reject"}]}],
        "about": {"class": "security"}}))
    .unwrap();
    accept_with(&deps, "s", "t", "q", &request, Some("acp-fake".into()))
        .await
        .unwrap();
    let answered: AnswerRequest = serde_json::from_value(json!({"session_id": "s",
        "question_id": "q", "answers": [{"header": "Permission", "choices": ["Allow once"]}],
        "by": {"channel": "chat"}}))
    .unwrap();
    answer(&deps, answered).await.unwrap();

    let applying = relay(&deps, relay_req("q", RelayState::Applying), owner())
        .await
        .unwrap();
    assert_eq!(
        applying.relay.unwrap().choice.as_deref(),
        Some("Allow once")
    );
    // A choice the worker names comes first.
    let named = relay(
        &deps,
        RelayRequest {
            choice: Some("Reject".into()),
            ..relay_req("q", RelayState::Applied)
        },
        owner(),
    )
    .await
    .unwrap();
    assert_eq!(named.relay.unwrap().choice.as_deref(), Some("Reject"));
    server.abort();
}

// Prevents: "The agent didn't take your answer" when the harness knows the
// agent's name from its catalogue.
#[tokio::test]
async fn a_failed_relay_names_the_agent_when_known() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "q").await;
    let target = crate::functions::harnesses::ForeignTarget {
        harness: "acp-fake".into(),
        namespace: "acp-fake".into(),
        name: "Acme Agent".into(),
        worker: "acp-worker".into(),
        accounts: false,
        account_family: None,
        retry: false,
        compact: false,
        steer: false,
        said: false,
        effort: false,
        permissions: false,
        delegation: false,
        side_chats: false,
        instructions: false,
        limits: false,
        limits_detail: None,
    };
    deps.routes.remember(
        &deps.functions().await,
        std::collections::HashMap::from([("acp-fake".to_string(), target)]),
    );
    relay(&deps, relay_req("q", RelayState::Failed), owner())
        .await
        .unwrap();
    assert_eq!(
        needs_you(&deps)[0].summary,
        "Acme Agent didn't take your answer"
    );
    server.abort();
}

// Prevents: an item stuck in the wrong conversation for good because one
// session lookup failed: a fallback tree is never kept, the next write
// looks it up again; a tree that was found is kept.
#[tokio::test]
async fn a_failed_session_lookup_is_looked_up_again() {
    use crate::needs_you::approvals::{CREATED_FN, on_event, reconcile};
    let (deps, db, server) = fixture().await;
    let record = json!({"session_id": "child", "turn_id": "t", "function_call_id": "fc",
        "function_id": "shell::exec", "pending_at": 10, "kind": "function"});
    {
        let mut db = db.lock().unwrap();
        db.sessions.insert(
            "child".into(),
            json!({"session_id": "child", "title": "Update billing tests",
                "metadata": {"parent_session_id": "s"}}),
        );
        db.sessions.insert(
            "s".into(),
            json!({"session_id": "s", "title": "Pricing page review"}),
        );
        db.fail_session_get = true;
    }
    on_event(&deps, CREATED_FN, &record).await;
    assert_eq!(needs_you(&deps)[0].root_session_id, "child", "the fallback");

    {
        let mut db = db.lock().unwrap();
        db.fail_session_get = false;
        db.pending = json!({"pending": [record]});
    }
    reconcile(&deps).await;
    let item = needs_you(&deps).remove(0);
    assert_eq!(
        (item.root_session_id.as_str(), item.title.as_deref()),
        ("s", Some("Pricing page review"))
    );

    let lookups = |db: &Arc<Mutex<Store>>| {
        db.lock()
            .unwrap()
            .calls
            .iter()
            .filter(|id| *id == "session::get")
            .count()
    };
    let before = lookups(&db);
    reconcile(&deps).await;
    assert_eq!(lookups(&db), before, "a tree that was found is kept");
    server.abort();
}

// Prevents: a restarted harness handing out revisions an app already saw
// (the clock behind the last run's counter): the counter starts past the
// high-water mark kept in state, and keeps a new one.
#[tokio::test]
async fn the_revision_counts_on_past_the_kept_mark() {
    let (deps, db, server) = fixture().await;
    let kept = 9_000_000_000_000_u64;
    let key = (
        crate::needs_you::REVISION_SCOPE.to_string(),
        "revision".to_string(),
    );
    db.lock()
        .unwrap()
        .state
        .insert(key.clone(), json!({ "revision": kept }));
    crate::needs_you::restore_revision(&deps).await.unwrap();
    assert_eq!(deps.needs_you.revision(), kept + 1);
    let mark = db.lock().unwrap().state[&key]["revision"].as_u64().unwrap();
    assert!(mark > kept + 1, "a new mark ahead of the counter: {mark}");

    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    assert_eq!(needs_you(&deps)[0].revision, kept + 2);
    server.abort();
}

// Prevents: an app receiving every conversation's ask events because it
// cannot filter on the conversation (P43): each ask event names the root of
// the asking session's tree, and leaves it out rather than guess when the
// tree does not resolve.
#[tokio::test]
async fn ask_events_name_the_conversations_root() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.worker_answer = json!({"delivered": true});
        db.registrants
            .insert("acp-fake::harness::answer".into(), "acp-worker".into());
        db.sessions.insert(
            "child".into(),
            json!({"session_id": "child", "metadata": {"parent_session_id": "s"}}),
        );
        db.sessions.insert(
            "orphan".into(),
            json!({"session_id": "orphan", "metadata": {"parent_session_id": "broken"}}),
        );
        db.failing_sessions.insert("broken".into());
    }
    accept_card(
        &deps,
        "child",
        "t",
        "q",
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    let mut answer_req = permission_answer("q");
    answer_req.session_id = "child".into();
    answer(&deps, answer_req).await.unwrap();
    relay(
        &deps,
        RelayRequest {
            session_id: "child".into(),
            ..relay_req("q", RelayState::Applied)
        },
        owner(),
    )
    .await
    .unwrap();
    accept(&deps, "s", "t", "own", &request(json!({})))
        .await
        .unwrap();
    accept(&deps, "orphan", "t", "q", &request(json!({})))
        .await
        .unwrap();

    let store = db.lock().unwrap();
    let roots = |events: &[Value]| -> Vec<(String, Value)> {
        events
            .iter()
            .map(|e| {
                (
                    e["session_id"].as_str().unwrap().to_owned(),
                    e.get("root_session_id").cloned().unwrap_or(Value::Null),
                )
            })
            .collect()
    };
    assert_eq!(
        roots(&store.ask_events),
        [
            ("child".to_string(), json!("s")),
            ("s".to_string(), json!("s")),
            // Its parent's lookup failed: no root rather than a guess.
            ("orphan".to_string(), Value::Null),
        ]
    );
    assert_eq!(roots(&store.events), [("child".to_string(), json!("s"))]);
    assert_eq!(
        roots(&store.relay_events),
        [("child".to_string(), json!("s"))]
    );
    // The whole entry still rides along.
    assert_eq!(
        store.ask_events[0]["permission"]["plain"],
        "Run ls in acme-web"
    );
    drop(store);
    server.abort();
}

// Prevents: a sub-agent's card counted as its own conversation, with no
// title, so the person cannot tell where it waits.
#[tokio::test]
async fn a_sub_agents_card_belongs_to_its_conversation() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.sessions.insert(
            "child".into(),
            json!({"session_id": "child", "title": "Update billing tests",
                "harness": "claude-code", "metadata": {"parent_session_id": "s"}}),
        );
        db.sessions.insert(
            "s".into(),
            json!({"session_id": "s", "title": "Pricing page review", "metadata": {}}),
        );
    }
    accept(&deps, "child", "t", "q", &request(json!({})))
        .await
        .unwrap();

    let item = needs_you(&deps).remove(0);
    assert_eq!(item.kind, crate::needs_you::ItemKind::Question);
    assert_eq!(item.summary, "How?");
    assert_eq!(
        (
            item.root_session_id.as_str(),
            item.parent_session_id.as_deref(),
            item.title.as_deref(),
            item.harness.as_str(),
        ),
        ("s", Some("s"), Some("Pricing page review"), "claude-code")
    );
    assert_eq!(
        item.subagent,
        Some(crate::needs_you::Subagent {
            session_id: "child".into(),
            name: "Update billing tests".into(),
        })
    );
    let in_tree = deps.needs_you.list(&crate::needs_you::ListRequest {
        root_session_id: Some("s".into()),
        session_id: None,
    });
    assert_eq!(in_tree.items.len(), 1);
    server.abort();
}

// Prevents: a restart forgetting what waits on the person: the index is
// rebuilt from the ask store, settled cards left out.
#[tokio::test]
async fn the_index_is_rebuilt_from_the_ask_store() {
    let (deps, db, server) = fixture().await;
    answered_worker_card(&deps, &db, "done").await;
    accept(&deps, "s", "t", "open", &request(json!({})))
        .await
        .unwrap();
    let deps = Deps {
        needs_you: crate::needs_you::NeedsYou::starting_at(7),
        ..deps
    };
    assert!(needs_you(&deps).is_empty());
    // A first run: no mark kept yet.
    db.lock().unwrap().state.remove(&(
        crate::needs_you::REVISION_SCOPE.to_string(),
        "revision".to_string(),
    ));

    assert_eq!(crate::needs_you::rebuild_asks(&deps).await.unwrap(), 1);

    let listed = deps
        .needs_you
        .list(&crate::needs_you::ListRequest::default());
    assert_eq!(
        listed
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect::<Vec<_>>(),
        ["ny_q_1_s.open"]
    );
    assert_eq!((listed.revision, listed.items[0].revision), (8, 8));
    server.abort();
}

/// Whether `check` holds within 2 s.
async fn eventually(mut check: impl FnMut() -> bool) -> bool {
    for _ in 0..200 {
        if check() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    check()
}

// Prevents: a sub-agent's card stuck in the wrong conversation because a
// session lookup failed and the card gets no other write: the note is tried
// again until the tree resolves, an app following the wrong root is told
// the item left it, and a card settled meanwhile never comes back.
#[tokio::test]
async fn an_unresolved_card_is_placed_again_once_its_tree_resolves() {
    let (deps, db, server) = fixture().await;
    {
        let mut db = db.lock().unwrap();
        db.sessions.insert(
            "gc".into(),
            json!({"session_id": "gc", "title": "Run billing tests",
                "metadata": {"parent_session_id": "child"}}),
        );
        db.sessions.insert(
            "child".into(),
            json!({"session_id": "child", "title": "Update billing",
                "metadata": {"parent_session_id": "s"}}),
        );
        db.sessions.insert(
            "s".into(),
            json!({"session_id": "s", "title": "Pricing page review"}),
        );
        db.failing_sessions.insert("child".into());
    }
    accept(&deps, "gc", "t", "q", &request(json!({})))
        .await
        .unwrap();
    assert_eq!(needs_you(&deps)[0].root_session_id, "child", "the fallback");

    db.lock().unwrap().failing_sessions.clear();
    assert!(eventually(|| needs_you(&deps)[0].root_session_id == "s").await);
    assert_eq!(
        needs_you(&deps)[0].title.as_deref(),
        Some("Pricing page review")
    );
    assert!(!deps.ask_timers.is_armed("needs-you-note:ny_q_2_gc.q"));
    assert!(eventually(|| db.lock().unwrap().needs_you_events.len() >= 3).await);
    let events = db.lock().unwrap().needs_you_events.clone();
    let seen: Vec<(&str, &str)> = events
        .iter()
        .map(|e| {
            (
                e["op"].as_str().unwrap(),
                e["root_session_id"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [("set", "child"), ("clear", "child"), ("set", "s")],
        "{events:?}"
    );
    assert_eq!(events[1]["revision"], events[2]["revision"]);

    // A card settled while its retry waits stays settled.
    db.lock().unwrap().failing_sessions.insert("child".into());
    accept(&deps, "gc", "t", "q2", &request(json!({})))
        .await
        .unwrap();
    withdraw(
        &deps,
        WithdrawRequest {
            session_id: "gc".into(),
            question_id: "q2".into(),
            reason: None,
            detail: None,
        },
    )
    .await
    .unwrap();
    db.lock().unwrap().failing_sessions.clear();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(needs_you(&deps).len(), 1, "only q waits");
    server.abort();
}

// Prevents: a card left in Needs you after it settled because the note's
// read of the entry failed once: the note is tried again, and reads the
// entry as it is then.
#[tokio::test]
async fn a_note_whose_read_failed_is_tried_again() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    assert_eq!(needs_you(&deps).len(), 1);
    {
        let mut db = db.lock().unwrap();
        db.rows.get_mut("s/q").unwrap()["state"] = json!("withdrawn");
        db.fail_ask_reads = 1;
    }
    crate::needs_you::note_ask(&deps, "s", "q").await;
    assert_eq!(needs_you(&deps).len(), 1, "the failed read changed nothing");
    assert!(eventually(|| needs_you(&deps).is_empty()).await);
    server.abort();
}

// Prevents: a revision a restarted harness hands out again because a
// reconcile made more changes visible at once than the kept mark covered:
// the batch waits while its mark cannot be kept, and a mark another run
// kept further ahead is covered too.
#[tokio::test]
async fn a_reconciles_batch_is_kept_before_it_is_visible() {
    use crate::needs_you::approvals::reconcile;
    use std::sync::atomic::{AtomicBool, Ordering};
    let (deps, db, server) = fixture().await;
    crate::needs_you::restore_revision(&deps).await.unwrap();
    let key = (
        crate::needs_you::REVISION_SCOPE.to_string(),
        "revision".to_string(),
    );
    let records: Vec<Value> = (0..1_100)
        .map(|n| {
            json!({"session_id": "s", "turn_id": "t", "function_call_id": format!("fc{n}"),
                "function_id": "shell::exec", "pending_at": 10, "kind": "function"})
        })
        .collect();
    db.lock().unwrap().pending = json!({ "pending": records });

    let before = deps.needs_you.revision();
    db.lock().unwrap().fail_mark_reads = 1;
    reconcile(&deps).await;
    assert_eq!(db.lock().unwrap().fail_mark_reads, 0);
    assert!(needs_you(&deps).is_empty(), "the batch waits");
    assert_eq!(deps.needs_you.revision(), before);

    let other_run = {
        let mut db = db.lock().unwrap();
        let other_run = db.state[&key]["revision"].as_u64().unwrap() + 50_000;
        db.state
            .insert(key.clone(), json!({ "revision": other_run }));
        other_run
    };
    // What a list read would answer, against the mark kept at that moment.
    let done = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (deps, db, done, key) = (deps.clone(), db.clone(), done.clone(), key.clone());
        tokio::spawn(async move {
            let mut ahead = None;
            while !done.load(Ordering::Relaxed) {
                let visible = deps.needs_you.revision();
                let kept = db.lock().unwrap().state[&key]["revision"].as_u64().unwrap();
                if visible > kept {
                    ahead = Some((visible, kept));
                }
                tokio::task::yield_now().await;
            }
            ahead
        })
    };
    reconcile(&deps).await;
    done.store(true, Ordering::Relaxed);
    assert_eq!(needs_you(&deps).len(), 1_100);
    assert!(deps.needs_you.revision() > other_run + 1_000);
    assert_eq!(
        watcher.await.unwrap(),
        None,
        "(revision visible, mark kept)"
    );
    server.abort();
}

// Prevents: a restarted harness that could not read the kept mark handing
// out revisions below it, or writing a lower mark over it: a failed read is
// no absent mark (the restore fails, and boot tries it again), and a mark
// is never written below the one kept.
#[tokio::test]
async fn the_kept_mark_is_never_guessed_nor_lowered() {
    let (deps, db, server) = fixture().await;
    let key = (
        crate::needs_you::REVISION_SCOPE.to_string(),
        "revision".to_string(),
    );
    let kept = 9_000_000_000_000_u64;
    {
        let mut db = db.lock().unwrap();
        db.state.insert(key.clone(), json!({ "revision": kept }));
        db.fail_mark_reads = 1;
    }
    let before = deps.needs_you.revision();
    assert!(crate::needs_you::restore_revision(&deps).await.is_err());
    assert_eq!(
        deps.needs_you.revision(),
        before,
        "nothing seeded on a guess"
    );
    assert_eq!(db.lock().unwrap().state[&key]["revision"], kept);

    db.lock().unwrap().fail_mark_reads = 3;
    crate::needs_you::restore_revision_at_boot(&deps)
        .await
        .unwrap();
    assert_eq!(deps.needs_you.revision(), kept + 1);
    assert_eq!(db.lock().unwrap().fail_mark_reads, 0, "tried again");

    // Another run kept a higher mark meanwhile: it is never written over.
    let higher = kept + 50_000;
    db.lock()
        .unwrap()
        .state
        .insert(key.clone(), json!({ "revision": higher }));
    assert!(crate::needs_you::keep_revisions(&deps, 2_000).await);
    let mark = db.lock().unwrap().state[&key]["revision"].as_u64().unwrap();
    assert!(mark > higher + 2_000, "{mark}");
    assert_eq!(deps.needs_you.revision(), higher + 1);

    // A mark that cannot be read for good stops the boot.
    db.lock().unwrap().fail_mark_reads = 100;
    assert!(
        crate::needs_you::restore_revision_at_boot(&deps)
            .await
            .is_err()
    );
    server.abort();
}

// Prevents: a harness that says it is ready with saved cards missing from
// Needs you because the ask store, or one saved card, could not be read at
// boot.
#[tokio::test]
async fn the_boot_rebuild_tries_again_and_never_passes_a_failed_read() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "open", &request(json!({})))
        .await
        .unwrap();
    let deps = Deps {
        needs_you: crate::needs_you::NeedsYou::starting_at(7),
        ..deps
    };
    db.lock().unwrap().fail_ask_reads = 1;
    assert!(crate::needs_you::rebuild_asks(&deps).await.is_err());
    assert!(needs_you(&deps).is_empty());
    let retry = format!(
        "needs-you-note:{}",
        crate::needs_you::ask_item_id("s", "open")
    );
    assert!(!deps.ask_timers.is_armed(&retry), "the boot tries again");
    db.lock().unwrap().fail_ask_reads = 2;
    assert_eq!(
        crate::needs_you::rebuild_asks_at_boot(&deps).await.unwrap(),
        1
    );
    assert_eq!(needs_you(&deps).len(), 1);
    assert_eq!(db.lock().unwrap().fail_ask_reads, 0);
    db.lock().unwrap().fail_ask_reads = 100;
    assert!(crate::needs_you::rebuild_asks_at_boot(&deps).await.is_err());
    db.lock().unwrap().fail_ask_reads = 0;

    db.lock().unwrap().fail_ask_lists = 2;
    assert_eq!(
        crate::needs_you::rebuild_asks_at_boot(&deps).await.unwrap(),
        1
    );
    assert_eq!(needs_you(&deps).len(), 1);

    db.lock().unwrap().fail_ask_lists = 100;
    assert!(crate::needs_you::rebuild_asks_at_boot(&deps).await.is_err());
    server.abort();
}

// Prevents: a held call missing from Needs you, or left there after the
// gate resolved it, whatever order its events arrive in; the gate's list
// corrects what the events missed.
#[tokio::test]
async fn held_calls_need_you_until_the_gate_resolves_them() {
    use crate::needs_you::approvals::{CREATED_FN, RESOLVED_FN, on_event, reconcile};
    use crate::needs_you::{ItemKind, Risk};
    let (deps, db, server) = fixture().await;
    let record = |call: &str| {
        json!({"session_id": "s", "turn_id": "t", "function_call_id": call,
            "function_id": "shell::exec", "pending_at": 10, "kind": "function",
            "status": "pending", "depth": 0, "arguments_excerpt": {}})
    };
    let resolved = |call: &str| {
        json!({"session_id": "s", "turn_id": "t", "function_call_id": call,
            "function_id": "shell::exec", "outcome": "allow", "resolved_at": 20})
    };
    let ids = |deps: &Deps| -> Vec<String> { needs_you(deps).into_iter().map(|i| i.id).collect() };

    on_event(&deps, CREATED_FN, &record("fc1")).await;
    let item = needs_you(&deps).remove(0);
    assert_eq!(
        (
            item.id.as_str(),
            item.kind,
            item.risk,
            item.summary.as_str()
        ),
        (
            "ny_a_1_s.fc1",
            ItemKind::Approval,
            Risk::High,
            "Call shell::exec"
        )
    );
    assert!(item.quick.is_none(), "the gate marks no call ordinary");
    on_event(&deps, RESOLVED_FN, &resolved("fc1")).await;
    assert!(ids(&deps).is_empty());

    // Resolved before created: the late created event sets nothing.
    on_event(&deps, RESOLVED_FN, &resolved("fc2")).await;
    on_event(&deps, CREATED_FN, &record("fc2")).await;
    assert!(ids(&deps).is_empty());
    // Another call with its id, held after the gate resolved the first, is shown.
    let mut again = record("fc2");
    again["pending_at"] = json!(30);
    on_event(&deps, CREATED_FN, &again).await;
    assert_eq!(ids(&deps), ["ny_a_1_s.fc2"]);
    let mut resolved_again = resolved("fc2");
    resolved_again["resolved_at"] = json!(40);
    on_event(&deps, RESOLVED_FN, &resolved_again).await;
    assert!(ids(&deps).is_empty());

    // The gate's list: a call the events missed appears, one allowed and
    // resuming does not.
    let mut approved = record("fc4");
    approved["approved"] = json!(true);
    db.lock().unwrap().pending = json!({"pending": [record("fc3"), approved]});
    reconcile(&deps).await;
    assert_eq!(ids(&deps), ["ny_a_1_s.fc3"]);
    // A failed read changes nothing, nor does a reply without the list; an
    // empty list clears.
    db.lock().unwrap().pending = Value::Null;
    reconcile(&deps).await;
    assert_eq!(ids(&deps), ["ny_a_1_s.fc3"]);
    for reply in [
        json!({}),
        json!({"pending": null}),
        json!({"pending": "none"}),
    ] {
        db.lock().unwrap().pending = reply.clone();
        reconcile(&deps).await;
        assert_eq!(ids(&deps), ["ny_a_1_s.fc3"], "{reply}");
    }
    db.lock().unwrap().pending = json!({"pending": []});
    reconcile(&deps).await;
    assert!(ids(&deps).is_empty());
    server.abort();
}

// Prevents: a held call left in Needs you for good once approval-gate is
// gone, or cleared by a list cut at its page cap; and an event of another
// function whose id ends like the gate's taken for the gate's.
#[tokio::test]
async fn a_gone_gate_holds_nothing_and_a_cut_list_clears_nothing() {
    use crate::needs_you::approvals::{CREATED_FN, on_event, reconcile};
    let (deps, db, server) = fixture().await;
    let record = |call: &str| {
        json!({"session_id": "s", "turn_id": "t", "function_call_id": call,
            "function_id": "shell::exec", "pending_at": 10, "kind": "function"})
    };
    let ids = |deps: &Deps| -> Vec<String> { needs_you(deps).into_iter().map(|i| i.id).collect() };
    on_event(&deps, "acme::approval::on-pending-created", &record("fc0")).await;
    on_event(&deps, "on-pending-created", &record("fc0")).await;
    assert!(ids(&deps).is_empty(), "only the gate's own events count");

    on_event(&deps, CREATED_FN, &record("fc1")).await;
    {
        let mut db = db.lock().unwrap();
        db.pending = json!({"pending": [record("fc2")]});
        db.endless_pages = true;
    }
    reconcile(&deps).await;
    assert_eq!(
        db.lock().unwrap().pending_calls,
        20,
        "the page cap stops the read"
    );
    assert_eq!(
        ids(&deps).len(),
        2,
        "fc1 stays, fc2 joins: {:?}",
        ids(&deps)
    );

    db.lock().unwrap().pending = json!("absent");
    reconcile(&deps).await;
    assert!(ids(&deps).is_empty(), "{:?}", ids(&deps));
    server.abort();
}

// ── cards answered by the person's next message ──

/// A text message to `session`, as an app's card Send or composer sends it:
/// with an idempotency key of its own.
fn person_send(session: &str, text: &str) -> crate::functions::send::SendRequest {
    serde_json::from_value(json!({"session_id": session, "message": text,
        "idempotency_key": format!("msg-{}", uuid::Uuid::new_v4())}))
    .unwrap()
}

/// `harness::send` as registered, with the settle it starts awaited.
async fn send_settled(
    deps: &Deps,
    req: crate::functions::send::SendRequest,
) -> crate::functions::send::SendResponse {
    let (response, settle) = Box::pin(crate::functions::send::send_and_settle(deps, req))
        .await
        .unwrap();
    if let Some(settle) = settle {
        settle.await.unwrap();
    }
    response
}

/// An invocation context: its call metadata, whether it is an observer's
/// activation, and the calling worker's name as the engine stamps it.
fn invocation(
    metadata: Option<Value>,
    activation: bool,
    worker: Option<&str>,
) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "inv-1".into(),
        caller: worker.map(|name| iii_sdk::protocol::Caller {
            worker_name: Some(name.into()),
            ..Default::default()
        }),
        activation: activation.then(|| iii_sdk::protocol::Activation {
            observer_id: "obs-1".into(),
            activation_id: Some("act-1".into()),
        }),
        observe_depth: u32::from(activation),
        metadata,
        traceparent: None,
        baggage: None,
    }
}

/// Card `question` of `session`, asked `ago_ms` before now.
fn asked_ago(db: &Arc<Mutex<Store>>, session: &str, question: &str, ago_ms: i64) -> i64 {
    let at = AgentMessage::now_ms() - ago_ms;
    db.lock()
        .unwrap()
        .rows
        .get_mut(&format!("{session}/{question}"))
        .unwrap()["asked_at"] = json!(at);
    at
}

/// End `session`'s turn, so the next send starts a turn of its own.
async fn end_turn(deps: &Deps, session: &str) {
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, session, 1000)
        .await
        .unwrap()
        .unwrap();
    record.status = crate::types::turn::TurnStatus::Completed;
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
}

fn state_of(db: &Arc<Mutex<Store>>, session: &str, question: &str) -> Value {
    db.lock().unwrap().rows[&format!("{session}/{question}")]["state"].clone()
}

/// The idempotency record a send with `key` left.
fn idem_record(db: &Arc<Mutex<Store>>, key: &str) -> Value {
    db.lock().unwrap().state[&(crate::state::IDEM_SCOPE.to_owned(), key.to_owned())].clone()
}

/// Wait up to 5 s for `question` of `session` to reach `state`.
async fn settles_to(db: &Arc<Mutex<Store>>, session: &str, question: &str, state: &str) {
    for _ in 0..100 {
        if state_of(db, session, question) == state {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!(
        "{session}/{question} stayed {}",
        state_of(db, session, question)
    );
}

// Prevents: the iii model's card staying open (and in the Needs-you index of
// every app) after the person answered it the way its tool result says, with
// their next message (the apps send the card's `Header: answer` lines).
#[tokio::test]
async fn a_persons_message_settles_the_card_it_answers() {
    use crate::needs_you::ItemKind;
    let (deps, db, server) = fixture().await;
    accept(
        &deps,
        "s",
        "t",
        "q",
        &request(json!({"expires_in_min": 30})),
    )
    .await
    .unwrap();
    asked_ago(&db, "s", "q", 1_000);
    let kinds: Vec<ItemKind> = needs_you(&deps).iter().map(|item| item.kind).collect();
    assert_eq!(kinds, [ItemKind::Question]);
    assert!(deps.ask_timers.is_armed("ask-expiry:s/q"));

    let sent = send_settled(&deps, person_send("s", "  Builds: Isolate\n")).await;
    assert!(sent.accepted);

    let entry = get(&deps, "s", "q").await.unwrap();
    assert_eq!(
        (entry.state, entry.outcome),
        (AskState::Answered, Some(Outcome::Answered))
    );
    assert_eq!(
        entry.by,
        Some(AnswerBy {
            channel: Channel::Message,
            user: None
        })
    );
    assert_eq!(entry.answer_text.as_deref(), Some("Builds: Isolate"));
    assert_eq!(entry.answers, None);
    assert!(entry.settled_at.is_some());
    assert!(needs_you(&deps).is_empty(), "{:?}", needs_you(&deps));
    assert!(!deps.ask_timers.is_armed("ask-expiry:s/q"));
    {
        let db = db.lock().unwrap();
        assert_eq!(db.events.len(), 1, "announced once: {:?}", db.events);
        assert_eq!(db.events[0]["question_id"], "q");
        assert_eq!(db.events[0]["by"], json!({"channel": "message"}));
        // The message is the answer: nothing delivered beside it.
        assert!(db.sends.is_empty(), "{:?}", db.sends);
    }
    let late = answer(&deps, response("s", "q")).await.unwrap_err();
    assert!(
        late.to_string().contains("already answered by message"),
        "{late}"
    );
    server.abort();
}

// Prevents: a client claiming the harness's own `message` channel.
#[tokio::test]
async fn a_caller_cannot_answer_as_the_next_message() {
    let (deps, _db, server) = fixture().await;
    accept(
        &deps,
        "s",
        "t",
        "q",
        &request(json!({"about":{"class":"scope"}})),
    )
    .await
    .unwrap();
    let mut forged = response("s", "q");
    forged.by.channel = Channel::Message;
    let error = answer(&deps, forged).await.unwrap_err();
    assert!(
        error.to_string().contains("set by the harness only"),
        "{error}"
    );
    let error = dismiss(
        &deps,
        DismissRequest {
            session_id: "s".into(),
            question_id: "q".into(),
            by: AnswerBy {
                channel: Channel::Message,
                user: None,
            },
        },
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("set by the harness only"),
        "{error}"
    );
    assert_eq!(get(&deps, "s", "q").await.unwrap().state, AskState::Open);
    server.abort();
}

// Prevents: a send settling a worker's card (permission, or any card whose
// answer goes to a worker), which only harness::ask::answer can answer.
#[tokio::test]
async fn a_message_never_settles_a_workers_card() {
    let (deps, db, server) = fixture().await;
    accept_card(
        &deps,
        "s",
        "t",
        "perm",
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    accept_with(
        &deps,
        "s",
        "t",
        "routed",
        &request(json!({})),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    // A v2 object alone (no deliver_to) is no model's card either.
    accept_card(
        &deps,
        "s",
        "t",
        "object",
        &request(json!({})),
        &permission_card("normal"),
        None,
    )
    .await
    .unwrap();
    for question in ["perm", "routed", "object"] {
        asked_ago(&db, "s", question, 1_000);
    }

    send_settled(&deps, person_send("s", "Allow once")).await;
    for question in ["perm", "routed", "object"] {
        assert_eq!(state_of(&db, "s", question), "open", "{question}");
    }
    assert_eq!(needs_you(&deps).len(), 3);
    assert!(db.lock().unwrap().events.is_empty());
    server.abort();
}

// Prevents: a send that is no person's message settling a card: an agent's
// send (its harness stamps the calling session), an observer's activation,
// an in-process send (a side chat's summary prompt), a message with no text,
// and a send to another session.
#[tokio::test]
async fn only_a_persons_message_to_the_session_settles_its_card() {
    use crate::functions::send::{SendRequest, handle};
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);

    let stamped = invocation(
        Some(crate::clients::engine::session_stamp("other")),
        false,
        Some("harness"),
    );
    iii_sdk::scope(
        stamped,
        Box::pin(send_settled(&deps, person_send("s", "Builds: Isolate"))),
    )
    .await;
    end_turn(&deps, "s").await;
    iii_sdk::scope(
        invocation(None, true, None),
        Box::pin(send_settled(&deps, person_send("s", "Builds: Isolate"))),
    )
    .await;
    end_turn(&deps, "s").await;
    handle(&deps, person_send("s", "Builds: Isolate"))
        .await
        .unwrap();
    end_turn(&deps, "s").await;
    let attachment_only: SendRequest = serde_json::from_value(json!({"session_id": "s",
        "idempotency_key": "msg-attachment",
        "message": {"role": "user", "timestamp": 1, "content": [
            {"type": "text", "text": "  "},
            {"type": "image", "data": "aGk=", "mime": "image/png"}]}}))
    .unwrap();
    send_settled(&deps, attachment_only).await;
    end_turn(&deps, "s").await;
    send_settled(&deps, person_send("other", "Builds: Isolate")).await;
    assert_eq!(state_of(&db, "s", "q"), "open");
    assert_eq!(needs_you(&deps).len(), 1);

    // Unstamped metadata is still a person's own call.
    end_turn(&deps, "s").await;
    let plain = invocation(Some(json!({"trace": "x"})), false, Some("iii-app"));
    iii_sdk::scope(
        plain,
        Box::pin(send_settled(&deps, person_send("s", "Builds: Isolate"))),
    )
    .await;
    assert_eq!(state_of(&db, "s", "q"), "answered");
    server.abort();
}

// Prevents: a send no person's client made settling a card with free text.
// A person's client always sends with an idempotency key; an unkeyed send
// (the iii CLI or a script an agent runs, a worker it triggers: no session
// stamp on a nested call) is no person's.
#[tokio::test]
async fn an_unkeyed_send_settles_nothing() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);
    let unkeyed: crate::functions::send::SendRequest =
        serde_json::from_value(json!({"session_id": "s", "message": "Builds: Isolate"})).unwrap();
    let (_, settle) = Box::pin(crate::functions::send::send_and_settle(&deps, unkeyed))
        .await
        .unwrap();
    assert!(settle.is_none());
    assert_eq!(state_of(&db, "s", "q"), "open");

    // The same text, keyed, from an app: the person's answer.
    end_turn(&deps, "s").await;
    iii_sdk::scope(
        invocation(None, false, Some("iii-app")),
        Box::pin(send_settled(&deps, person_send("s", "Isolate, please"))),
    )
    .await;
    assert_eq!(
        get(&deps, "s", "q").await.unwrap().answer_text.as_deref(),
        Some("Isolate, please")
    );
    server.abort();
}

// Prevents: a worker that sends into conversations on its own (with a key)
// settling a card, even with the card's own formatted answer: guest code
// through code-runner could answer its agent's card.
#[tokio::test]
async fn a_keyed_send_from_an_automated_worker_settles_nothing() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);
    for worker in crate::functions::send::AUTOMATED_SENDERS {
        iii_sdk::scope(
            invocation(None, false, Some(worker)),
            Box::pin(send_settled(&deps, person_send("s", "Builds: Isolate"))),
        )
        .await;
        assert_eq!(state_of(&db, "s", "q"), "open", "{worker}");
        end_turn(&deps, "s").await;
    }
    assert!(db.lock().unwrap().events.is_empty());
    server.abort();
}

// Prevents: a person's message landing unmarked, so a settle a restart cut
// short could not be told from an agent's send at the next boot.
#[tokio::test]
async fn a_persons_send_stamps_its_idempotency_record() {
    let (deps, db, server) = fixture().await;
    let keyed = |key: &str| -> crate::functions::send::SendRequest {
        serde_json::from_value(
            json!({"session_id": "s", "message": "Go on", "idempotency_key": key}),
        )
        .unwrap()
    };
    send_settled(&deps, keyed("msg-1")).await;
    let record = idem_record(&db, "msg-1");
    assert_eq!(record["person"], true, "{record}");
    assert_eq!(
        record["entry_id"],
        crate::ids::idem_user_entry_id("msg-1"),
        "{record}"
    );

    end_turn(&deps, "s").await;
    let stamped = invocation(
        Some(crate::clients::engine::session_stamp("other")),
        false,
        Some("harness"),
    );
    iii_sdk::scope(stamped, Box::pin(send_settled(&deps, keyed("agent-1")))).await;
    end_turn(&deps, "s").await;
    iii_sdk::scope(
        invocation(None, false, Some("kanban")),
        Box::pin(send_settled(&deps, keyed("kanban-1"))),
    )
    .await;
    end_turn(&deps, "s").await;
    crate::functions::send::handle(&deps, keyed("in-process-1"))
        .await
        .unwrap();
    for key in ["agent-1", "kanban-1", "in-process-1"] {
        assert_eq!(idem_record(&db, key).get("person"), None, "{key}");
    }
    server.abort();
}

// Prevents: a send whose answer waits on the ask store: the settle runs
// after the result is built, and one that fails is tried again.
#[tokio::test]
async fn the_send_answers_before_its_settle_and_a_failed_settle_is_retried() {
    use crate::functions::send::send_and_settle;
    let (deps, db, server) = fixture().await;
    for question in ["first", "second"] {
        accept(&deps, "s", "t", question, &request(json!({})))
            .await
            .unwrap();
    }
    asked_ago(&db, "s", "first", 1_000);
    asked_ago(&db, "s", "second", -60_000);

    let (sent, settle) = Box::pin(send_and_settle(&deps, person_send("s", "Builds: Isolate")))
        .await
        .unwrap();
    assert!(sent.accepted);
    // Nothing has yielded since the send answered: its settle has not run.
    assert_eq!(state_of(&db, "s", "first"), "open");
    settle.unwrap().await.unwrap();
    assert_eq!(state_of(&db, "s", "first"), "answered");

    end_turn(&deps, "s").await;
    asked_ago(&db, "s", "second", 1_000);
    db.lock().unwrap().fail_ask_lists = 1;
    let (_, settle) = Box::pin(send_and_settle(
        &deps,
        person_send("s", "Builds: Allow-list"),
    ))
    .await
    .unwrap();
    settle.unwrap().await.unwrap();
    assert_eq!(state_of(&db, "s", "second"), "open", "the listing failed");
    settles_to(&db, "s", "second", "answered").await;
    assert_eq!(
        get(&deps, "s", "second")
            .await
            .unwrap()
            .answer_text
            .as_deref(),
        Some("Builds: Allow-list")
    );
    server.abort();
}

// Prevents: a settle looping for good on a card other writers keep changing.
#[tokio::test]
async fn closing_a_card_gives_up_after_a_bounded_number_of_tries() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);
    {
        let mut db = db.lock().unwrap();
        db.ask_cas_conflicts = 1_000;
        db.ask_cas_calls = 0;
    }
    let settled = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        settle_by_message(&deps, "s", AgentMessage::now_ms(), "Builds: Isolate"),
    )
    .await
    .unwrap();
    let error = settled.unwrap_err();
    assert!(error.to_string().contains("kept changing"), "{error}");
    assert_eq!(db.lock().unwrap().ask_cas_calls, CLOSE_ATTEMPTS);
    assert_eq!(state_of(&db, "s", "q"), "open");
    server.abort();
}

// Prevents: a message settling a card the turn it steers posed after it was
// sent (the model had not asked yet when the person wrote).
#[tokio::test]
async fn a_card_asked_after_the_message_stays_open() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "before", &request(json!({})))
        .await
        .unwrap();
    accept(&deps, "s", "t", "after", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "before", 1_000);
    asked_ago(&db, "s", "after", -60_000);

    send_settled(&deps, person_send("s", "Builds: Isolate")).await;
    assert_eq!(state_of(&db, "s", "before"), "answered");
    assert_eq!(state_of(&db, "s", "after"), "open");
    let open: Vec<String> = needs_you(&deps)
        .into_iter()
        .filter_map(|item| item.reference.question_id)
        .collect();
    assert_eq!(open, ["after"]);

    // The direct form: a message sent before the card was asked.
    let asked = asked_ago(&db, "s", "after", 1_000);
    let settled = settle_by_message(&deps, "s", asked, "Builds: Isolate")
        .await
        .unwrap();
    assert!(settled.is_empty());
    assert_eq!(state_of(&db, "s", "after"), "open");
    server.abort();
}

// Prevents: the console's legacy harness::ask::settle recording a card as
// answered or dismissed while its ask entry (and Needs-you item) stays open.
#[tokio::test]
async fn the_legacy_settle_closes_the_entry_without_delivery() {
    use crate::ask_settlement::AskOutcome;
    use crate::functions::ask_settle::{SettleRequest, settle};
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "answered", &request(json!({})))
        .await
        .unwrap();
    accept(&deps, "s", "t", "dismissed", &request(json!({})))
        .await
        .unwrap();
    accept_card(
        &deps,
        "s",
        "t",
        "perm",
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    let legacy = |question: &str, outcome| SettleRequest {
        session_id: "s".into(),
        question_id: question.into(),
        outcome,
        turn_id: None,
    };

    settle(&deps, legacy("answered", AskOutcome::Answered))
        .await
        .unwrap();
    let answered = get(&deps, "s", "answered").await.unwrap();
    assert_eq!(
        (answered.state, answered.outcome),
        (AskState::Answered, Some(Outcome::Answered))
    );
    assert_eq!(answered.by.unwrap().channel, Channel::Chat);
    assert_eq!(answered.answer_text.as_deref(), Some(LEGACY_ANSWER_TEXT));

    settle(&deps, legacy("dismissed", AskOutcome::Dismissed))
        .await
        .unwrap();
    let dismissed = get(&deps, "s", "dismissed").await.unwrap();
    assert_eq!(
        (dismissed.state, dismissed.outcome),
        (AskState::Dismissed, Some(Outcome::Dismissed))
    );

    // A worker's card is answered through harness::ask::answer only.
    settle(&deps, legacy("perm", AskOutcome::Answered))
        .await
        .unwrap();
    assert_eq!(state_of(&db, "s", "perm"), "open");

    let open: Vec<String> = needs_you(&deps)
        .into_iter()
        .filter_map(|item| item.reference.question_id)
        .collect();
    assert_eq!(open, ["perm"]);
    let db = db.lock().unwrap();
    assert!(db.sends.is_empty(), "nothing delivered: {:?}", db.sends);
    assert_eq!(db.events.len(), 2, "{:?}", db.events);
    server.abort();
}

// Prevents: a legacy settle whose entry could not be read leaving it open
// for good: it is tried again in the background.
#[tokio::test]
async fn a_failed_legacy_settle_is_retried() {
    use crate::ask_settlement::AskOutcome;
    use crate::functions::ask_settle::{SettleRequest, settle};
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let dismiss = || SettleRequest {
        session_id: "s".into(),
        question_id: "q".into(),
        outcome: AskOutcome::Dismissed,
        turn_id: Some("t".into()),
    };
    // Whether it is answered can't be told: refused, and nothing is recorded.
    db.lock().unwrap().fail_entry_reads = 1;
    assert!(settle(&deps, dismiss()).await.is_err());
    let recorded = crate::ask_settlement::list(&deps, "s").await.unwrap();
    assert!(recorded.is_empty());
    assert!(!deps.ask_timers.is_armed("ask-legacy:s/q"));
    // Recorded, and only the entry is still open.
    {
        let mut db = db.lock().unwrap();
        db.pass_entry_reads = 1;
        db.fail_entry_reads = 1;
    }
    settle(&deps, dismiss()).await.unwrap();
    assert_eq!(state_of(&db, "s", "q"), "open");
    assert!(deps.ask_timers.is_armed("ask-legacy:s/q"));
    settles_to(&db, "s", "q", "dismissed").await;
    server.abort();
}

/// A transcript row: the card's own result entry of `turn`/`question`.
fn card_result(turn: &str, question: &str) -> Value {
    json!({"entry_id": crate::ids::function_result_entry_id(turn, question),
        "message": {"role": "function_result", "function_call_id": question,
            "function_id": "harness::ask", "content": [], "is_error": false, "timestamp": 1}})
}

/// A transcript row: a user message sent at `at`, with `origin` when set.
fn user_row(entry_id: &str, text: &str, at: i64, origin: Option<Value>) -> Value {
    let mut row = json!({"entry_id": entry_id, "message": {"role": "user",
        "content": [{"type": "text", "text": text}], "timestamp": at}});
    if let Some(origin) = origin {
        row["origin"] = origin;
    }
    row
}

/// The idempotency record of a send with `key` into `session`, stamped a
/// person's or not.
fn sent_with_key(db: &Arc<Mutex<Store>>, key: &str, session: &str, person: bool) -> String {
    let entry_id = crate::ids::idem_user_entry_id(key);
    let mut record = json!({"session_id": session, "turn_id": "t2",
        "entry_id": entry_id, "ts": 1});
    if person {
        record["person"] = json!(true);
    }
    db.lock().unwrap().state.insert(
        (crate::state::IDEM_SCOPE.to_owned(), key.to_owned()),
        record,
    );
    entry_id
}

// Prevents: a card the person answered by a message before this harness
// settled such cards staying in every app's Needs-you for good. The boot heal
// reads the transcript after the card: only a message sent after the card
// was asked, with no origin and not a card's delivered answer, may answer it.
#[tokio::test]
async fn the_boot_heal_settles_cards_a_later_message_answered() {
    let (deps, db, server) = fixture().await;
    let sessions = ["stuck", "noticed", "queued", "delivered", "unanswered"];
    let mut asked = BTreeMap::new();
    for session in sessions {
        accept(&deps, session, "t", "q", &request(json!({})))
            .await
            .unwrap();
        asked.insert(session, asked_ago(&db, session, "q", 60_000));
    }
    accept_card(
        &deps,
        "other",
        "t",
        "perm",
        &permission_request(),
        &permission_card("normal"),
        Some("acp-fake".into()),
    )
    .await
    .unwrap();
    let perm_asked = asked_ago(&db, "other", "perm", 60_000);
    // A person's own message, stamped: only the worker-card check keeps
    // the permission card open.
    let typed = sent_with_key(&db, "msg-typed", "other", true);
    let later = |session: &str| asked[session] + 1_000;
    {
        let mut db = db.lock().unwrap();
        let mut transcript = |session: &str, rows: Vec<Value>| {
            let mut all = vec![card_result("t", "q")];
            all.extend(rows);
            db.transcripts.insert(session.into(), all);
        };
        transcript(
            "stuck",
            vec![user_row(
                "e_answer",
                "Builds: Isolate",
                later("stuck"),
                None,
            )],
        );
        transcript(
            "noticed",
            vec![
                user_row(
                    "e_notice",
                    "Builds: Isolate",
                    later("noticed"),
                    Some(json!({"notification": true})),
                ),
                user_row(
                    "e_child",
                    "Builds: Isolate",
                    later("noticed"),
                    Some(json!({"turn_id": "t2"})),
                ),
            ],
        );
        // Queued before the card was asked: it lands after it.
        transcript(
            "queued",
            vec![user_row(
                "e_q_early",
                "Builds: Isolate",
                asked["queued"] - 1,
                None,
            )],
        );
        transcript(
            "delivered",
            vec![user_row(
                &crate::ids::idem_user_entry_id("ask:delivered/other-card"),
                "Builds: Allow-list",
                later("delivered"),
                None,
            )],
        );
        transcript("unanswered", vec![]);
        db.transcripts.insert(
            "other".into(),
            vec![
                card_result("t", "perm"),
                user_row(&typed, "Allow once", perm_asked + 1_000, None),
            ],
        );
    }
    // Every card but the worker's needs the person until the heal.
    assert_eq!(needs_you(&deps).len(), 6);

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!((pass.settled, pass.failed.len()), (1, 0));
    let healed = get(&deps, "stuck", "q").await.unwrap();
    assert_eq!(
        (healed.state, healed.outcome),
        (AskState::Answered, Some(Outcome::Answered))
    );
    assert_eq!(healed.by.unwrap().channel, Channel::Message);
    assert_eq!(healed.answer_text.as_deref(), Some("Builds: Isolate"));
    for session in ["noticed", "queued", "delivered", "unanswered"] {
        assert_eq!(state_of(&db, session, "q"), "open", "{session}");
    }
    assert_eq!(state_of(&db, "other", "perm"), "open");
    assert_eq!(needs_you(&deps).len(), 5);
    assert_eq!(db.lock().unwrap().events.len(), 1);
    assert!(db.lock().unwrap().sends.is_empty());

    // Idempotent: nothing more to settle.
    assert_eq!(heal_answered(&deps, None).await.unwrap().settled, 0);
    server.abort();
}

// Prevents: the heal taking a message no person sent for a card's answer:
// an agent's send into the session and a side chat's summary prompt carry no
// origin either. It takes a message stamped a person's (in this session),
// whatever its text, and the card's own formatted answer, stamped or not.
#[tokio::test]
async fn the_heal_takes_only_a_persons_message_or_the_cards_own_answer() {
    let (deps, db, server) = fixture().await;
    let sessions = ["agent", "summary", "forged", "legacy", "stamped"];
    let mut asked = BTreeMap::new();
    for session in sessions {
        accept(&deps, session, "t", "q", &request(json!({})))
            .await
            .unwrap();
        asked.insert(session, asked_ago(&db, session, "q", 60_000));
    }
    let agent_keyed = sent_with_key(&db, "agent-key", "agent", false);
    let forged = sent_with_key(&db, "msg-forged", "elsewhere", true);
    let stamped = sent_with_key(&db, "msg-1", "stamped", true);
    {
        let mut db = db.lock().unwrap();
        let mut transcript = |session: &str, rows: Vec<Value>| {
            let mut all = vec![card_result("t", "q")];
            all.extend(rows);
            db.transcripts.insert(session.into(), all);
        };
        transcript(
            "agent",
            vec![
                user_row("e_0a1b", "Use the allow-list", asked["agent"] + 1_000, None),
                user_row(&agent_keyed, "Isolate it", asked["agent"] + 2_000, None),
            ],
        );
        transcript(
            "summary",
            vec![user_row(
                "e_9f8e",
                "Summarize this side chat for the main conversation.",
                asked["summary"] + 1_000,
                None,
            )],
        );
        transcript(
            "forged",
            vec![user_row(&forged, "Isolate", asked["forged"] + 1_000, None)],
        );
        transcript(
            "legacy",
            vec![user_row(
                "e_old",
                "Builds: Isolate",
                asked["legacy"] + 1_000,
                None,
            )],
        );
        transcript(
            "stamped",
            vec![
                user_row(
                    &stamped,
                    "isolate it please",
                    asked["stamped"] + 1_000,
                    None,
                ),
                user_row(
                    "e_more",
                    "Builds: Allow-list",
                    asked["stamped"] + 2_000,
                    None,
                ),
            ],
        );
    }

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!((pass.settled, pass.failed.len()), (2, 0));
    for session in ["agent", "summary", "forged"] {
        assert_eq!(state_of(&db, session, "q"), "open", "{session}");
    }
    let answer = |session: &str| {
        db.lock().unwrap().rows[&format!("{session}/q")]["answer_text"]
            .as_str()
            .map(str::to_owned)
    };
    assert_eq!(answer("legacy").as_deref(), Some("Builds: Isolate"));
    // The first message that answers the card, stamped: the scan stops there.
    assert_eq!(answer("stamped").as_deref(), Some("isolate it please"));
    let reads = db.lock().unwrap().idem_reads.clone();
    assert_eq!(
        reads.iter().filter(|key| key.as_str() == "msg-1").count(),
        1,
        "{reads:?}"
    );
    server.abort();
}

// Prevents: a card the console's harness::ask::settle recorded as answered
// or dismissed staying open because that call's entry close failed.
#[tokio::test]
async fn the_heal_closes_cards_the_console_recorded_as_settled() {
    use crate::ask_settlement::{AskOutcome, AskSettlement};
    let (deps, db, server) = fixture().await;
    for question in ["answered", "dismissed", "unrecorded"] {
        accept(&deps, "s", "t", question, &request(json!({})))
            .await
            .unwrap();
    }
    for (question, outcome) in [
        ("answered", AskOutcome::Answered),
        ("dismissed", AskOutcome::Dismissed),
    ] {
        crate::ask_settlement::settle(
            &deps,
            "s",
            AskSettlement {
                question_id: question.into(),
                outcome,
                settled_at: 1,
            },
        )
        .await
        .unwrap();
    }

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!((pass.settled, pass.failed.len()), (2, 0));
    let answered = get(&deps, "s", "answered").await.unwrap();
    assert_eq!(answered.state, AskState::Answered);
    assert_eq!(answered.by.unwrap().channel, Channel::Chat);
    assert_eq!(answered.answer_text.as_deref(), Some(LEGACY_ANSWER_TEXT));
    assert_eq!(state_of(&db, "s", "dismissed"), "dismissed");
    assert_eq!(state_of(&db, "s", "unrecorded"), "open");
    assert!(db.lock().unwrap().sends.is_empty());
    server.abort();
}

// Prevents: a heal that reads a session's transcript once per card, that
// fails the whole pass on one unreadable session, or that leaves open a card
// whose result left the active path (an earlier message edited) although a
// later answer is on the path.
#[tokio::test]
async fn the_heal_reads_each_session_once_and_skips_one_it_cannot_read() {
    let (deps, db, server) = fixture().await;
    for question in ["a_forked", "b_stuck", "c_stuck", "d_open"] {
        accept(&deps, "s", "t", question, &request(json!({})))
            .await
            .unwrap();
    }
    accept(&deps, "other", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let forked = asked_ago(&db, "s", "a_forked", 60_000);
    let stuck = asked_ago(&db, "s", "b_stuck", 50_000);
    asked_ago(&db, "s", "c_stuck", 40_000);
    // Asked after every message: still open after the pass.
    asked_ago(&db, "s", "d_open", -60_000);
    let other = asked_ago(&db, "other", "q", 60_000);
    {
        let mut db = db.lock().unwrap();
        db.transcripts.insert(
            "s".into(),
            vec![
                // The forked card's result is no longer on the path.
                user_row("e_edit", "Builds: Isolate", forked + 1_000, None),
                card_result("t", "b_stuck"),
                card_result("t", "c_stuck"),
                user_row("e_answer", "Builds: Allow-list", stuck + 20_000, None),
            ],
        );
        db.transcripts.insert(
            "other".into(),
            vec![
                card_result("t", "q"),
                user_row("e_answer", "Builds: Isolate", other + 1_000, None),
            ],
        );
        db.failing_transcripts.insert("other".into());
        db.transcript_reads.clear();
    }

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!(pass.settled, 3);
    assert_eq!(pass.failed.iter().collect::<Vec<_>>(), ["other"]);
    assert_eq!(state_of(&db, "other", "q"), "open");
    let answer = |question: &str| {
        db.lock().unwrap().rows[&format!("s/{question}")]["answer_text"]
            .as_str()
            .map(str::to_owned)
    };
    assert_eq!(answer("a_forked").as_deref(), Some("Builds: Isolate"));
    assert_eq!(answer("b_stuck").as_deref(), Some("Builds: Allow-list"));
    assert_eq!(answer("c_stuck").as_deref(), Some("Builds: Allow-list"));
    {
        let mut db = db.lock().unwrap();
        // The first card's result is off the path: one read after it, then
        // the whole path, for all four cards.
        let reads: Vec<&str> = db
            .transcript_reads
            .iter()
            .map(String::as_str)
            .filter(|session| *session == "s")
            .collect();
        assert_eq!(reads.len(), 2, "{reads:?}");
        db.failing_transcripts.clear();
        db.transcript_reads.clear();
    }

    // The next try reads only the session that failed (`s` still has an
    // open card).
    assert_eq!(state_of(&db, "s", "d_open"), "open");
    let again = heal_answered(&deps, Some(&pass.failed)).await.unwrap();
    assert_eq!((again.settled, again.failed.len()), (1, 0));
    assert_eq!(db.lock().unwrap().transcript_reads, ["other"]);
    assert_eq!(state_of(&db, "other", "q"), "answered");
    server.abort();
}

#[test]
fn a_formatted_answer_names_each_questions_options_in_order() {
    let card = |questions: Value| -> Entry {
        serde_json::from_value(json!({"session_id": "s", "question_id": "q",
            "turn_id": "t", "questions": questions, "about": {}, "asked_at": 1,
            "on_expiry": "block", "state": "open"}))
        .unwrap()
    };
    let option = |label: &str| json!({"label": label});
    let two = card(json!([
        {"header": "Builds", "question": "?", "options": [option("Isolate"), option("Allow-list")]},
        {"header": "Scope", "question": "?", "multi_select": true,
            "options": [option("Repo"), option("Org, all"), option("Team")]},
    ]));
    for text in [
        "Builds: Isolate\nScope: Repo",
        "  Builds: Allow-list\nScope: Repo, Org, all, Team \n",
        "Builds: Isolate\nScope: Org, all",
        "Builds: Isolate\nScope: Repo, Team",
    ] {
        assert!(is_formatted_answer(&two, text), "{text:?}");
    }
    for text in [
        // An Other text, or prose that looks like an answer.
        "Builds: Isolate it\nScope: Repo",
        "Builds: Isolate\nScope: the whole repo",
        // Out of option order, repeated, or empty.
        "Builds: Isolate\nScope: Team, Repo",
        "Builds: Isolate\nScope: Repo, Repo",
        "Builds: Isolate\nScope: ",
        // A single-select question takes one label.
        "Builds: Isolate, Allow-list\nScope: Repo",
        "Builds: Isolate",
        "Scope: Repo\nBuilds: Isolate",
        "Builds:Isolate\nScope: Repo",
        "builds: Isolate\nScope: Repo",
        "Builds: (skipped)\nScope: Repo",
        "Builds: Isolate\nScope: Repo\nMore",
        "",
    ] {
        assert!(!is_formatted_answer(&two, text), "{text:?}");
    }
    let deploy = card(json!([{"header": "Deploy", "question": "?",
        "options": [option("Staging"), option("Production")]}]));
    assert!(is_formatted_answer(&deploy, "Deploy: Staging"));
    assert!(!is_formatted_answer(&deploy, "Deploy: staging is live"));
    assert!(!is_formatted_answer(&card(json!([])), "Builds: Isolate"));
}

#[test]
fn a_long_message_is_kept_cut_on_a_character_boundary() {
    let text = "é".repeat(MESSAGE_ANSWER_MAX_BYTES);
    let kept = message_answer_text(&text);
    assert!(kept.len() <= MESSAGE_ANSWER_MAX_BYTES, "{}", kept.len());
    assert!(kept.ends_with('…'));
    assert_eq!(message_answer_text("  short \n"), "short");
}

// Prevents: a deduplicated retry of an earlier send settling a card asked
// after that send (the retry appends nothing, so it answers nothing).
#[tokio::test]
async fn a_deduplicated_retry_settles_nothing() {
    use crate::functions::send::SendRequest;
    let (deps, db, server) = fixture().await;
    let keyed = || -> SendRequest {
        serde_json::from_value(json!({"session_id": "s", "message": "Go on",
            "idempotency_key": "client-key-1"}))
        .unwrap()
    };
    send_settled(&deps, keyed()).await;
    end_turn(&deps, "s").await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);

    let sent = user_row("e_idem_client-key-1", "Go on", 1, None);
    let transcript = vec![sent, card_result("t", "q")];
    db.lock()
        .unwrap()
        .transcripts
        .insert("s".into(), transcript);

    let retry = send_settled(&deps, keyed()).await;
    assert_eq!(retry.deduplicated, Some(true));
    assert_eq!(state_of(&db, "s", "q"), "open");
    server.abort();
}

// Prevents: a card open for good in every app's Needs-you, when the harness
// died after it started the turn of the message that answers the card and
// before it noted the send or settled the card. The client sends it again.
#[tokio::test]
async fn a_message_sent_again_after_a_crash_settles_its_card() {
    let (deps, db, server) = fixture().await;
    end_turn(&deps, "s").await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    let asked_at = asked_ago(&db, "s", "q", 1_000);
    let open = db.lock().unwrap().rows["s/q"].clone();
    let answer = person_send("s", "Builds: Isolate");
    let key = answer.idempotency_key.clone().unwrap();
    let first = send_settled(&deps, answer.clone()).await;
    {
        let mut db = db.lock().unwrap();
        let noted = (crate::state::IDEM_SCOPE.to_owned(), key.clone());
        db.state.remove(&noted).unwrap();
        db.rows.insert("s/q".into(), open);
        let entry_id = crate::ids::idem_user_entry_id(&key);
        let sent = user_row(&entry_id, "Builds: Isolate", asked_at + 1, None);
        let transcript = vec![card_result("t", "q"), sent];
        db.transcripts.insert("s".into(), transcript);
    }
    assert_eq!(state_of(&db, "s", "q"), "open");

    let again = send_settled(&deps, answer).await;
    assert_eq!(again.deduplicated, Some(true));
    assert_eq!(again.turn_id, first.turn_id);
    assert_eq!(state_of(&db, "s", "q"), "answered");
    server.abort();
}

// The person's message that steers the asking turn after its card was asked
// is the card's answer: the agent reads it right after the card.
#[tokio::test]
async fn a_message_steering_the_asking_turn_answers_its_card() {
    let (deps, db, server) = fixture().await;
    let mut record = crate::state::get_turn_unhydrated(&deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    record.status = crate::types::turn::TurnStatus::Running;
    crate::state::put_turn(&deps.iii, &record, 1000)
        .await
        .unwrap();
    accept(&deps, "s", &record.turn_id, "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);

    let sent = send_settled(&deps, person_send("s", "Builds: Isolate")).await;
    assert_eq!(sent.turn_id, record.turn_id, "merged into the asking turn");
    assert_eq!(sent.queued, Some(true));
    assert_eq!(state_of(&db, "s", "q"), "answered");
    server.abort();
}

/// Set when person stamps began, as an earlier boot left it.
fn stamps_since(db: &Arc<Mutex<Store>>, at: i64) {
    db.lock()
        .unwrap()
        .rows
        .insert(PERSON_STAMPS_KEY.into(), json!({ PERSON_STAMPS_FIELD: at }));
}

// Prevents: a heal that takes an agent's formatted-looking text for an
// answer after person stamps began, or that moves when they began. Only a
// message sent before then may answer a card unstamped.
#[tokio::test]
async fn after_stamps_began_only_a_stamped_message_heals() {
    let (deps, db, server) = fixture().await;
    let began = AgentMessage::now_ms() - 120_000;
    stamps_since(&db, began);
    for session in ["old", "new", "stamped"] {
        accept(&deps, session, "t", "q", &request(json!({})))
            .await
            .unwrap();
    }
    let old = asked_ago(&db, "old", "q", 180_000);
    let new = asked_ago(&db, "new", "q", 60_000);
    let stamped_at = asked_ago(&db, "stamped", "q", 60_000);
    let stamped = sent_with_key(&db, "msg-1", "stamped", true);
    {
        let mut db = db.lock().unwrap();
        for (session, row) in [
            (
                "old",
                user_row("e_old", "Builds: Isolate", old + 1_000, None),
            ),
            (
                "new",
                user_row("e_new", "Builds: Isolate", new + 1_000, None),
            ),
            (
                "stamped",
                user_row(&stamped, "Builds: Isolate", stamped_at + 1_000, None),
            ),
        ] {
            db.transcripts
                .insert(session.into(), vec![card_result("t", "q"), row]);
        }
    }

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!((pass.settled, pass.failed.len()), (2, 0));
    assert_eq!(state_of(&db, "old", "q"), "answered");
    assert_eq!(state_of(&db, "new", "q"), "open");
    assert_eq!(state_of(&db, "stamped", "q"), "answered");
    // The marker stays as the first boot wrote it, and is no ask entry.
    assert_eq!(
        db.lock().unwrap().rows[PERSON_STAMPS_KEY][PERSON_STAMPS_FIELD],
        began
    );
    let listed = list(&deps, ListRequest::default()).await.unwrap().entries;
    assert_eq!(listed.len(), 3);
    server.abort();
}

// Prevents: a harness that never records when person stamps began (every
// formatted-looking message would stay a legacy answer) or rewrites it on
// each boot.
#[tokio::test]
async fn the_first_heal_records_when_stamps_began_once() {
    let (deps, db, server) = fixture().await;
    let before = AgentMessage::now_ms();
    heal_answered(&deps, None).await.unwrap();
    let began = db.lock().unwrap().rows[PERSON_STAMPS_KEY][PERSON_STAMPS_FIELD]
        .as_i64()
        .unwrap();
    assert!(began >= before, "{began} < {before}");
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    heal_answered(&deps, None).await.unwrap();
    assert_eq!(
        db.lock().unwrap().rows[PERSON_STAMPS_KEY][PERSON_STAMPS_FIELD],
        began
    );
    server.abort();
}

// The shape of a real stuck card: a header and an exact option label, with
// accents, answered through the card before stamps began, heals; prose that
// starts like an answer to a card does not.
#[tokio::test]
async fn a_legacy_card_answer_heals_and_lookalike_prose_does_not() {
    let (deps, db, server) = fixture().await;
    let questions = |header: &str, labels: [&str; 2]| {
        request(json!({"questions": [{"header": header, "question": "Como?",
            "options": [{"label": labels[0]}, {"label": labels[1]}]}]}))
    };
    accept(
        &deps,
        "acesso",
        "t",
        "q",
        &questions("Acesso", ["Só com senha", "Com biometria"]),
    )
    .await
    .unwrap();
    accept(
        &deps,
        "deploy",
        "t",
        "q",
        &questions("Deploy", ["Staging", "Production"]),
    )
    .await
    .unwrap();
    let acesso = asked_ago(&db, "acesso", "q", 60_000);
    let deploy = asked_ago(&db, "deploy", "q", 60_000);
    {
        let mut db = db.lock().unwrap();
        db.transcripts.insert(
            "acesso".into(),
            vec![
                card_result("t", "q"),
                user_row("e_a", "Acesso: Só com senha", acesso + 1_000, None),
            ],
        );
        db.transcripts.insert(
            "deploy".into(),
            vec![
                card_result("t", "q"),
                user_row("e_d", "Deploy: staging is live", deploy + 1_000, None),
            ],
        );
    }

    let pass = heal_answered(&deps, None).await.unwrap();
    assert_eq!((pass.settled, pass.failed.len()), (1, 0));
    assert_eq!(
        get(&deps, "acesso", "q")
            .await
            .unwrap()
            .answer_text
            .as_deref(),
        Some("Acesso: Só com senha")
    );
    assert_eq!(state_of(&db, "deploy", "q"), "open");
    server.abort();
}

// Prevents: a settle that fails for good being retried forever: after
// SETTLE_ATTEMPTS tries it is left to the boot heal.
#[tokio::test]
async fn a_failing_message_settle_stops_after_its_attempts() {
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    asked_ago(&db, "s", "q", 1_000);
    db.lock().unwrap().fail_ask_lists = 1_000;
    let retry = MessageSettle {
        session_id: "s".into(),
        sent_at: AgentMessage::now_ms(),
        text: "Builds: Isolate".into(),
        attempt: 2,
    };
    let id = retry.timer_id();
    assert_eq!(
        id,
        MessageSettle {
            attempt: 7,
            ..MessageSettle {
                session_id: "s".into(),
                sent_at: retry.sent_at,
                text: "Builds: Isolate".into(),
                attempt: 2,
            }
        }
        .timer_id(),
        "one timer per message"
    );
    settle_by_message_later(&deps, retry, std::time::Duration::from_millis(1));
    let tries = || 1_000 - db.lock().unwrap().fail_ask_lists;
    for _ in 0..100 {
        if tries() >= SETTLE_ATTEMPTS as usize - 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    assert_eq!(tries(), SETTLE_ATTEMPTS as usize - 1, "tries 2..=10");
    assert!(!deps.ask_timers.is_armed(&id));
    assert_eq!(state_of(&db, "s", "q"), "open");
    server.abort();
}

// Prevents: a legacy settle that fails for good being retried forever.
#[tokio::test]
async fn a_failing_legacy_settle_stops_after_its_attempts() {
    use crate::ask_settlement::AskOutcome;
    let (deps, db, server) = fixture().await;
    accept(&deps, "s", "t", "q", &request(json!({})))
        .await
        .unwrap();
    db.lock().unwrap().fail_entry_reads = 1_000;
    let retry = LegacySettle {
        session_id: "s".into(),
        question_id: "q".into(),
        outcome: AskOutcome::Answered,
        turn_id: None,
        attempt: 2,
    };
    settle_legacy_later(&deps, retry, std::time::Duration::from_millis(1));
    let tries = || 1_000 - db.lock().unwrap().fail_entry_reads;
    for _ in 0..100 {
        if tries() >= SETTLE_ATTEMPTS as usize - 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
    assert_eq!(tries(), SETTLE_ATTEMPTS as usize - 1, "tries 2..=10");
    assert!(!deps.ask_timers.is_armed("ask-legacy:s/q"));
    assert_eq!(state_of(&db, "s", "q"), "open");
    server.abort();
}

#[test]
fn an_answer_in_words_names_its_files() {
    let entry = serde_json::from_value(json!({ "entry_id": "e_1", "message": { "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "read @attachment(id=\"a_1\") first" },
                { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 }
            ] } }))
    .unwrap();
    assert_eq!(
        message_after(&entry, 0),
        Some(("read plan.md first".to_string(), 1))
    );
}

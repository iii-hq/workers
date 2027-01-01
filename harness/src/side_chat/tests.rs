//! Sidechats over an isolated SDK transport: a fake engine with an
//! in-memory session-manager (fork, patch-meta, list, transcript) and state.
//! No live engine, no model.

use super::*;
use futures_util::{SinkExt, StreamExt};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::Message as Frame;

use crate::ask_store::{self, AskState, Entry};
use crate::functions::send;
use crate::types::turn::{CallCheckpoint, CallState, ParentLink, SkillContext};

pub(crate) const MAIN: &str = "s_main";
const TIMEOUT: u64 = 2_000;

/// A call of it restarts the engine.
pub(crate) const RESTARTS: &str = "test::restarts";

#[derive(Default)]
pub(crate) struct Data {
    pub(crate) state: BTreeMap<(String, String), Value>,
    pub(crate) sessions: BTreeMap<String, Value>,
    pub(crate) entries: BTreeMap<String, Vec<Value>>,
    pub(crate) calls: Vec<(String, Value)>,
    clock: i64,
    /// The next calls of these fail, one each.
    failing: Vec<&'static str>,
    forks: u64,
    /// What `router::models::get` lists, as `provider/id`.
    pub(crate) models: Vec<String>,
    /// `claude-code::permissions::check`'s answer by the command, path or
    /// address asked about; another one is `ask` with a card.
    pub(crate) allowed: BTreeMap<String, Value>,
    /// How many reads of a turn's record fail before one answers.
    pub(crate) unread_turns: usize,
    /// How many `state::list` fail before one answers.
    pub(crate) unread_lists: usize,
    /// How many writes that close an answered card fail before one lands.
    pub(crate) unclosed_cards: usize,
    /// What approval-gate denies, whatever the conversation: a function, or
    /// one of another namespace as `namespace/function`.
    pub(crate) denied: std::collections::BTreeSet<String>,
    /// What it lets every conversation call.
    pub(crate) open: std::collections::BTreeSet<String>,
    /// It answers what the harness can't read.
    pub(crate) unread_verdicts: bool,
    /// It fails, and its error quotes the arguments it was asked about.
    pub(crate) verdicts_fail: bool,
    /// Functions that never answer.
    pub(crate) silent: std::collections::BTreeSet<String>,
    /// The background jobs the shell worker has; `None`: it is not there, or
    /// too old to answer.
    pub(crate) shell: Option<Vec<Value>>,
    /// What `secrets` keeps.
    pub(crate) private: Option<&'static str>,
    /// The error `secrets` answers with instead.
    pub(crate) scrub_fails: Option<&'static str>,
    /// The longest call `secrets` gets to the end of in time, when there is
    /// one it does not.
    pub(crate) scrubs_up_to: Option<usize>,
    /// The observer of what `secrets` says of its forms.
    pub(crate) watch: Option<String>,
    /// `secrets` is there, and has yet to take that observer in.
    pub(crate) not_taken: bool,
    /// What the engine says of that observer, next to its next answer to
    /// `payments::reads` and ahead of it on the connection.
    pub(crate) says: Vec<Value>,
}

impl Data {
    pub(crate) fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn tick(&mut self) -> i64 {
        self.clock += 1_000;
        self.clock
    }

    fn rpc(
        &mut self,
        function: &str,
        p: &Value,
        action: &Value,
    ) -> Result<Value, (String, String)> {
        self.calls.push((function.into(), p.clone()));
        if let Some(at) = self.failing.iter().position(|id| *id == function) {
            self.failing.remove(at);
            return Err(("session/storage".into(), "disk full".into()));
        }
        if action["type"] == "enqueue" {
            return Ok(json!({ "message_receipt_id": "receipt" }));
        }
        let scope = p["scope"].as_str().unwrap_or_default().to_string();
        let key = p["key"].as_str().unwrap_or_default().to_string();
        let sid = p["session_id"].as_str().unwrap_or_default().to_string();
        Ok(match function {
            "state::get" | "harness::state::get"
                if scope == crate::state::TURN_SCOPE && self.unread_turns > 0 =>
            {
                self.unread_turns -= 1;
                return Err(("adapter_error".into(), "the store is away".into()));
            }
            "state::get" | "harness::state::get" => self.get(&scope, &key),
            // The state worker keeps a claimed scope from its public functions.
            "state::set" | "state::delete" if crate::state::is_binding_scope(&scope) => {
                return Err((
                    "invocation_failed".into(),
                    format!("RESERVED_SCOPE: `{scope}` is private worker bookkeeping"),
                ));
            }
            "state::set" | "harness::state::set" => {
                self.state.insert((scope, key), p["value"].clone());
                json!({})
            }
            "state::delete" | "harness::state::delete" => {
                self.state.remove(&(scope, key));
                json!({})
            }
            "state::list" | "harness::state::list" if self.unread_lists > 0 => {
                self.unread_lists -= 1;
                return Err(("adapter_error".into(), "the store is away".into()));
            }
            "state::list" | "harness::state::list" => Value::Array(
                self.state
                    .iter()
                    .filter(|((s, _), _)| *s == scope)
                    .map(|(_, v)| v.clone())
                    .collect(),
            ),
            "state::list_keys" => json!({ "keys": self
                .state
                .keys()
                .filter(|(s, _)| *s == scope)
                .map(|(_, k)| k.clone())
                .collect::<Vec<_>>() }),
            "harness::state::compare-and-set"
                if p["value"]["state"] == "answered" && self.unclosed_cards > 0 =>
            {
                self.unclosed_cards -= 1;
                return Err(("adapter_error".into(), "the store is away".into()));
            }
            "harness::state::compare-and-set" => {
                let old = self.get(&scope, &key);
                let swapped = old == p["expected"];
                if swapped {
                    self.state.insert((scope, key), p["value"].clone());
                }
                json!({ "swapped": swapped, "current": old })
            }
            "state::claim-namespace" => json!({ "claimed": true }),
            "engine::functions::list" => json!({ "functions": [] }),
            "engine::functions::info" if p["function_ids"] == json!(["secrets::form::scrub"]) => {
                let mut scrub = json!({ "function_id": "secrets::form::scrub" });
                if self.scrub_fails == Some("function_not_found") {
                    scrub["error"] = json!("not_found");
                }
                json!({ "functions": [scrub] })
            }
            "engine::observers::get" if self.watch.is_some() && p["id"] == json!(self.watch) => {
                let gone = self.scrub_fails == Some("function_not_found") && !self.not_taken;
                let reason = gone.then(|| json!({ "code": "OWNER_UNAVAILABLE", "message": "" }));
                json!({ "id": p["id"], "state": "pending", "reason": reason })
            }
            "engine::observers::get" => {
                return Err(("OBSERVER_NOT_FOUND".into(), "no such observer".into()));
            }
            "engine::workers::register" => json!({ "success": true }),
            "session::get" => self
                .sessions
                .get(&sid)
                .map(|meta| json!({ "meta": meta }))
                .unwrap_or(Value::Null),
            "session::ensure" => {
                let meta = self.sessions.get(&sid).cloned().ok_or((
                    "session/not_found".to_string(),
                    format!("ensure must not create {sid}"),
                ))?;
                json!({ "created": false, "meta": meta })
            }
            "session::list" => {
                let filter = p["metadata"].as_object().cloned().unwrap_or_default();
                let sessions: Vec<Value> = self
                    .sessions
                    .values()
                    .filter(|s| filter.iter().all(|(k, v)| s["metadata"].get(k) == Some(v)))
                    .cloned()
                    .collect();
                json!({ "sessions": sessions })
            }
            "session::patch-meta" => {
                let now = self.tick();
                let meta = self
                    .sessions
                    .get_mut(&sid)
                    .ok_or(("session/not_found".to_string(), sid.clone()))?;
                let metadata = meta["metadata"].as_object_mut().unwrap();
                for key in p["unset"].as_array().into_iter().flatten() {
                    metadata.remove(key.as_str().unwrap());
                }
                for (key, value) in p["set"].as_object().into_iter().flatten() {
                    metadata.insert(key.clone(), value.clone());
                }
                for field in ["title", "description"] {
                    if let Some(value) = p.get(field) {
                        meta[field] = value.clone();
                    }
                }
                if p["touch"] != json!(false) {
                    meta["updated_at"] = json!(now);
                }
                json!({ "meta": meta })
            }
            "session::fork" => {
                let entry = p["entry_id"].as_str().unwrap_or_default();
                let source = self.entries.get(&sid).cloned().unwrap_or_default();
                let Some(at) = source.iter().position(|e| e["entry_id"] == entry) else {
                    return Err((
                        "session/entry_not_found".into(),
                        format!("entry {entry} does not exist in session {sid}"),
                    ));
                };
                // Never the same in two tests: `metrics` keeps the counters of
                // a settled session by its id, for the whole process.
                static FORKS: AtomicU64 = AtomicU64::new(1);
                let new_id = format!("s_fork{}", FORKS.fetch_add(1, Ordering::Relaxed));
                let copies: Vec<Value> = source[..=at]
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let mut copy = e.clone();
                        copy["entry_id"] = json!(format!("e_{new_id}_{i}"));
                        copy
                    })
                    .collect();
                let now = self.tick();
                let mut meta = self.sessions[&sid].clone();
                meta["session_id"] = json!(new_id);
                meta["title"] = p.get("title").cloned().unwrap_or(meta["title"].clone());
                meta["forked_from"] = json!(sid);
                meta["status"] = json!("idle");
                meta["created_at"] = json!(now);
                meta["updated_at"] = json!(now);
                meta["message_count"] =
                    json!(copies.iter().filter(|e| !e["message"].is_null()).count());
                self.entries.insert(new_id.clone(), copies);
                self.sessions.insert(new_id.clone(), meta.clone());
                json!({ "session_id": new_id, "meta": meta })
            }
            "session::messages-tail" => {
                let limit = p["limit"].as_u64().unwrap_or(20) as usize;
                let spoken: Vec<Value> = self
                    .entries
                    .get(&sid)
                    .into_iter()
                    .flatten()
                    .filter(|e| !e["message"].is_null())
                    .cloned()
                    .collect();
                let skip = spoken.len().saturating_sub(limit);
                json!({ "messages": spoken[skip..] })
            }
            "session::messages" => {
                json!({ "messages": self.entries.get(&sid).cloned().unwrap_or_default() })
            }
            "session::append" => {
                let now = self.tick();
                let entries = self.entries.entry(sid.clone()).or_default();
                let id = p["entry_id"].clone();
                if !entries.iter().any(|e| e["entry_id"] == id) {
                    let mut entry = json!({ "entry_id": id });
                    for part in ["message", "custom", "origin"] {
                        if let Some(value) = p.get(part) {
                            entry[part] = value.clone();
                        }
                    }
                    entries.push(entry);
                    if let Some(meta) = self.sessions.get_mut(&sid) {
                        let count = meta["message_count"].as_u64().unwrap_or(0);
                        meta["message_count"] = json!(count + 1);
                        meta["updated_at"] = json!(now);
                    }
                }
                json!({ "entry_id": id })
            }
            "session::delete" => json!({ "deleted": self.sessions.remove(&sid).is_some() }),
            "session::create" => {
                self.forks += 1;
                let new_id = format!("s_new{}", self.forks);
                let mut created = meta(
                    &new_id,
                    p["title"].as_str().unwrap_or_default(),
                    p["metadata"].clone(),
                    0,
                );
                created["harness"] = p["harness"].clone();
                self.sessions.insert(new_id.clone(), created);
                json!({ "session_id": new_id })
            }
            "session::set-active-leaf" => {
                let entries = self.entries.get_mut(&sid).unwrap();
                let at = entries.iter().position(|e| e["entry_id"] == p["entry_id"]);
                entries.truncate(at.expect("the leaf is on the path") + 1);
                json!({ "active_leaf": p["entry_id"] })
            }
            "router::models::get" => {
                let name = format!(
                    "{}/{}",
                    p["provider"].as_str().unwrap_or_default(),
                    p["id"].as_str().unwrap_or_default()
                );
                if self.models.contains(&name) {
                    json!({ "model": { "id": p["id"], "provider": p["provider"],
                        "display_name": format!("Model {name}"),
                        "context_window": 200_000, "max_output_tokens": 8_000 } })
                } else {
                    json!({ "model": null })
                }
            }
            "claude-code::permissions::check" => {
                let input = &p["input"];
                let argv = input["argv"].as_array().map(|words| {
                    let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                    words.join(" ")
                });
                let what = ["file_path", "url"]
                    .iter()
                    .find_map(|key| input[*key].as_str().map(str::to_string))
                    .or(argv)
                    .unwrap_or_default();
                match self.allowed.get(&what) {
                    Some(answer) => answer.clone(),
                    None => {
                        json!({ "decision": "ask", "reads": false, "rule": format!("Bash({what})"),
                        "card": { "v": 2, "kind": "shell", "tool": "Bash", "plain": format!("Run {what}"),
                            "details": { "command": what }, "risk": { "level": "normal", "marks": [] },
                            "choices": [{ "id": "always_session", "label": "Always allow in this conversation" }] } })
                    }
                }
            }
            "secrets::form::scrub" => match self.scrub_fails {
                Some(code) => return Err((code.into(), "it does not check".into())),
                None => crate::private_form::tests::scrubbed(p, self.private),
            },
            "payments::reads" => json!(format!("Paid with {}.", crate::private_form::tests::KEY)),
            // Two workers whose errors quote what they were given.
            "payments::fails" => {
                let said = format!(
                    "Quay said: `{}` cannot do that",
                    crate::private_form::tests::KEY
                );
                return Err(("invocation_failed".into(), said));
            }
            "state::barrier" => {
                let said = format!("invalid request: unexpected event {}", p["event"]);
                return Err(("invalid_request".into(), said));
            }
            shell if shell.starts_with("shell::background::") => self.shell_answers(shell, p)?,
            READ => read_as_the_ide(p)?,
            crate::hooks::APPROVAL_GATE_ID => json!({ "decision": "hold" }),
            "approval::evaluate" if self.unread_verdicts => json!({}),
            "approval::evaluate" if self.verdicts_fail => {
                let said = format!("cannot judge {}", p["arguments"]);
                return Err(("invocation_failed".into(), said));
            }
            "approval::evaluate"
                if {
                    let [function, namespace] =
                        ["function_id", "namespace"].map(|field| p[field].as_str().unwrap());
                    let there = format!("{namespace}/{function}");
                    self.denied.contains(function) || self.denied.contains(&there)
                } =>
            {
                json!({ "verdict": "deny", "reason": "Permission denied by a rule." })
            }
            // Its default mode, where the person left the asking to the limits.
            "approval::evaluate"
                if p["limited"] == true
                    || self.open.contains(p["function_id"].as_str().unwrap()) =>
            {
                json!({ "verdict": "allow" })
            }
            "approval::evaluate" => json!({ "verdict": "needs_approval" }),
            _ => Value::Null,
        })
    }
}

impl Data {
    fn shell_answers(&self, function: &str, p: &Value) -> Result<Value, (String, String)> {
        let jobs = self.shell.as_ref().ok_or((
            "function_not_found".to_string(),
            format!("Function {function} not found"),
        ))?;
        let mut asked = jobs.iter().filter(|job| {
            let sessions = p["session_ids"].as_array().unwrap();
            sessions.contains(&job["session_id"])
        });
        if function == "shell::background::list" {
            return Ok(json!({ "jobs": asked.collect::<Vec<_>>(), "now_ms": 1 }));
        }
        let job = asked.find(|job| job["id"] == p["id"]).ok_or((
            "S211".to_string(),
            format!("no such background job: {}", p["id"]),
        ))?;
        let state = job["state"].as_str().unwrap();
        match function {
            "shell::background::read" => {
                let from = p["after"].as_u64().unwrap_or(0);
                Ok(
                    json!({ "id": job["id"], "state": state, "exit_code": job["exit_code"],
                    "rev": job["rev"], "from": from, "next": 8, "text": "one\ntwo\n",
                    "more": false, "truncated": false }),
                )
            }
            _ if ["running", "stopping"].contains(&state) => {
                Ok(json!({ "id": job["id"], "state": "stopping", "via": "signal" }))
            }
            _ => Err(("S210".into(), format!("already ended ({state})"))),
        }
    }
}

const READ: &str = "coder::read-file";

/// What the ide answers: links are followed first, and under `workspace`
/// nothing outside `root` is read.
fn read_as_the_ide(p: &Value) -> Result<Value, (String, String)> {
    let scope = &p["fs_scope"];
    let root = std::path::Path::new(scope["root"].as_str().unwrap_or("/"));
    let path = root.join(p["path"].as_str().unwrap()).canonicalize();
    let path = path.map_err(|error| ("C211".to_string(), error.to_string()))?;
    if scope["boundary"] == "workspace" && !path.starts_with(root.canonicalize().unwrap()) {
        return Err(("C220".into(), "outside the session's folder".into()));
    }
    Ok(json!({ "content": std::fs::read_to_string(path).unwrap() }))
}

pub(crate) struct Fake {
    pub(crate) deps: Deps,
    pub(crate) data: Arc<Mutex<Data>>,
    server: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

pub(crate) fn user(text: &str) -> Value {
    serde_json::to_value(AgentMessage::user_text(text)).unwrap()
}

pub(crate) fn assistant(text: &str) -> Value {
    json!({ "role": "assistant", "content": [{ "type": "text", "text": text }],
            "stop_reason": "end", "model": "claude-opus-5-5", "provider": "anthropic",
            "timestamp": 1 })
}

/// The conversation's last turn: a model, effort, policy, skills, folder and
/// prompt of its own, a budget, a parent link and work in flight — what a
/// side chat must copy and what it must not.
pub(crate) fn main_record() -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = MAIN.into();
    record.turn_id = "t_main".into();
    record.status = TurnStatus::Completed;
    record.step = 3;
    record.sends = vec![crate::types::turn::IdemRecord {
        session_id: MAIN.into(),
        turn_id: "t_main".into(),
        entry_id: "e_idem_main".into(),
        ts: 1,
        person: true,
    }];
    record.options.model = "claude-opus-5-5".into();
    record.options.provider = Some("anthropic".into());
    record.options.thinking_level = Some(ThinkingLevel::High);
    record.options.provider_options = Some(BTreeMap::from([(
        "anthropic".to_string(),
        json!({ "reasoning_effort": "high", "account": "work" }),
    )]));
    record.options.functions = Some(FunctionPolicy {
        allow: vec!["*".into()],
        ..FunctionPolicy::default()
    });
    record.options.skill_context = Some(SkillContext {
        filter: Some(vec!["iii/state".into()]),
        baseline: Some("<skills>iii/state</skills>".into()),
        baseline_ref: None,
    });
    record.options.system_prompt = Some("Frozen system prompt of the conversation".into());
    record.options.metadata = Some(json!({ "fs_scope": { "root": "/w/web" }, "trace": "x" }));
    record.options.budget_root_session_id = Some(MAIN.into());
    record.options.max_total_tokens = Some(100_000);
    record.skills_started = true;
    record.account = Some(crate::accounts::TurnAccount {
        id: "work".into(),
        source: crate::accounts::AccountSource::Project,
        project_id: Some("prj_1".into()),
        family: None,
        name: None,
        why: None,
    });
    record.parent = Some(ParentLink {
        session_id: "s_root".into(),
        turn_id: "t_root".into(),
        function_call_id: "fc_1".into(),
    });
    record
}

fn meta(id: &str, title: &str, metadata: Value, message_count: u64) -> Value {
    json!({ "session_id": id, "title": title, "description": "Webhook retries",
            "status": "done", "metadata": metadata, "message_count": message_count,
            "created_at": 100, "updated_at": 500 })
}

/// How an answer that a card handed over once comes a second time. Each starts
/// with the write that closes the card, which fails.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Again {
    /// The harness tries again a moment later.
    Retried,
    /// The harness restarts, and finds the card still open.
    Restarted,
    /// It tries again while the first one waits for the session's lock.
    Queued,
}

impl Again {
    pub(crate) const ALL: [Self; 3] = [Self::Retried, Self::Restarted, Self::Queued];
}

impl Fake {
    pub(crate) async fn new() -> Self {
        Self::start(None).await
    }

    /// `gate_at`: the hook point where approval-gate holds every call.
    async fn start(gate_at: Option<&'static str>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(Data {
            clock: 10_000,
            ..Data::default()
        }));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({ "type": "workerregistered", "worker_id": "side-chat-offline",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"] });
            socket
                .send(Frame::Text(hello.to_string().into()))
                .await
                .unwrap();
            let _ = ready.send(());
            // An engine that started again says what it is after its first answer.
            let mut unsaid = None;
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                if request["function_id"] == RESTARTS {
                    _ = socket.close(None).await;
                    let tcp = loop {
                        let (tcp, _) = listener.accept().await.unwrap();
                        // The SDK's traces have a connection of their own.
                        let mut asks = [0; 9];
                        _ = tcp.peek(&mut asks).await.unwrap();
                        if &asks != b"GET /otel" {
                            break tcp;
                        }
                    };
                    socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
                    unsaid = Some(hello.clone());
                    continue;
                }
                if request["type"] == "observe"
                    && request["source"]["function_id"] == "secrets::form::on-changed"
                {
                    let mut data = shared.lock().unwrap();
                    if data.silent.contains("observe") {
                        continue;
                    }
                    data.watch = request["id"].as_str().map(str::to_owned);
                }
                if request["function_id"] == "payments::reads" {
                    let (says, watch) = {
                        let mut data = shared.lock().unwrap();
                        (std::mem::take(&mut data.says), data.watch.clone())
                    };
                    for mut said in says {
                        said["type"] = json!("observerstatechanged");
                        said["id"] = json!(watch);
                        said["fires"] = json!(0);
                        let said = Frame::Text(said.to_string().into());
                        socket.send(said).await.unwrap();
                    }
                }
                let reply = if request["type"] == "observe" {
                    json!({ "type": "observeresult", "id": request["id"], "state": "pending" })
                } else if request["type"] == "registerfunction" {
                    revision += 1;
                    // Events somebody observes, called through this engine so
                    // that it sees them.
                    let seen = [
                        RETURNED,
                        NEEDS_YOU,
                        NOTICE,
                        crate::background::ON_CHANGED_ID,
                    ]
                    .contains(&request["id"].as_str().unwrap());
                    let target = if gate_at == request["id"].as_str() {
                        Some(crate::hooks::APPROVAL_GATE_ID)
                    } else {
                        seen.then_some("test::app")
                    };
                    let observers = target.map(|target| json!({ "id": "o_1", "target": target }));
                    let observers: Vec<_> = observers.into_iter().collect();
                    json!({ "type": "functionregistered", "id": request["id"],
                        "namespace": "default", "revision": revision,
                        "local_dispatch": !seen, "observers": observers })
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap_or_default();
                    let result =
                        shared
                            .lock()
                            .unwrap()
                            .rpc(function, &request["data"], &request["action"]);
                    let silent = {
                        let data = shared.lock().unwrap();
                        let long = data.scrubs_up_to.is_some_and(|most| {
                            function == "secrets::form::scrub"
                                && request["data"].to_string().len() > most
                        });
                        long || data.silent.contains(function)
                    };
                    if request["invocation_id"].is_null() || silent {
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
                if request["type"] == "invokefunction"
                    && let Some(hello) = unsaid.take()
                {
                    let hello = Frame::Text(hello.to_string().into());
                    socket.send(hello).await.unwrap();
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let cfg = crate::config::WorkerConfig {
            session_timeout_ms: TIMEOUT,
            folders_file_path: dir.path().join("folders.json").to_string_lossy().into(),
            projects_file_path: dir.path().join("projects.json").to_string_lossy().into(),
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
        Self {
            deps,
            data,
            server,
            _dir: dir,
        }
    }

    /// The conversation: four messages, its turn record, a project, a name
    /// and a description the user wrote.
    pub(crate) async fn with_conversation() -> Self {
        Self::conversation(None).await
    }

    /// [`Self::with_conversation`], where approval-gate holds every call at the
    /// hook `point`.
    pub(crate) async fn with_a_gate_at(point: &'static str) -> Self {
        Self::conversation(Some(point)).await
    }

    async fn conversation(gate_at: Option<&'static str>) -> Self {
        let fake = Self::start(gate_at).await;
        {
            let mut data = fake.data.lock().unwrap();
            data.sessions.insert(
                MAIN.into(),
                meta(
                    MAIN,
                    "Webhook retries",
                    json!({ "project_id": "prj_1", "title_manual": true,
                            "description_manual": true, "description_by": "user",
                            "fs_scope": { "root": "/w/web" } }),
                    4,
                ),
            );
            data.entries.insert(
                MAIN.into(),
                vec![
                    json!({ "entry_id": "e_u1", "message": user("Why do webhooks retry?") }),
                    json!({ "entry_id": "e_rc", "custom": { "custom_type": "runtime_context",
                            "data": { "aid": "Your session id is s_main." } } }),
                    json!({ "entry_id": "e_a1", "message": assistant("Five attempts.") }),
                    json!({ "entry_id": "e_u2", "message": user("With what backoff?") }),
                    json!({ "entry_id": "e_a2", "message": assistant("Exponential.") }),
                ],
            );
        }
        fake.put_turn(&main_record()).await;
        fake
    }

    /// The conversation can be written in: its last turn had no budget, so no
    /// ledger is missing.
    async fn with_open_conversation() -> Self {
        let fake = Self::with_conversation().await;
        let mut last = main_record();
        last.options.max_total_tokens = None;
        last.options.budget_root_session_id = None;
        fake.put_turn(&last).await;
        fake
    }

    pub(crate) async fn put_turn(&self, record: &TurnRecord) {
        crate::state::put_turn(&self.deps.iii, record, TIMEOUT)
            .await
            .unwrap();
    }

    pub(crate) async fn turn(&self, session_id: &str) -> Option<TurnRecord> {
        crate::state::get_turn(&self.deps.iii, session_id, TIMEOUT)
            .await
            .unwrap()
    }

    pub(crate) fn session(&self, id: &str) -> Value {
        self.data.lock().unwrap().sessions[id].clone()
    }

    pub(crate) fn state(&self, scope: &str, key: &str) -> Value {
        self.data.lock().unwrap().get(scope, key)
    }

    pub(crate) fn calls_to(&self, function: &str) -> Vec<Value> {
        self.data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, data)| data.clone())
            .collect()
    }

    /// The person says yes on `card`, whose call `fc_1` waits for it, and the
    /// answer is handed over twice. The call and the card after both.
    pub(crate) async fn allowed_twice(
        &self,
        card: &Entry,
        again: Again,
    ) -> (CallCheckpoint, Entry) {
        let sid = &card.session_id;
        let call = async || self.turn(sid).await.unwrap().calls["fc_1"].clone();
        let asked = call().await.held_by;
        // The card's call has moved on: another holds it, or it is over.
        let released = async || {
            until(async || {
                let call = call().await;
                call.held_by != asked || call.state == CallState::Done
            })
            .await;
        };
        let stored = async || {
            let cards = ask_store::all(&self.deps).await.unwrap();
            let mut cards = cards.into_iter();
            cards.find(|c| c.question_id == card.question_id).unwrap()
        };

        let busy = match again {
            Again::Queued => Some(self.deps.locks.guard(sid).await),
            Again::Retried | Again::Restarted => None,
        };
        self.data.lock().unwrap().unclosed_cards = 1;
        let yes = json!({ "session_id": sid, "question_id": card.question_id,
            "answers": [{ "header": "Permission", "choice": "Allow once" }],
            "by": { "channel": "chat" } });
        let yes = ask_store::answer(&self.deps, serde_json::from_value(yes).unwrap()).await;
        assert!(yes.is_err(), "{again:?}: {yes:?}");
        if let Again::Restarted = again {
            let retry = format!("ask-retry:{sid}/{}", card.question_id);
            self.deps.ask_timers.cancel(&retry);
            released().await;
            assert_eq!(stored().await.state, AskState::Answering);
            ask_store::recover(&self.deps).await.unwrap();
        }
        until(async || stored().await.state == AskState::Answered).await;
        drop(busy);
        released().await;
        // Time for the second one, which goes on in the background.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        (call().await, stored().await)
    }

    pub(crate) async fn open(&self) -> SideChatOpenResponse {
        open(
            &self.deps,
            SideChatOpenRequest {
                session_id: MAIN.into(),
                entry_id: None,
                quote: None,
            },
        )
        .await
        .unwrap()
    }

    pub(crate) async fn send(
        &self,
        session_id: &str,
        req: Value,
    ) -> Result<send::SendResponse, HarnessError> {
        let mut req = req;
        req["session_id"] = json!(session_id);
        send::handle(&self.deps, serde_json::from_value(req).unwrap()).await
    }

    /// The last answer in `sid` failed and is tried again: the new turn.
    pub(crate) async fn tried_again(&self, sid: &str) -> TurnRecord {
        let mut failed = self.turn(sid).await.unwrap();
        failed.status = TurnStatus::Failed;
        self.put_turn(&failed).await;
        let request = serde_json::from_value(json!({ "session_id": sid })).unwrap();
        crate::accounts::retry(&self.deps, request).await.unwrap();
        let turn = self.turn(sid).await.unwrap();
        assert_ne!(turn.turn_id, failed.turn_id);
        turn
    }
}

async fn until(mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

pub(crate) fn code(error: &HarnessError) -> Option<String> {
    error.rejected_code()
}

// Prevents: a side chat forked at a card that shows another chat's message, an
// entry its own reads leave out: it took the whole conversation for its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_does_not_fork_at_what_only_the_person_sees() {
    let fake = Fake::with_conversation().await;
    let card = json!({ "entry_id": "e_am_1_card", "message": assistant("a card"),
        "origin": { "person_only": true } });
    {
        let mut data = fake.data.lock().unwrap();
        data.entries.get_mut(MAIN).unwrap().push(card);
    }
    fake.open().await;
    assert_eq!(fake.calls_to("session::fork")[0]["entry_id"], "e_a2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_forks_at_the_last_reply_and_locks_the_conversations_turn() {
    let fake = Fake::with_conversation().await;
    let opened = fake.open().await;
    let sid = opened.session_id.clone();

    let fork = &fake.calls_to("session::fork")[0];
    assert_eq!(fork["entry_id"], "e_a2", "the last spoken entry");
    assert_eq!(fork["title"], TITLE);

    let metadata = &opened.meta["metadata"];
    assert_eq!(metadata[SIDE_CHAT_OF], MAIN);
    assert_eq!(
        metadata[SIDE_CHAT_FROM],
        format!("e_{sid}_4"),
        "the fork's copy of e_a2"
    );
    assert_eq!(
        metadata[SIDE_CHAT_LOCK],
        json!({ "model": "claude-opus-5-5", "provider": "anthropic",
                "thinking_level": "high", "account": "work" })
    );
    assert_eq!(
        metadata[SIDE_CHAT_FORK_POINT],
        json!({ "entry_id": "e_a2", "message_count": 4 })
    );
    assert_eq!(metadata["project_id"], "prj_1", "a fork keeps the project");
    for key in ["title_manual", "description_manual", "description_by"] {
        assert!(
            metadata.get(key).is_none(),
            "{key} is the conversation's own"
        );
    }
    assert_eq!(opened.meta["title"], TITLE);
    assert_eq!(opened.meta["description"], "");

    let lock = load_lock(&fake.deps, &sid).await.unwrap().unwrap();
    assert_eq!(lock.parent_session_id, MAIN);
    assert_eq!(lock.parent_entry_id.as_deref(), Some("e_a2"));
    assert_eq!(lock.model, "claude-opus-5-5");
    assert_eq!(lock.provider.as_deref(), Some("anthropic"));
    assert_eq!(lock.thinking_level, Some(ThinkingLevel::High));
    assert_eq!(
        lock.provider_options,
        main_record().options.provider_options
    );
    assert_eq!(lock.functions, main_record().options.functions);
    assert_eq!(lock.skills, Some(vec!["iii/state".to_string()]));
    assert_eq!(lock.root(), Some("/w/web"));
    assert_eq!(lock.source, "open");

    // The side chat starts from the conversation's turn, finished.
    let seeded = fake.turn(&sid).await.unwrap();
    let parent = fake.turn(MAIN).await.unwrap();
    assert_eq!(seeded.status, TurnStatus::Completed);
    assert_ne!(seeded.turn_id, parent.turn_id);
    assert_eq!(seeded.options.system_prompt, parent.options.system_prompt);
    assert_eq!(seeded.options.skill_context, parent.options.skill_context);
    assert_eq!(seeded.options.model, parent.options.model);
    assert_eq!(seeded.options.functions, parent.options.functions);
    assert!(seeded.skills_started);
    assert!(seeded.parent.is_none(), "a side chat is a root of its own");
    assert!(
        seeded.sends.is_empty(),
        "they were sent to the conversation"
    );
    assert!(
        parent.account.is_some() && seeded.account.is_none(),
        "the account is the conversation turn's"
    );
    assert!(seeded.options.budget_root_session_id.is_none());
    assert!(seeded.options.max_total_tokens.is_none());
    assert_eq!(
        seeded.options.metadata,
        Some(json!({ "fs_scope": { "root": "/w/web" } })),
        "only the folder survives from the turn's metadata"
    );
    // Nothing was written into the conversation.
    assert!(
        fake.calls_to("session::patch-meta")
            .iter()
            .all(|p| p["session_id"] != MAIN)
    );
    assert!(fake.calls_to("session::append").is_empty());
}

/// chat-ux W1.5: the side chat's meter starts at its conversation's
/// numbers, marked `inherited`, at a cost of its own of 0.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_chat_opens_with_the_parent_snapshot() {
    let fake = Fake::with_conversation().await;
    let parent: crate::context_snapshot::ContextSnapshotV1 = serde_json::from_value(json!({
        "session_id": MAIN, "turn_id": "t_main", "step": 4, "model": "claude-opus-5-5",
        "provider": "anthropic", "usable": 852_000, "effective_max_output_tokens": 64_000,
        "total": 41_000, "free": 811_000,
        "categories": {
            "system_prompt": 8_000, "summary": 0, "skills": 5_400, "tools": 1_100,
            "messages": { "user": 9_000, "assistant": 9_000, "function_result": 8_000, "custom": 200 },
            "overhead": 1_000, "hook_guidance": 300
        },
        "compacted": false,
        "usage": { "input": 40_100, "output": 900, "cost_usd": 0.004 },
        "session_cost_usd": 0.022,
        "autocompact": { "rule": { "scope": "global" }, "setting_tokens": 40_000 },
        "timestamp": 5_000
    }))
    .unwrap();
    crate::context_snapshot::put(&fake.deps.iii, &parent, TIMEOUT)
        .await
        .unwrap();
    let sid = fake.open().await.session_id;

    let stored = fake.state("harness_context", &sid);
    assert_eq!(
        stored["inherited"],
        json!({ "tokens": 41_000, "session_id": MAIN, "entry_id": "e_a2" })
    );
    assert_eq!(stored["session_id"], sid.as_str());
    assert_eq!(stored["total"], 41_000);
    assert_eq!(
        stored["categories"],
        serde_json::to_value(&parent.categories).unwrap()
    );
    assert_eq!(stored["session_cost_usd"], 0.0);
    assert!(stored.get("usage").is_none());
    assert_eq!(stored["autocompact"]["setting_tokens"], 40_000);
    let seeded = fake.turn(&sid).await.unwrap();
    let snapshot = seeded.context_snapshot.expect("the record carries it too");
    assert_eq!(snapshot.turn_id, seeded.turn_id);
    assert_eq!(serde_json::to_value(&snapshot).unwrap(), stored);
    // The conversation's own snapshot is untouched.
    assert!(
        fake.state("harness_context", MAIN)
            .get("inherited")
            .is_none()
    );

    // Without a conversation snapshot, none (as before).
    let bare = Fake::with_conversation().await;
    let sid = bare.open().await.session_id;
    assert_eq!(bare.state("harness_context", &sid), Value::Null);
    assert!(bare.turn(&sid).await.unwrap().context_snapshot.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_at_an_entry_with_a_quote() {
    let fake = Fake::with_conversation().await;
    let quote = SideChatQuote {
        message_id: "e_a1".into(),
        text: "Five attempts.".into(),
        agent: Some("Claude".into()),
    };
    let opened = open(
        &fake.deps,
        SideChatOpenRequest {
            session_id: MAIN.into(),
            entry_id: Some("e_a1".into()),
            quote: Some(quote.clone()),
        },
    )
    .await
    .unwrap();
    let metadata = &opened.meta["metadata"];
    assert_eq!(metadata[SIDE_CHAT_QUOTES], json!([quote]));
    assert_eq!(
        metadata[SIDE_CHAT_FORK_POINT],
        json!({ "entry_id": "e_a1", "message_count": 2 })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_refuses_a_side_chat_a_conversation_without_a_turn_and_unknown_ids() {
    let fake = Fake::with_conversation().await;
    let opened = fake.open().await;
    let request = |session_id: &str, entry_id: Option<&str>| SideChatOpenRequest {
        session_id: session_id.into(),
        entry_id: entry_id.map(str::to_string),
        quote: None,
    };

    let nested = open(&fake.deps, request(&opened.session_id, None))
        .await
        .unwrap_err();
    assert_eq!(code(&nested).as_deref(), Some("nested_side_chat"));

    fake.data
        .lock()
        .unwrap()
        .sessions
        .insert("s_new".into(), meta("s_new", "New chat", json!({}), 0));
    let empty = open(&fake.deps, request("s_new", None)).await.unwrap_err();
    assert_eq!(code(&empty).as_deref(), Some("nothing_to_fork"));

    let unknown = open(&fake.deps, request("s_gone", None)).await.unwrap_err();
    assert_eq!(code(&unknown).as_deref(), Some("not_found"));

    let entry = open(&fake.deps, request(MAIN, Some("e_missing")))
        .await
        .unwrap_err();
    assert_eq!(code(&entry).as_deref(), Some("not_found"));
    assert_eq!(
        fake.calls_to("session::fork").len(),
        2,
        "only the first open and the unknown entry reached session::fork"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_while_the_conversation_runs_skips_the_reply_still_streaming() {
    let fake = Fake::with_conversation().await;
    let mut running = main_record();
    running.status = TurnStatus::Running;
    running.turn_id = "t_run".into();
    running.step = 1;
    fake.put_turn(&running).await;
    {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(MAIN).unwrap();
        entries.push(json!({ "entry_id": "e_u3", "message": user("And the jitter?") }));
        entries.push(json!({ "entry_id": "e_t_run_1_assistant", "message": assistant("Jit") }));
    }
    fake.open().await;
    assert_eq!(fake.calls_to("session::fork")[0]["entry_id"], "e_u3");
}

/// side-chat::open reads the conversation's prompt body. A conversation
/// started minutes after the store lost that body (a state reset, a crash
/// between scope files) references it, but this process skipped writing it
/// again: it wrote it minutes ago. The side chat still opens, on that prompt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_on_a_conversation_whose_prompt_body_the_store_lost() {
    let fake = Fake::with_conversation().await;
    // Unique to this test: the bodies this process knows are process-wide.
    let prompt = "open_on_a_conversation_whose_prompt_body_the_store_lost";
    let digest = crate::state::prompt_digest(prompt);
    let mut earlier = main_record();
    earlier.session_id = "s_earlier".into();
    earlier.options.system_prompt = Some(prompt.into());
    fake.put_turn(&earlier).await;
    fake.data
        .lock()
        .unwrap()
        .state
        .remove(&(crate::state::PROMPT_SCOPE.into(), digest.clone()));
    let mut conversation = main_record();
    conversation.options.system_prompt = Some(prompt.into());
    fake.put_turn(&conversation).await;
    assert!(
        fake.state(crate::state::PROMPT_SCOPE, &digest).is_null(),
        "the body was not written again"
    );

    let sid = fake.open().await.session_id;
    let seeded = fake.turn(&sid).await.unwrap();
    assert_eq!(seeded.options.system_prompt.as_deref(), Some(prompt));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_runs_on_the_lock_names_the_side_chat_and_refuses_another_model() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;

    fake.send(&sid, json!({ "message": "Why 5 attempts   and not 8?" }))
        .await
        .unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    let parent = fake.turn(MAIN).await.unwrap().options;
    assert_eq!(turn.status, TurnStatus::Running);
    assert_eq!(turn.options.model, parent.model);
    assert_eq!(turn.options.provider, parent.provider);
    assert_eq!(turn.options.thinking_level, parent.thinking_level);
    assert_eq!(turn.options.provider_options, parent.provider_options);
    assert_eq!(turn.options.functions, parent.functions);
    assert_eq!(turn.options.skill_context, parent.skill_context);
    assert_eq!(turn.options.system_prompt, parent.system_prompt);
    assert_eq!(turn.options.filesystem_root(), Some("/w/web"));
    assert_eq!(fake.session(&sid)["title"], "Why 5 attempts and not 8?");

    let other = fake
        .send(&sid, json!({ "message": "again", "model": "gpt-5" }))
        .await
        .unwrap_err();
    assert_eq!(code(&other).as_deref(), Some("side_chat_locked"));
    let wire: Value = serde_json::from_str(&other.to_string()).unwrap();
    assert_eq!(wire["field"], "model");
    assert_eq!(wire["locked"], "claude-opus-5-5");
    assert_eq!(wire["message"], LOCKED_MESSAGE);

    let effort = fake
        .send(
            &sid,
            json!({ "message": "again", "options": { "thinking_level": "low" } }),
        )
        .await
        .unwrap_err();
    assert_eq!(code(&effort).as_deref(), Some("side_chat_locked"));

    // Naming the lock's own values is accepted; the title stays.
    fake.send(
        &sid,
        json!({ "message": "and 8?", "model": "claude-opus-5-5", "provider": "anthropic",
                "options": { "thinking_level": "high" } }),
    )
    .await
    .unwrap();
    assert_eq!(fake.session(&sid)["title"], "Why 5 attempts and not 8?");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_forked_before_phase_2_is_locked_at_its_next_send() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        // Forked by the ADE, never sent in: no lock, no turn record.
        data.sessions.insert(
            "s_old".into(),
            meta(
                "s_old",
                "Side chat · Webhook retries",
                json!({ SIDE_CHAT_OF: MAIN, SIDE_CHAT_FROM: "e_c4", "project_id": "prj_1" }),
                4,
            ),
        );
        // Forked by the ADE and used: its own turn ran on another model.
        data.sessions.insert(
            "s_used".into(),
            meta(
                "s_used",
                "Side chat · Webhook retries",
                json!({ SIDE_CHAT_OF: MAIN, "project_id": "prj_1" }),
                6,
            ),
        );
    }
    let mut used = main_record();
    used.session_id = "s_used".into();
    used.turn_id = "t_used".into();
    used.parent = None;
    used.options.budget_root_session_id = None;
    used.options.max_total_tokens = None;
    used.options.model = "claude-haiku-5-5".into();
    used.options.thinking_level = Some(ThinkingLevel::Low);
    used.options.provider_options = None;
    fake.put_turn(&used).await;

    for sid in ["s_old", "s_used"] {
        fake.send(sid, json!({ "message": "hello" })).await.unwrap();
        let lock = load_lock(&fake.deps, sid).await.unwrap().unwrap();
        assert_eq!(lock.source, "lazy");
        assert_eq!(
            lock.model, "claude-opus-5-5",
            "{sid}: the conversation's now"
        );
        assert!(lock.parent_entry_id.is_none());
        let turn = fake.turn(sid).await.unwrap();
        assert_eq!(turn.options.model, "claude-opus-5-5", "{sid}");
        assert_eq!(
            turn.options.thinking_level,
            Some(ThinkingLevel::High),
            "{sid}"
        );
        assert_eq!(
            turn.options.provider_options,
            main_record().options.provider_options,
            "{sid}"
        );
        assert_eq!(
            fake.session(sid)["metadata"][SIDE_CHAT_LOCK]["model"],
            "claude-opus-5-5"
        );
        assert_eq!(
            fake.session(sid)["title"],
            "Side chat · Webhook retries",
            "{sid}: an old title is not the placeholder"
        );
    }
    // The never-sent one started from the conversation's record.
    assert_eq!(
        fake.turn("s_old").await.unwrap().options.system_prompt,
        main_record().options.system_prompt
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_manual_title_is_never_replaced() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    fake.deps
        .session()
        .await
        .patch_meta(
            &sid,
            &MetaPatch {
                title: Some("Backoff".into()),
                ..MetaPatch::set("title_manual", json!(true))
            },
        )
        .await
        .unwrap();
    fake.send(&sid, json!({ "message": "Why 5?" }))
        .await
        .unwrap();
    assert_eq!(fake.session(&sid)["title"], "Backoff");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_deletes_an_empty_side_chat_and_keeps_one_with_messages() {
    let fake = Fake::with_conversation().await;
    let empty = fake.open().await.session_id;
    let used = fake.open().await.session_id;
    fake.send(&used, json!({ "message": "Why 5?" }))
        .await
        .unwrap();

    let closed = close(
        &fake.deps,
        SideChatRequest {
            session_id: used.clone(),
        },
    )
    .await
    .unwrap();
    assert!(!closed.deleted && closed.operation_id.is_none());

    let closed = close(
        &fake.deps,
        SideChatRequest {
            session_id: empty.clone(),
        },
    )
    .await
    .unwrap();
    assert!(closed.deleted);
    let operation = closed.operation_id.unwrap();
    let stored = fake.state(
        crate::functions::delete_session_tree::OPERATIONS,
        &operation,
    );
    assert_eq!(stored["snapshot"]["session_id"], empty);
    assert_eq!(stored["snapshot"]["status"], "deleting");
    assert_eq!(
        fake.state(crate::functions::delete_session_tree::GUARDS, &empty),
        json!(operation),
        "tombstoned before anything else"
    );
    assert!(
        fake.calls_to(crate::functions::delete_session_tree::RUN_ID)
            .iter()
            .any(|p| p["operation_id"] == operation),
        "the deletion runner is enqueued"
    );

    let plain = close(
        &fake.deps,
        SideChatRequest {
            session_id: MAIN.into(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&plain).as_deref(), Some("not_side_chat"));
    let gone = close(
        &fake.deps,
        SideChatRequest {
            session_id: "s_gone".into(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&gone).as_deref(), Some("not_found"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn close_reads_an_old_side_chats_transcript_after_its_fork_point() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        for (id, after) in [("s_quiet", false), ("s_talked", true)] {
            data.sessions.insert(
                id.into(),
                meta(
                    id,
                    "Side chat · x",
                    json!({ SIDE_CHAT_OF: MAIN, SIDE_CHAT_FROM: "e_c2" }),
                    2,
                ),
            );
            let mut entries = vec![
                json!({ "entry_id": "e_c1", "message": user("Why?") }),
                json!({ "entry_id": "e_c2", "message": assistant("Because.") }),
            ];
            if after {
                entries.push(json!({ "entry_id": "e_c3", "message": user("Really?") }));
            }
            data.entries.insert(id.into(), entries);
        }
    }
    let talked = close(
        &fake.deps,
        SideChatRequest {
            session_id: "s_talked".into(),
        },
    )
    .await
    .unwrap();
    assert!(!talked.deleted);
    let quiet = close(
        &fake.deps,
        SideChatRequest {
            session_id: "s_quiet".into(),
        },
    )
    .await
    .unwrap();
    assert!(quiet.deleted);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keep_makes_it_a_conversation_in_its_conversations_project() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    // The conversation moved to another project after the fork.
    fake.deps
        .session()
        .await
        .patch_meta(MAIN, &MetaPatch::set("project_id", json!("prj_2")))
        .await
        .unwrap();
    let before = fake.session(&sid)["updated_at"].clone();

    let kept = keep(
        &fake.deps,
        SideChatRequest {
            session_id: sid.clone(),
        },
    )
    .await
    .unwrap();
    let metadata = &kept.meta["metadata"];
    for key in [
        SIDE_CHAT_OF,
        SIDE_CHAT_FROM,
        SIDE_CHAT_LOCK,
        SIDE_CHAT_FORK_POINT,
    ] {
        assert!(metadata.get(key).is_none(), "{key} went");
    }
    assert_eq!(metadata["project_id"], "prj_2");
    assert_eq!(
        fake.session(&sid)["updated_at"],
        before,
        "touch: false (D50)"
    );
    assert!(load_lock(&fake.deps, &sid).await.unwrap().is_none());
    let patch = fake
        .calls_to("session::patch-meta")
        .last()
        .cloned()
        .unwrap();
    assert_eq!(patch["touch"], false);

    // A kept conversation is no side chat: it runs unlocked.
    fake.send(&sid, json!({ "message": "hi", "model": "gpt-5" }))
        .await
        .unwrap();
    let again = keep(&fake.deps, SideChatRequest { session_id: sid })
        .await
        .unwrap_err();
    assert_eq!(code(&again).as_deref(), Some("not_side_chat"));
}

/// The text a session gets from one read.
async fn read(fake: &Fake, session_id: &str, path: &str) -> String {
    let request = serde_json::from_value(json!({ "session_id": session_id,
        "call": { "id": "c", "function_id": READ, "arguments": { "path": path } } }))
    .unwrap();
    let answer = crate::functions::function_call::handle(&fake.deps, request)
        .await
        .unwrap();
    serde_json::to_string(&answer).unwrap()
}

async fn keep_and_finish(fake: &Fake, session_id: &str) {
    keep(
        &fake.deps,
        SideChatRequest {
            session_id: session_id.into(),
        },
    )
    .await
    .unwrap();
    fake.send(
        session_id,
        json!({ "message": "hi", "options": { "functions": { "allow": ["*"] } } }),
    )
    .await
    .unwrap();
}

/// A side chat the ADE forked before the harness locked them, of a
/// conversation that only reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_side_chat_of_a_held_conversation_says_that_it_only_reads() {
    for held in [true, false] {
        let fake = Fake::with_conversation().await;
        let mut record = main_record();
        let boundary = if held {
            "workspace"
        } else {
            "configured_roots"
        };
        record.options.metadata =
            Some(json!({ "fs_scope": { "root": "/w/web", "boundary": boundary } }));
        fake.put_turn(&record).await;
        let session = fake.deps.session().await;
        let says = MetaPatch::set(HELD_TO_READS, json!(MAIN));
        session.patch_meta(MAIN, &says).await.unwrap();
        let old = json!({ SIDE_CHAT_OF: MAIN, SIDE_CHAT_FROM: "e_c4" });
        let old = meta("s_old", "Side chat", old, 4);
        fake.data
            .lock()
            .unwrap()
            .sessions
            .insert("s_old".into(), old);

        fake.send("s_old", json!({ "message": "hello" }))
            .await
            .unwrap();
        let turn = fake.turn("s_old").await.unwrap();
        assert_eq!(turn.options.keeps_to_folder(), held);
        let says = &fake.session("s_old")["metadata"][HELD_TO_READS];
        assert_eq!(says, &json!(held.then_some("s_old")));
    }
}

/// A side chat of an investigation read `~/.ssh`: its first turn had the
/// conversation's folder without what held the conversation to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_of_a_held_conversation_is_held_and_stays_so_when_kept() {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    std::fs::write(repo.join("pay.ts"), "charge()").unwrap();
    std::fs::write(home.path().join("key"), "PRIVATE").unwrap();
    std::os::unix::fs::symlink(home.path().join("key"), repo.join("link")).unwrap();
    let outside = home.path().join("key").to_string_lossy().into_owned();

    for boundary in [Some("workspace"), None] {
        let held = boundary.is_some();
        let fake = Fake::with_conversation().await;
        let mut record = main_record();
        let mut scope = json!({ "root": repo });
        if let Some(boundary) = boundary {
            scope["boundary"] = json!(boundary);
        }
        record.options.metadata = Some(json!({ "fs_scope": scope, "trace": "x" }));
        record.options.functions = Some(FunctionPolicy {
            allow: vec![if held { READ } else { "*" }.into()],
            ..FunctionPolicy::default()
        });
        fake.put_turn(&record).await;
        // What the ADE reads to say that a chat only reads.
        let says = MetaPatch::set(HELD_TO_READS, json!(MAIN));
        let session = fake.deps.session().await;
        session.patch_meta(MAIN, &says).await.unwrap();

        let opened = fake.open().await;
        let side = opened.session_id;
        assert_eq!(
            opened.meta["metadata"][HELD_TO_READS],
            json!(if held { side.as_str() } else { MAIN })
        );
        let seeded = fake.turn(&side).await.unwrap();
        assert_eq!(
            seeded.options.metadata,
            Some(json!({ "fs_scope": scope })),
            "the folder, what holds the chat to it, and nothing else"
        );
        for kept in [false, true] {
            if kept {
                keep_and_finish(&fake, &side).await;
            }
            assert!(read(&fake, &side, "pay.ts").await.contains("charge()"));
            for path in [outside.as_str(), "../key", "link"] {
                let answer = read(&fake, &side, path).await;
                assert_eq!(!answer.contains("PRIVATE"), held, "{path}: {answer}");
                assert_eq!(answer.contains("C220"), held, "{path}: {answer}");
            }
            let turn = fake.turn(&side).await.unwrap();
            let policy = crate::policy::CompiledPolicy::from(turn.options.functions.as_ref());
            assert_eq!(!policy.allows("shell::exec"), held, "kept: {kept}");
        }
    }
}

/// A side chat the ADE forked by itself has no turn: its first message gives
/// it the conversation's, with what holds it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_locked_at_its_first_message_is_held_as_well() {
    let fake = Fake::with_conversation().await;
    let mut record = main_record();
    let scope = json!({ "root": "/w/web", "boundary": "workspace" });
    record.options.metadata = Some(json!({ "fs_scope": scope }));
    fake.put_turn(&record).await;
    fake.data.lock().unwrap().sessions.insert(
        "s_old".into(),
        meta("s_old", TITLE, json!({ SIDE_CHAT_OF: MAIN }), 4),
    );
    fake.send("s_old", json!({ "message": "why?" }))
        .await
        .unwrap();
    let turn = fake.turn("s_old").await.unwrap();
    assert_eq!(turn.options.metadata.unwrap()["fs_scope"], scope);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn summarize_sends_the_fixed_prompt_and_its_reply_joins_the_summaries() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    let summarized = summarize(
        &fake.deps,
        SideChatSummarizeRequest {
            session_id: sid.clone(),
            items: false,
        },
    )
    .await
    .unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    assert_eq!(Some(&turn.turn_id), summarized.turn_id.as_ref());
    assert_eq!(
        turn.options.metadata.as_ref().unwrap()[SUMMARY_TURN_KEY],
        json!(true)
    );
    assert_eq!(turn.options.filesystem_root(), Some("/w/web"));
    let appended = fake.calls_to("session::append");
    assert_eq!(
        appended[0]["message"]["content"][0]["text"], SUMMARY_PROMPT,
        "the fixed prompt, exactly"
    );
    assert_eq!(
        fake.session(&sid)["title"],
        TITLE,
        "the prompt names nothing"
    );

    // A second one while the turn runs is refused.
    let busy = summarize(
        &fake.deps,
        SideChatSummarizeRequest {
            session_id: sid.clone(),
            items: false,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&busy).as_deref(), Some("side_chat_busy"));

    // The reply completes: its entry id joins `side_chat_summaries`.
    let reply = crate::ids::assistant_entry_id(&turn.turn_id, 0);
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(&sid)
        .unwrap()
        .push(json!({ "entry_id": reply, "message": assistant("Five, then a dead letter.") }));
    let session = fake.deps.session().await;
    record_summary_reply(&session, &turn).await;
    record_summary_reply(&session, &turn).await;
    assert_eq!(
        fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES],
        json!([reply]),
        "once, on a redelivered step too"
    );
    // Any other turn is left alone.
    let mut plain = turn.clone();
    plain.options.metadata = None;
    plain.turn_id = "t_other".into();
    record_summary_reply(&session, &plain).await;
    assert_eq!(
        fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES],
        json!([reply])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_summary_with_items_names_the_message_of_each_conclusion() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    let say = |id: &str, message: Value| {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(&sid).unwrap();
        entries.push(json!({ "entry_id": id, "message": message }));
    };
    say("e_own_1", user("Why five tries?"));
    say("e_own_2", assistant("The wait doubles each time."));
    let (deps, session_id) = (fake.deps.clone(), sid.clone());
    let asked = tokio::spawn(async move {
        let items = true;
        summarize(&deps, SideChatSummarizeRequest { session_id, items }).await
    });
    let turn = loop {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        match fake.turn(&sid).await {
            Some(turn) if turn.status == TurnStatus::Running => break turn,
            _ => {}
        }
    };
    // Only what was said in the side chat is numbered, never the prompt.
    let sources = &turn.options.metadata.as_ref().unwrap()[summary::SOURCES_KEY];
    assert_eq!(*sources, json!(["e_own_1", "e_own_2"]));
    let entries = fake
        .deps
        .session()
        .await
        .messages_strict(&sid)
        .await
        .unwrap();
    let notice = summary::notice(&turn, 0, &entries).unwrap();
    assert!(
        notice.ends_with("\n[1] person: Why five tries?\n[2] you: The wait doubles each time."),
        "{notice}"
    );
    assert_eq!(summary::notice(&turn, 1, &entries), None);
    let appended = fake.calls_to("session::append");
    let prompt = &appended.last().unwrap()["message"]["content"][0]["text"];
    assert_eq!(
        *prompt, SUMMARY_PROMPT,
        "what a person reads stays the same"
    );

    let reply = crate::ids::assistant_entry_id(&turn.turn_id, 0);
    say(
        &reply,
        assistant("Five tries stay. [1]\nTwo minutes at most. [2]"),
    );
    let mut done = turn.clone();
    done.status = TurnStatus::Completed;
    fake.put_turn(&done).await;
    let answer = asked.await.unwrap().unwrap();
    assert_eq!(answer.turn_id.as_ref(), Some(&turn.turn_id));
    assert_eq!(answer.entry_id.as_deref(), Some(reply.as_str()));
    let summary = "Five tries stay.\nTwo minutes at most.";
    assert_eq!(answer.summary.as_deref(), Some(summary));
    let items = json!([
        { "text": "Five tries stay.", "entry_id": "e_own_1" },
        { "text": "Two minutes at most.", "entry_id": "e_own_2" }
    ]);
    assert_eq!(json!(answer.items), items);

    // The side chat keeps them, for whoever opens it later.
    record_summary_reply(&fake.deps.session().await, &done).await;
    let mut kept = serde_json::Map::new();
    kept.insert(reply, json!({ "summary": summary, "items": items }));
    assert_eq!(
        fake.session(&sid)["metadata"][summary::SIDE_CHAT_SUMMARY_ITEMS],
        Value::Object(kept)
    );

    // One that failed says so.
    let (deps, session_id) = (fake.deps.clone(), sid.clone());
    let asked = tokio::spawn(async move {
        let items = true;
        summarize(&deps, SideChatSummarizeRequest { session_id, items }).await
    });
    let mut failed = loop {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        match fake.turn(&sid).await {
            Some(turn) if turn.status == TurnStatus::Running => break turn,
            _ => {}
        }
    };
    failed.status = TurnStatus::Failed;
    failed.result_error = Some("no credit".into());
    fake.put_turn(&failed).await;
    let error = asked.await.unwrap().unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_summary_failed"));
}

/// Its fork has the person's messages of the conversation: a model would sum
/// those up, and be paid for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_in_which_nothing_was_sent_decided_nothing() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    let asks = async |items: bool| {
        let session_id = sid.clone();
        let request = SideChatSummarizeRequest { session_id, items };
        summarize(&fake.deps, request).await.unwrap()
    };
    let say = |id: &str, message: Value, origin: Value| {
        let mut data = fake.data.lock().unwrap();
        let entries = data.entries.get_mut(&sid).unwrap();
        entries.push(json!({ "entry_id": id, "message": message, "origin": origin }));
    };
    let nothing = json!({ "items": [] });
    let opened = fake.turn(&sid).await.unwrap().turn_id;
    assert_eq!(json!(asks(true).await), nothing);
    // Nor by what others wrote there, and a summary asked for before.
    let notified = json!({ "notification": true, "binding": "sub_1" });
    say("e_n", user("[notification] the build is done"), notified);
    say("e_n_1", assistant("The build is done."), Value::Null);
    say("e_s", user(SUMMARY_PROMPT), Value::Null);
    say("e_s_1", assistant("Five tries stay."), Value::Null);
    assert_eq!(json!(asks(true).await), nothing);
    assert!(fake.calls_to("session::append").is_empty());
    let turn = fake.turn(&sid).await.unwrap().turn_id;
    assert_eq!(turn, opened, "no turn runs, so no model is asked");
    let kept = &fake.session(&sid)["metadata"];
    assert!(kept[summary::SIDE_CHAT_SUMMARY_ITEMS].is_null());

    // Without items the reply is what was asked for.
    assert!(asks(false).await.turn_id.is_some());
}

#[test]
fn a_picture_alone_was_sent_by_the_person() {
    let entry = |message: Value| {
        let entry = json!({ "entry_id": "e_1", "message": message });
        summary::is_from_the_person(&serde_json::from_value(entry).unwrap())
    };
    let mut picture = user("");
    picture["content"] = json!([{ "type": "image", "data": "aWlp", "mime": "image/png" }]);
    assert!(entry(picture));
    assert!(entry(user("Why five tries?")));
    assert!(!entry(user(SUMMARY_PROMPT)));
    assert!(!entry(assistant("Five tries stay.")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_aloud_mark_the_turn_of_a_side_chat_and_no_other() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    let said = |key: &str, voice: Value| {
        json!({ "message": "And the last one?", "idempotency_key": key,
                "options": { "voice": voice } })
    };
    fake.send(&sid, said("c_1-1", json!({ "heard": "The wait doubles" })))
        .await
        .unwrap();
    let mut turn = fake.turn(&sid).await.unwrap();
    let mark = |turn: &TurnRecord| turn.options.metadata.clone().unwrap()[voice::VOICE_KEY].clone();
    assert_eq!(
        mark(&turn),
        json!({ "entry_id": "e_idem_c_1-1", "heard": "The wait doubles" })
    );
    let parent = fake.turn(MAIN).await.unwrap().options;
    assert_eq!(turn.options.system_prompt, parent.system_prompt);

    // Into a turn that waits for a function: its next step tells the model.
    turn.status = TurnStatus::AwaitingFunctions;
    fake.put_turn(&turn).await;
    let merged = fake.send(&sid, said("c_1-2", json!({}))).await.unwrap();
    assert_eq!(merged.merged, Some(true));
    let turn = fake.turn(&sid).await.unwrap();
    assert_eq!(mark(&turn), json!({ "entry_id": "e_idem_c_1-2" }));

    fake.data.lock().unwrap().sessions.insert(
        "s_plain".into(),
        meta("s_plain", "Deliveries", json!({}), 0),
    );
    let mut plain = said("c_1-3", json!({}));
    plain["model"] = json!("gpt-5");
    plain["provider"] = json!("openai");
    plain["options"]["metadata"] = json!({ "from": "a test" });
    fake.send("s_plain", plain).await.unwrap();
    let turn = fake.turn("s_plain").await.unwrap();
    assert_eq!(turn.options.metadata.as_ref().unwrap()["from"], "a test");
    assert_eq!(mark(&turn), Value::Null);
}

/// Home's chat is spoken without a side chat: what can be given back is, and
/// nothing else of `voice` counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_in_an_ordinary_conversation_come_back_too() {
    use crate::needs_you::approvals::{CREATED_FN, RESOLVED_FN};
    let fake = Fake::with_conversation().await;
    fake.data
        .lock()
        .unwrap()
        .sessions
        .insert("s_home".into(), meta("s_home", "Home", json!({}), 0));
    let mut first = aloud("k-0", "Refund it.");
    first["model"] = json!("gpt-5");
    first["provider"] = json!("openai");
    fake.send("s_home", first).await.unwrap();
    let mut turn = fake.turn("s_home").await.unwrap();
    turn.status = TurnStatus::Running;
    fake.put_turn(&turn).await;
    fake.send("s_home", aloud("k-1", "Yes, go ahead."))
        .await
        .unwrap();
    gate(&fake, CREATED_FN, "s_home").await;
    let told = fake.told(RETURNED).await;
    assert_eq!(told["entry_id"], "e_idem_k-1", "{told}");
    let error = fake.send("s_home", aloud("k-2", "Yes, yes.")).await;
    assert_eq!(
        code(&error.unwrap_err()).as_deref(),
        Some("waits_for_person")
    );
    gate(&fake, RESOLVED_FN, "s_home").await;

    let mut settles = aloud("k-3", "Why not?");
    settles["options"]["voice"]["settles"] = json!(true);
    settles["options"]["voice"]["heard"] = json!("The wait");
    fake.send("s_home", settles).await.unwrap();
    crate::turn_loop::drain_queued(&fake.deps, &fake.deps.session().await, "s_home")
        .await
        .unwrap();
    let entries = fake.data.lock().unwrap().entries["s_home"].clone();
    let has = |id: &str| entries.iter().any(|entry| entry["entry_id"] == id);
    assert!(has("e_idem_k-3") && !has("e_idem_k-1") && !has("e_idem_k-2"));

    turn.status = TurnStatus::Completed;
    fake.put_turn(&turn).await;
    let mut settles = aloud("k-4", "Do it.");
    settles["options"]["voice"]["settles"] = json!(true);
    fake.send("s_home", settles).await.unwrap();
    let turn = fake.turn("s_home").await.unwrap();
    assert_eq!(
        turn.options.metadata.unwrap()[voice::VOICE_KEY],
        json!({ "entry_id": "e_idem_k-4" }),
        "nobody would settle it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retried_spoken_message_stays_a_spoken_one_in_an_ordinary_conversation() {
    let fake = Fake::with_conversation().await;
    fake.data
        .lock()
        .unwrap()
        .sessions
        .insert("s_home".into(), meta("s_home", "Home", json!({}), 0));
    let mut said = aloud("k-0", "Refund it.");
    said["model"] = json!("gpt-5");
    said["provider"] = json!("openai");
    fake.send("s_home", said).await.unwrap();
    let metadata = fake.tried_again("s_home").await.options.metadata.unwrap();
    assert_eq!(
        metadata[voice::VOICE_KEY],
        json!({ "entry_id": "e_idem_k-0" })
    );
    assert!(metadata.get(consult::SIDE_CHAT_CONSULTS).is_none());
}

const RETURNED: &str = crate::events::ON_MESSAGE_RETURNED_FN;
const NEEDS_YOU: &str = crate::events::ON_NEEDS_YOU_FN;
const NOTICE: &str = crate::notices::ON_CHANGED_FN;

impl Fake {
    /// The first event of `function_id`, once it is there.
    pub(crate) async fn told(&self, function_id: &str) -> Value {
        self.told_times(function_id, 1).await;
        self.calls_to(function_id).remove(0)
    }

    /// Wait until `function_id` was called that often: ten seconds at most.
    async fn told_times(&self, function_id: &str, times: usize) {
        for _ in 0..2_000 {
            if self.calls_to(function_id).len() >= times {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let calls = self.calls_to(function_id);
        panic!("{function_id} was not called {times} times: {calls:?}");
    }
}

/// `text` said aloud in a call, which takes it back when something waits.
fn aloud(key: &str, text: &str) -> Value {
    json!({ "message": text, "idempotency_key": key,
            "options": { "voice": { "returnable": true } } })
}

/// The gate holds a call of the side chat, or answers for it.
async fn gate(fake: &Fake, event: &str, session_id: &str) {
    let record = json!({ "session_id": session_id, "function_call_id": "fc_1",
                         "function_id": "orders::refund" });
    crate::needs_you::approvals::on_event(&fake.deps, event, &record).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_said_aloud_come_back_when_an_approval_opens() {
    use crate::needs_you::approvals::{CREATED_FN, RESOLVED_FN};
    for status in [TurnStatus::Running, TurnStatus::AwaitingFunctions] {
        let fake = Fake::with_conversation().await;
        let sid = fake.open().await.session_id;
        fake.send(&sid, json!({ "message": "Refund it." }))
            .await
            .unwrap();
        let mut turn = fake.turn(&sid).await.unwrap();
        turn.status = status;
        fake.put_turn(&turn).await;

        // Both are said before anything waits, one of them typed.
        let said = fake.send(&sid, aloud("c_1-2", "Yes, go ahead.")).await;
        assert_eq!(said.unwrap().queued, Some(true), "{status:?}");
        let typed = json!({ "message": "In euros.", "idempotency_key": "app-1",
                            "options": { "voice": {} } });
        fake.send(&sid, typed).await.unwrap();

        gate(&fake, CREATED_FN, &sid).await;
        // Whoever learns that it waits finds the words gone already.
        fake.told(NEEDS_YOU).await;
        let calls = fake.data.lock().unwrap().calls.clone();
        let events = calls
            .iter()
            .filter(|(f, _)| [RETURNED, NEEDS_YOU].contains(&f.as_str()));
        let events: Vec<_> = events
            .map(|(f, data)| (f.as_str(), &data["entry_id"]))
            .collect();
        assert_eq!(
            events,
            [
                (RETURNED, &json!("e_idem_c_1-2")),
                (NEEDS_YOU, &Value::Null)
            ]
        );

        // While it waits nothing said is taken, and what is typed is.
        let error = fake.send(&sid, aloud("c_1-3", "Yes, yes.")).await;
        let error = error.unwrap_err();
        assert_eq!(code(&error).as_deref(), Some("waits_for_person"));

        // Answered: the turn goes on, without the words.
        gate(&fake, RESOLVED_FN, &sid).await;
        fake.send(&sid, aloud("c_1-4", "Why not?")).await.unwrap();
        crate::turn_loop::drain_queued(&fake.deps, &fake.deps.session().await, &sid)
            .await
            .unwrap();
        let entries = fake.data.lock().unwrap().entries[&sid].clone();
        let has = |id: &str| entries.iter().any(|entry| entry["entry_id"] == id);
        assert!(!has("e_idem_c_1-2") && !has("e_idem_c_1-3"), "{status:?}");
        assert!(has("e_idem_app-1") && has("e_idem_c_1-4"), "{status:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn words_written_down_as_an_approval_opens_come_back_too() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    fake.send(&sid, json!({ "message": "Refund it." }))
        .await
        .unwrap();
    let turn = fake.turn(&sid).await.unwrap();
    // The announcement looked at the queue before the row was there.
    gate(&fake, crate::needs_you::approvals::CREATED_FN, &sid).await;
    let message = AgentMessage::user_text("Yes, go ahead.");
    let voice = voice::SpokenMessage {
        returnable: true,
        ..voice::SpokenMessage::default()
    };
    let (outcome, _) = send::deliver(
        &fake.deps,
        fake.deps.cfg().await.as_ref(),
        &sid,
        turn.options.clone(),
        send::Delivery {
            channel: send::DeliveryChannel::Direct,
            continuation_entry_id: None,
            message: &message,
            entry_id: Some("e_idem_c_1-2"),
            origin: None,
            sender: None,
            lineage: &send::TurnLineage::default(),
            caller_holds_session_lock: false,
            skills_explicit: false,
            inherits_prompt: true,
            budget_ledger: None,
            written_at: None,
            voice: Some(&voice),
            keyed: false,
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.turn_id, turn.turn_id);
    let left = crate::state::list_queued(&fake.deps.iii, &sid, TIMEOUT).await;
    assert!(left.unwrap().is_empty());
    let told = fake.told(RETURNED).await;
    assert_eq!(told["entry_id"], "e_idem_c_1-2", "{told}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn summaries_keep_the_newest_twenty() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    let old: Vec<String> = (0..SUMMARIES_KEPT).map(|i| format!("e_old_{i}")).collect();
    fake.deps
        .session()
        .await
        .patch_meta(&sid, &MetaPatch::set(SIDE_CHAT_SUMMARIES, json!(old)))
        .await
        .unwrap();
    let mut turn = fake.turn(&sid).await.unwrap();
    turn.turn_id = "t_sum".into();
    turn.options.metadata = Some(json!({ SUMMARY_TURN_KEY: true }));
    fake.data
        .lock()
        .unwrap()
        .entries
        .get_mut(&sid)
        .unwrap()
        .push(json!({ "entry_id": "e_t_sum_2_assistant", "message": assistant("Done.") }));
    record_summary_reply(&fake.deps.session().await, &turn).await;
    let ids = fake.session(&sid)["metadata"][SIDE_CHAT_SUMMARIES].clone();
    let ids = ids.as_array().unwrap();
    assert_eq!(ids.len(), SUMMARIES_KEPT);
    assert_eq!(ids[0], "e_old_1");
    assert_eq!(ids[SUMMARIES_KEPT - 1], "e_t_sum_2_assistant");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn context_items_list_the_side_chats_newest_first() {
    let fake = Fake::with_conversation().await;
    let first = fake.open().await.session_id;
    let second = fake.open().await.session_id;
    fake.send(&first, json!({ "message": "Why 5?" }))
        .await
        .unwrap();
    fake.data.lock().unwrap().sessions.get_mut(&first).unwrap()["status"] = json!("working");
    let items = crate::context_items::handle(
        &fake.deps,
        crate::context_items::ContextItemsRequest {
            session_id: MAIN.into(),
        },
    )
    .await
    .unwrap();
    let rows = serde_json::to_value(&items.side_chats).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2);
    assert_eq!(
        rows[0]["session_id"],
        first.as_str(),
        "most recently active first"
    );
    assert_eq!(rows[0]["title"], "Why 5?");
    assert_eq!(rows[0]["message_count"], 1, "only its own messages");
    assert_eq!(rows[0]["from_entry_id"], "e_a2");
    assert_eq!(rows[0]["status"], "running");
    assert_eq!(rows[0]["running"], true);
    assert!(rows[0]["updated_at_ms"].is_i64() && rows[0]["created_at_ms"].is_i64());
    assert_eq!(rows[1]["session_id"], second.as_str());
    assert_eq!(rows[1]["title"], TITLE);
    assert_eq!(rows[1]["message_count"], 0);
    assert_eq!(rows[1]["running"], false);
    // The side chat's own context lists none.
    let own = crate::context_items::handle(
        &fake.deps,
        crate::context_items::ContextItemsRequest { session_id: first },
    )
    .await
    .unwrap();
    assert!(own.side_chats.is_empty());
}

/// The control plane's decision side chats (`side_chat_question`) also name
/// `side_chat_of`, but they are the console's copies of a pending decision,
/// capped by `side_chat_functions` and ended with their decision: no lock,
/// not listed with the conversation's side chats, refused by close, keep and
/// summarize, and no side chat of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_decision_side_chat_is_left_to_its_ceiling_and_its_decision() {
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().sessions.insert(
        "s_decision".into(),
        meta(
            "s_decision",
            "Which retry policy?",
            json!({ SIDE_CHAT_OF: MAIN, DECISION_KEY: "s_main/q1" }),
            4,
        ),
    );
    fake.send(
        "s_decision",
        json!({ "message": "Which option?", "model": "gpt-5", "provider": "openai",
                "options": { "functions": { "allow": ["session::get"] } } }),
    )
    .await
    .unwrap();
    assert!(load_lock(&fake.deps, "s_decision").await.unwrap().is_none());
    assert_eq!(
        fake.turn("s_decision").await.unwrap().options.model,
        "gpt-5"
    );

    let items = crate::context_items::handle(
        &fake.deps,
        crate::context_items::ContextItemsRequest {
            session_id: MAIN.into(),
        },
    )
    .await
    .unwrap();
    assert!(items.side_chats.is_empty(), "{:?}", items.side_chats);
    let request = || SideChatRequest {
        session_id: "s_decision".into(),
    };
    for refused in [
        close(&fake.deps, request()).await.map(drop).unwrap_err(),
        keep(&fake.deps, request()).await.map(drop).unwrap_err(),
        summarize(
            &fake.deps,
            SideChatSummarizeRequest {
                session_id: "s_decision".into(),
                items: true,
            },
        )
        .await
        .map(drop)
        .unwrap_err(),
    ] {
        assert_eq!(code(&refused).as_deref(), Some("not_side_chat"));
    }
    let nested = open(
        &fake.deps,
        SideChatOpenRequest {
            session_id: "s_decision".into(),
            entry_id: None,
            quote: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(&nested).as_deref(), Some("nested_side_chat"));
}

// ── pure rules ──

fn lock() -> SideChatLock {
    SideChatLock::from_options(
        "s_side",
        MAIN,
        Some("e_a2".into()),
        &main_record().options,
        "open",
    )
}

fn request(value: Value) -> SendRequest {
    let mut value = value;
    value["message"] = json!("hi");
    serde_json::from_value(value).unwrap()
}

#[test]
fn the_lock_refuses_each_field_that_differs_and_accepts_its_own_values() {
    let lock = lock();
    let refused = |value: Value| {
        let error = check_lock(&lock, &request(value.clone())).unwrap_err();
        assert_eq!(code(&error).as_deref(), Some("side_chat_locked"), "{value}");
        serde_json::from_str::<Value>(&error.to_string()).unwrap()["field"].clone()
    };
    assert_eq!(refused(json!({ "model": "gpt-5" })), "model");
    assert_eq!(refused(json!({ "provider": "openai" })), "provider");
    assert_eq!(
        refused(json!({ "options": { "thinking_level": "low" } })),
        "thinking_level"
    );
    assert_eq!(
        refused(json!({ "options": { "provider_options": {} } })),
        "provider_options"
    );
    assert_eq!(
        refused(json!({ "options": { "reasoning": "lowest" } })),
        "reasoning"
    );
    assert_eq!(
        refused(json!({ "options": { "functions": { "allow": [] } } })),
        "functions"
    );
    assert_eq!(
        refused(json!({ "options": { "skills": ["x/y"] } })),
        "skills"
    );
    assert_eq!(
        refused(json!({ "options": { "metadata": { "fs_scope": { "root": "/w/api" } } } })),
        "fs_scope"
    );
    assert_eq!(
        refused(json!({ "options": { "metadata": { "fs_scope": {} } } })),
        "fs_scope"
    );
    assert_eq!(refused(json!({ "options": { "agent": "coder" } })), "agent");
    assert_eq!(
        refused(json!({ "options": { "system_prompt": "x" } })),
        "system_prompt"
    );

    for value in [
        json!({}),
        json!({ "model": "claude-opus-5-5", "provider": "anthropic" }),
        json!({ "options": { "thinking_level": "high",
            "provider_options": main_record().options.provider_options,
            "functions": { "allow": ["*"] }, "skills": ["iii/state"],
            "metadata": { "fs_scope": { "root": "/w/web" }, "trace": "t" } } }),
    ] {
        check_lock(&lock, &request(value.clone())).unwrap_or_else(|e| panic!("{value}: {e}"));
    }
    // `{}` provider options and an empty skills list are "none".
    let mut bare = lock.clone();
    bare.provider_options = None;
    bare.skills = None;
    check_lock(
        &bare,
        &request(json!({ "options": { "provider_options": {}, "skills": [] } })),
    )
    .unwrap();
}

#[test]
fn the_lock_ignores_the_claude_code_account_a_send_names() {
    let mut lock = lock();
    lock.provider = Some("claude-code".into());
    lock.provider_options = Some(BTreeMap::from([(
        "claude-code".to_string(),
        json!({ "account": "work", "effort": "high" }),
    )]));
    for sent in [
        json!({ "claude-code": { "account": "personal", "effort": "high" } }),
        json!({ "claude-code": { "effort": "high" } }),
    ] {
        check_lock(
            &lock,
            &request(json!({ "options": { "provider_options": sent.clone() } })),
        )
        .unwrap_or_else(|e| panic!("{sent}: {e}"));
    }
    let error = check_lock(
        &lock,
        &request(json!({ "options": { "provider_options": {
            "claude-code": { "account": "work", "effort": "low" } } } })),
    )
    .unwrap_err();
    assert_eq!(code(&error).as_deref(), Some("side_chat_locked"));

    // A last turn that differs only by its account is the lock's own options:
    // nothing is written into the request.
    let mut prev = main_record();
    prev.options.provider_options = Some(BTreeMap::from([(
        "claude-code".to_string(),
        json!({ "account": "personal", "effort": "high" }),
    )]));
    prev.options.thinking_level = lock.thinking_level;
    let mut req = request(json!({}));
    fill_from_lock(&lock, Some(&prev), &mut req);
    assert!(req.options.as_ref().unwrap().provider_options.is_none());
}

#[test]
fn the_lock_fills_what_a_send_leaves_out_only_where_the_last_turn_differs() {
    let lock = lock();
    // The last turn is the conversation's own (a side chat `open` made):
    // nothing is written into the request.
    let mut same = main_record();
    same.session_id = "s_side".into();
    let mut req = request(json!({}));
    fill_from_lock(&lock, Some(&same), &mut req);
    assert!(req.model.is_none() && req.provider.is_none());
    let options = req.options.as_ref().unwrap();
    assert!(options.thinking_level.is_none() && options.provider_options.is_none());
    assert!(options.functions.is_none() && options.skills.is_none());
    assert!(requested_root(options).is_none());

    // A last turn on other options: the lock's are written in.
    let mut other = same.clone();
    other.options.model = "claude-haiku-5-5".into();
    other.options.thinking_level = None;
    other.options.provider_options = None;
    other.options.functions = None;
    other.options.set_filesystem_root("/w/elsewhere");
    other.options.skill_context.as_mut().unwrap().filter = None;
    let mut req = request(json!({}));
    fill_from_lock(&lock, Some(&other), &mut req);
    assert_eq!(req.model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(req.provider.as_deref(), Some("anthropic"));
    let options = req.options.as_ref().unwrap();
    assert_eq!(options.thinking_level, Some(ThinkingLevel::High));
    assert_eq!(options.provider_options, lock.provider_options);
    assert_eq!(options.functions, lock.functions);
    assert_eq!(requested_root(options), Some(Some("/w/web")));
    assert_eq!(options.skills, Some(vec!["iii/state".to_string()]));

    // A running last turn never gets a skills change.
    other.status = TurnStatus::Running;
    let mut req = request(json!({}));
    fill_from_lock(&lock, Some(&other), &mut req);
    assert!(req.options.unwrap().skills.is_none());
}

#[test]
fn a_side_chat_is_titled_with_the_names_of_its_files() {
    let message: MessageInput = serde_json::from_value(json!({ "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "read @attachment(id=\"a_1\") first" },
                { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 }
            ] }))
    .unwrap();
    let title = message_text(&message).and_then(|text| derive_title(&text));
    assert_eq!(title.as_deref(), Some("read plan.md first"));
}

#[test]
fn a_first_message_names_the_side_chat_like_the_clients_do() {
    assert_eq!(
        derive_title("  Why 5\n attempts?  ").as_deref(),
        Some("Why 5 attempts?")
    );
    assert_eq!(derive_title(" \n "), None);
    let long = "word ".repeat(30);
    let title = derive_title(&long).unwrap();
    assert!(title.ends_with('…'));
    assert_eq!(
        title.chars().count(),
        TITLE_MAX_CHARS,
        "59 kept, the space trimmed, the ellipsis"
    );
    let exact = "x".repeat(TITLE_MAX_CHARS);
    assert_eq!(derive_title(&exact).as_deref(), Some(exact.as_str()));
}

#[test]
fn the_display_lock_names_the_account_when_the_provider_options_do() {
    let mut lock = lock();
    assert_eq!(lock.summary()["account"], "work");
    lock.provider_options = None;
    assert!(lock.summary().get("account").is_none());
}

fn metrics_of(root: &str, subtree: bool) -> crate::functions::metrics::SessionMetricsRequestV1 {
    crate::functions::metrics::SessionMetricsRequestV1 {
        root_session_id: root.into(),
        omit_context: true,
        omit_traces: true,
        subtree,
    }
}

/// Prevents: a side chat's usage counting the conversation it copied, which
/// the conversation already counts (chat-ux W1.6): its own counters and the
/// totals leave it out, and `forked` reports it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_chat_metrics_exclude_copied_history() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        for entry in data.entries.get_mut(MAIN).unwrap() {
            if entry["message"]["role"] == "assistant" {
                entry["message"]["usage"] =
                    json!({ "input": 1_000, "output": 100, "cost_usd": 0.01 });
            }
        }
    }
    let sid = fake.open().await.session_id;
    {
        let mut data = fake.data.lock().unwrap();
        let at = data.tick();
        let mut reply = assistant("Five, then a dead letter.");
        reply["timestamp"] = json!(at);
        reply["usage"] = json!({ "input": 50, "output": 5, "cost_usd": 0.002 });
        data.entries
            .get_mut(&sid)
            .unwrap()
            .push(json!({ "entry_id": "e_side_a1", "message": reply }));
    }

    let metrics = crate::functions::metrics::handle(&fake.deps, metrics_of(&sid, false))
        .await
        .unwrap();
    assert_eq!(metrics.root_session_id, sid);
    assert_eq!(metrics.by_session.len(), 1);
    let row = &metrics.by_session[0];
    assert_eq!(row.turns, 1);
    assert_eq!(row.input_tokens, Some(50));
    assert_eq!(row.cost_usd, Some(0.002));
    let forked = row.forked.as_ref().expect("a side chat is a fork");
    assert_eq!((forked.turns, forked.input_tokens), (2, 2_000));
    assert_eq!(forked.output_tokens, 200);
    assert!((forked.cost_usd - 0.02).abs() < 1e-9);
    assert_eq!(metrics.totals.turns, 1);
    assert_eq!(metrics.totals.input_tokens, Some(50));
    assert_eq!(metrics.totals.cost_usd, Some(0.002));
    let value = serde_json::to_value(row).unwrap();
    assert_eq!(value["forked"]["turns"], 2);
}

/// Prevents: P156: a side chat's header naming the account its
/// conversation's Claude Code runs on (the fork copies the metadata): the
/// side chat runs on none of it, so it drops `account_in_use`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_chat_drops_the_account_its_conversation_runs_on() {
    let fake = Fake::with_conversation().await;
    {
        let mut data = fake.data.lock().unwrap();
        let metadata = data.sessions.get_mut(MAIN).unwrap()["metadata"]
            .as_object_mut()
            .unwrap();
        metadata.insert(crate::accounts::IN_USE_KEY.into(), json!("studio"));
    }
    let sid = fake.open().await.session_id;
    let metadata = fake.session(&sid)["metadata"].clone();
    assert!(
        metadata.get(crate::accounts::IN_USE_KEY).is_none(),
        "{metadata}"
    );
    assert_eq!(metadata["project_id"], "prj_1", "the rest stays");
}

/// Prevents: a conversation's tree (its metrics, its subtree) taking in the
/// side chats opened on it or on one of its sub-agents: a fork copies the
/// spawn links and the side chat drops them (`SPAWN_LINK_KEYS`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn root_subtree_excludes_side_chats() {
    let fake = Fake::with_conversation().await;
    {
        // The conversation is a sub-agent of s_root.
        let mut data = fake.data.lock().unwrap();
        data.sessions.insert(
            "s_root".into(),
            meta("s_root", "Root", json!({ "project_id": "prj_1" }), 0),
        );
        let metadata = data.sessions.get_mut(MAIN).unwrap()["metadata"]
            .as_object_mut()
            .unwrap();
        metadata.insert("parent_session_id".into(), json!("s_root"));
        metadata.insert("parent_turn_id".into(), json!("t_root"));
        metadata.insert("depth".into(), json!(1));
    }
    let sid = fake.open().await.session_id;
    assert!(
        fake.session(&sid)["metadata"]
            .get("parent_session_id")
            .is_none()
    );

    let ids = |metrics: &crate::functions::metrics::SessionMetricsResponseV1| {
        metrics
            .by_session
            .iter()
            .map(|row| row.session_id.clone())
            .collect::<Vec<_>>()
    };
    let tree = crate::functions::metrics::handle(&fake.deps, metrics_of("s_root", false))
        .await
        .unwrap();
    assert_eq!(ids(&tree), vec!["s_root".to_string(), MAIN.to_string()]);
    assert_eq!(tree.totals.sessions, 2);
    let subtree = crate::functions::metrics::handle(&fake.deps, metrics_of(MAIN, true))
        .await
        .unwrap();
    assert_eq!(ids(&subtree), vec![MAIN.to_string()]);
}

/// The daily usage ledger end to end (chat-ux W1.9): a conversation's
/// generation and turn, its sub-agent's generation (to the conversation's
/// row) and a side chat's (a row of its own, apart), read back by
/// `harness::metrics::usage`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_ledger_counts_a_conversation_its_subagent_and_side_chat() {
    let fake = Fake::with_conversation().await;
    fake.data.lock().unwrap().sessions.insert(
        "s_usage_child".into(),
        meta(
            "s_usage_child",
            "Lint",
            json!({ "parent_session_id": MAIN, "spawned_by": "harness::spawn", "depth": 1 }),
            0,
        ),
    );
    let side = fake.open().await.session_id;
    let reply = |cost: f64| {
        let mut message: crate::types::message::AssistantMessage =
            serde_json::from_value(assistant("ok")).unwrap();
        message.usage = Some(crate::types::event::Usage {
            input: Some(1_000),
            output: Some(10),
            cost_usd: Some(cost),
            ..Default::default()
        });
        message
    };
    let mut root = main_record();
    root.parent = None;
    let mut child = main_record();
    child.session_id = "s_usage_child".into();
    child.turn_id = "t_child".into();
    child.depth = 1;
    let mut side_record = main_record();
    side_record.session_id = side.clone();
    side_record.parent = None;

    crate::usage_daily::record_generation(&fake.deps, &root, &reply(0.01), true).await;
    crate::usage_daily::record_generation(&fake.deps, &child, &reply(0.002), true).await;
    crate::usage_daily::record_generation(&fake.deps, &side_record, &reply(0.004), true).await;
    crate::usage_daily::record_turn(&fake.deps, &root).await;
    crate::usage_daily::record_turn(&fake.deps, &child).await; // not a root: nothing
    // A failed generation that never reached a provider: nothing.
    let mut refused = reply(0.0);
    refused.usage = None;
    crate::usage_daily::record_generation(&fake.deps, &root, &refused, false).await;

    let today = crate::usage_daily::row_key(AgentMessage::now_ms().div_euclid(86_400_000), MAIN);
    let row = fake.state(crate::usage_daily::DAILY_SCOPE, &today);
    assert_eq!(row["project_id"], "prj_1");
    assert_eq!(row["side_chat"], false);
    let opus = &row["models"]["anthropic::claude-opus-5-5"];
    assert_eq!(opus["turns"], 1);
    assert_eq!(opus["input_tokens"], 2_000);
    assert_eq!(row["subagents"]["sessions"], json!(["s_usage_child"]));

    let answer =
        crate::usage_daily::usage(&fake.deps, crate::usage_daily::UsageRequestV1::default())
            .await
            .unwrap();
    assert!(!answer.complete, "the ledger starts today");
    assert_eq!(answer.totals.turns, 1);
    assert_eq!(answer.totals.input_tokens, 3_000);
    assert!((answer.totals.cost_usd - 0.016).abs() < 1e-9);
    assert_eq!(answer.conversations.len(), 1);
    let conversation = &answer.conversations[0];
    assert_eq!(conversation.session_id, MAIN);
    assert_eq!(conversation.title.as_deref(), Some("Webhook retries"));
    assert_eq!(conversation.project_id.as_deref(), Some("prj_1"));
    assert!((conversation.counters.cost_usd - 0.012).abs() < 1e-9);
    assert_eq!(conversation.subagents.count, 1);
    assert_eq!(answer.side_chats.count, 1);
    assert!((answer.side_chats.cost_usd - 0.004).abs() < 1e-9);
    assert_eq!(answer.projects.len(), 1);
    assert_eq!(answer.projects[0].project_id.as_deref(), Some("prj_1"));
    assert_eq!(answer.projects[0].conversations, 1);

    // A window that starts on the ledger's first day is complete.
    let day_start = AgentMessage::now_ms().div_euclid(86_400_000) * 86_400_000;
    let answer = crate::usage_daily::usage(
        &fake.deps,
        crate::usage_daily::UsageRequestV1 {
            from_ms: Some(day_start),
            to_ms: None,
        },
    )
    .await
    .unwrap();
    assert!(answer.complete);
    // Before it, nothing in the window.
    let answer = crate::usage_daily::usage(
        &fake.deps,
        crate::usage_daily::UsageRequestV1 {
            from_ms: Some(day_start - 10 * 86_400_000),
            to_ms: Some(day_start - 5 * 86_400_000),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        answer.totals,
        crate::usage_daily::UsageCountersV1::default()
    );
    assert!(!answer.complete);
}

/// While a conversation and its subagents are idle and unchanged, a second
/// context-items call reads neither the shell's turn log nor the read ledger
/// again; a change to the conversation reads them anew, and while it works
/// they serve only for a moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn context_items_reads_the_turn_log_and_ledger_once_while_nothing_changes() {
    let fake = Fake::with_conversation().await;
    let call = || {
        crate::context_items::handle(
            &fake.deps,
            crate::context_items::ContextItemsRequest {
                session_id: MAIN.into(),
            },
        )
    };
    let ledger = crate::file_ledger::ledger_scope(MAIN);
    let reads = || {
        let data = fake.data.lock().unwrap();
        let turn_logs = data
            .calls
            .iter()
            .filter(|(f, _)| f == "shell::turns::list")
            .count();
        let ledgers = data
            .calls
            .iter()
            .filter(|(f, p)| f == "state::get" && p["scope"] == ledger.as_str())
            .count();
        (turn_logs, ledgers)
    };
    call().await.unwrap();
    assert_eq!(reads(), (1, 1));
    call().await.unwrap();
    assert_eq!(reads(), (1, 1), "settled: nothing read again");
    fake.data.lock().unwrap().sessions.get_mut(MAIN).unwrap()["updated_at"] = json!(600);
    call().await.unwrap();
    assert_eq!(reads(), (2, 2), "the conversation changed");
    fake.data.lock().unwrap().sessions.get_mut(MAIN).unwrap()["status"] = json!("working");
    call().await.unwrap();
    call().await.unwrap();
    assert_eq!(
        reads(),
        (3, 3),
        "working: read once, then served for a moment"
    );
}

const WAKE: &str = "session::unsnooze";

/// A snoozed conversation (`crate::snooze`): an approval in its side chat
/// wakes the main one, whenever the snooze began.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waits_on_the_person_wakes_the_main_conversation() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    gate(&fake, crate::needs_you::approvals::CREATED_FN, &sid).await;
    let woken = fake.told(WAKE).await;
    // And opens it, when it was settled.
    let opened = fake.told("session::reopen").await;
    assert_eq!(opened, json!({ "session_id": MAIN }));
    let item = fake
        .deps
        .needs_you
        .list(&Default::default())
        .items
        .remove(0);
    assert_eq!(item.session_id, sid);
    assert_eq!(woken, json!({ "session_id": MAIN }));
}

/// A session-manager that restarts is asked again, and only so often. A later
/// try ends no snooze the person made since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wake_that_failed_is_tried_again_and_given_up() {
    for (failures, tries) in [(2, 3), (9, 4)] {
        let fake = Fake::with_conversation().await;
        fake.data.lock().unwrap().failing = vec![WAKE; failures];
        gate(&fake, crate::needs_you::approvals::CREATED_FN, MAIN).await;
        fake.told_times(WAKE, tries).await;
        // Longer than any pause between two tries: none follows.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let calls = fake.calls_to(WAKE);
        assert_eq!(calls.len(), tries, "{calls:?}");
        assert_eq!(calls[0], json!({ "session_id": MAIN }));
        assert!(calls[1..].iter().all(|call| call["since"].is_i64()));
    }
}

/// The person writing in it wakes it, and nobody else does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_message_wakes_a_snoozed_conversation() {
    let fake = Fake::with_open_conversation().await;
    let say = |key: Option<&str>| {
        let mut req = json!({ "session_id": MAIN, "message": "One more thing." });
        if let Some(key) = key {
            req["idempotency_key"] = json!(key);
        }
        send::handle_call(&fake.deps, serde_json::from_value(req).unwrap())
    };
    // Awake: nothing to end, and nothing asked.
    say(Some("app-1")).await.unwrap();
    fake.data.lock().unwrap().sessions.get_mut(MAIN).unwrap()["metadata"]["snoozed"] =
        json!({ "at": 1 });
    // No key, so no person's client.
    say(None).await.unwrap();
    assert_eq!(fake.calls_to(WAKE), Vec::<Value>::new());
    say(Some("app-2")).await.unwrap();
    let woken = fake.told(WAKE).await;
    assert_eq!(woken["session_id"], MAIN);
    assert_eq!(fake.calls_to(WAKE).len(), 1);
}

/// A failure in its side chat needs the person, as an approval there does. What
/// they write in the side chat is about the side chat.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_in_a_side_chat_wakes_the_main_conversation() {
    let fake = Fake::with_conversation().await;
    let sid = fake.open().await.session_id;
    fake.data.lock().unwrap().sessions.get_mut(MAIN).unwrap()["metadata"]["snoozed"] =
        json!({ "at": 1 });
    let req = json!({ "session_id": sid, "message": "Refund it.", "idempotency_key": "app-1" });
    send::handle_call(&fake.deps, serde_json::from_value(req).unwrap())
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(fake.calls_to(WAKE), Vec::<Value>::new());
    let turn = fake.turn(&sid).await.unwrap().turn_id;
    crate::turn_loop::fail_turn(&fake.deps, &sid, &turn, "boom")
        .await
        .unwrap();
    assert_eq!(fake.told(WAKE).await["session_id"], MAIN);
}

/// A sub-agent's failure is its parent's to deal with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_of_a_sub_agent_wakes_nobody() {
    let fake = Fake::with_open_conversation().await;
    fake.send(MAIN, json!({ "message": "Refund it." }))
        .await
        .unwrap();
    fake.data.lock().unwrap().sessions.get_mut(MAIN).unwrap()["metadata"]["parent_session_id"] =
        json!("s_root");
    let turn = fake.turn(MAIN).await.unwrap().turn_id;
    crate::turn_loop::fail_turn(&fake.deps, MAIN, &turn, "boom")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert_eq!(fake.calls_to(WAKE), Vec::<Value>::new());
}

/// A turn that failed with nothing after it wakes it; asking for the status,
/// which writes the old failure again, does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_wakes_the_conversation_once() {
    let fake = Fake::with_open_conversation().await;
    fake.send(MAIN, json!({ "message": "Refund it." }))
        .await
        .unwrap();
    let turn = fake.turn(MAIN).await.unwrap().turn_id;
    crate::turn_loop::fail_turn(&fake.deps, MAIN, &turn, "boom")
        .await
        .unwrap();
    let woken = fake.told(WAKE).await;
    assert_eq!(woken["session_id"], MAIN);
    let record = fake.turn(MAIN).await.unwrap();
    crate::session_status::project(&fake.deps.session().await, &record).await;
    crate::session_status::repair(&fake.deps, MAIN)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(fake.calls_to(WAKE).len(), 1);
}

/// A sub-agent that reports later, or a timer, may start a turn hours from now:
/// the failure needs the person all the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_wakes_the_conversation_with_an_observer_still_open() {
    let fake = Fake::with_open_conversation().await;
    fake.send(MAIN, json!({ "message": "Refund it." }))
        .await
        .unwrap();
    let observer = crate::child_report::tests::report_binding(
        "cr_1",
        MAIN,
        "s_child",
        crate::child_report::Mode::All,
    );
    fake.data.lock().unwrap().state.insert(
        (crate::state::BINDING_SCOPE.into(), observer.id.clone()),
        json!(observer),
    );
    let turn = fake.turn(MAIN).await.unwrap();
    assert!(crate::bindings::session_observing(&fake.deps, &turn).await);
    crate::turn_loop::fail_turn(&fake.deps, MAIN, &turn.turn_id, "boom")
        .await
        .unwrap();
    assert_eq!(fake.told(WAKE).await["session_id"], MAIN);
}

/// A notice (`crate::notices`), from approval-gate to the consoles: it says that
/// something waits and never what, and it is written down before anybody is told,
/// so that a restart does not ring again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waits_reaches_the_consoles_without_a_word_of_the_conversation() {
    let fake = Fake::with_conversation().await;
    // Asked in a side chat, told of the conversation the person knows.
    let side_chat = fake.open().await.session_id;
    crate::notices::start(fake.deps.clone()).await;
    gate(&fake, crate::needs_you::approvals::CREATED_FN, &side_chat).await;
    let event = fake.after_the_patience(NOTICE).await;
    let notice = &event["notice"];
    // No console said that it is there, so all of them show it.
    assert_eq!(
        event,
        json!({
            "event_id": format!("{}:{}:show:all", notice["id"].as_str().unwrap(), notice["revision"]),
            "op": "show", "show_on": "all",
            "notice": { "id": notice["id"], "revision": notice["revision"],
                "news": notice["revision"], "at_ms": notice["at_ms"],
                "kind": "needs-you", "asks": "approval", "session_id": MAIN },
        })
    );
    let written = fake.written_before(NOTICE);
    assert_eq!(written["open"][0]["notice"]["id"], notice["id"]);
}

impl Fake {
    /// The first call of `function_id`, once the notices' two seconds are over.
    async fn after_the_patience(&self, function_id: &str) -> Value {
        for _ in 0..1_000 {
            if let Some(call) = self.calls_to(function_id).first() {
                return call.clone();
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("{function_id} was never called");
    }

    /// What the notices had written down by the first call of `function_id`:
    /// no word of the conversation.
    fn written_before(&self, function_id: &str) -> Value {
        let calls = self.data.lock().unwrap().calls.clone();
        let made = calls.iter().position(|(id, _)| id == function_id).unwrap();
        let written = calls[..made]
            .iter()
            .rfind(|(_, p)| p["scope"] == crate::notices::SCOPE && !p["value"].is_null())
            .map(|(_, p)| p["value"].clone())
            .expect("the state was written");
        for word in ["orders::refund", "Webhook retries"] {
            assert!(!written.to_string().contains(word), "{written}");
        }
        written
    }
}

/// The same to the phone (`notices.phone_function`): the call is written down as
/// on its way before it is made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_waits_reaches_the_phone_without_a_word_of_the_conversation() {
    const PHONE: &str = "my-phone::notice";
    let fake = Fake::with_conversation().await;
    let side_chat = fake.open().await.session_id;
    let mut cfg = (*fake.deps.cfg().await).clone();
    cfg.notices.phone_function = Some(PHONE.into());
    cfg.notices.phone = crate::notices::PhoneChoice::NeedsYou;
    *fake.deps.config.write().await = Arc::new(cfg);
    crate::notices::start(fake.deps.clone()).await;
    gate(&fake, crate::needs_you::approvals::CREATED_FN, &side_chat).await;
    let call = fake.after_the_patience(PHONE).await;
    let item = fake
        .deps
        .needs_you
        .list(&Default::default())
        .items
        .remove(0);
    assert_eq!(item.session_id, side_chat);
    assert_eq!(
        call,
        json!({
            "op": "send", "id": call["id"], "revision": call["revision"],
            "kind": "needs-you", "session_id": MAIN,
            "items": [{ "id": item.id, "kind": "approval", "raised_at": item.since_ms }],
        })
    );
    let written = fake.written_before(PHONE);
    let line = &written["phone"][call["id"].as_str().unwrap()];
    assert!(line["busy"].is_array(), "{written}");
}

/// Prevents: a side chat that says another chat stopped it before its first
/// message, because its conversation was.
#[test]
fn a_side_chat_was_not_stopped_by_who_stopped_its_conversation() {
    let mut parent = crate::types::turn::tests::record();
    parent.status = TurnStatus::Cancelled;
    parent.abort = true;
    parent.stopped_by = Some(crate::calling_chat::Sender::session("s_2", None));
    let seeded = seeded_record(&parent, "side");
    assert_eq!(seeded.status, TurnStatus::Completed);
    assert_eq!(seeded.stopped_by, None);
}

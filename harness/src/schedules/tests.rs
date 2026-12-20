//! The check of agents' schedules, over an isolated SDK transport: the fake
//! engine answers for the state worker, session-manager, the approval gate,
//! the targets and a cron worker that keeps §2.6's rules about `authority`.
//! Calls enter where an agent's do (`observe::invoke`) and where cron's do
//! (`fire::handle`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};

use super::fire::{self, FireRequest, FireResponse, FireStatus, ReleaseRequest};
use super::grant::{self, Grant};
use super::*;
use crate::ask_store::RelayCaller;
use crate::call::ResultData;
use crate::clients::EngineClient;
use crate::config::WorkerConfig;
use crate::functions::{delete_session_tree as deletion, observe};
use crate::types::turn::{FunctionPolicy, TurnRecord, TurnStatus};

const NO_REPLY: &str = "__no_reply__";
const LIST_ID: &str = "cron::schedules::list";
const PREVIEW_ID: &str = "cron::schedules::preview";
const PAUSE_ID: &str = "cron::schedules::pause";
const SKIP_ID: &str = "cron::schedules::skip";
const FIRES_ID: &str = "cron::schedules::fires";
const RUNS_ID: &str = "cron::runs::list";
/// Deployment policy of the fake gate: these ask, the rest is allowed.
const ASKS: [&str; 2] = ["jobs::risky", "compose::add"];

type During = Box<dyn FnOnce(&mut World) + Send>;

#[derive(Default)]
struct World {
    state: BTreeMap<(String, String), Value>,
    calls: Vec<(String, Value)>,
    /// The metadata of each call, in the same order.
    stamps: Vec<Value>,
    /// Cron leaves something out of every answer, whoever asks.
    redacts_all: bool,
    sessions: BTreeMap<String, Value>,
    /// No approval gate on the bus.
    no_gate: bool,
    /// The gate answers an error.
    gate_down: bool,
    /// The gate answers an error this many times more.
    gate_misses: usize,
    /// "Always allow" in a session: (session, function).
    always: BTreeSet<(String, String)>,
    /// What a session's settings ask about though the deployment allows it.
    asks: BTreeSet<(String, String)>,
    /// Functions the deployment's policy denies, over every session.
    denied: BTreeSet<String>,
    /// cron's store.
    schedules: BTreeMap<String, Value>,
    /// Cron has not found State yet.
    store_starting: bool,
    /// The `run`s cron took, with the authority each came with.
    runs: Vec<(String, Value)>,
    released: Vec<String>,
    /// Functions that answer an error, or nothing at all.
    fail: BTreeMap<String, String>,
    /// How late a function answers, in milliseconds.
    slow: BTreeMap<String, u64>,
    /// What happens just before a function answers, once.
    during: BTreeMap<String, During>,
    /// The pre-call hook's observers.
    hooks: Vec<Value>,
}

impl World {
    fn get(&self, scope: &str, key: &str) -> Value {
        let key = (scope.to_string(), key.to_string());
        self.state.get(&key).cloned().unwrap_or(Value::Null)
    }

    fn put(&mut self, scope: &str, key: &str, value: Value) {
        let key = (scope.to_string(), key.to_string());
        match value {
            Value::Null => self.state.remove(&key),
            value => self.state.insert(key, value),
        };
    }

    fn rpc(&mut self, function: &str, request: &Value) -> Result<Value, String> {
        let (p, action) = (&request["data"], &request["action"]);
        let stamp = &request["metadata"];
        if let Some(during) = self.during.remove(function) {
            during(self);
        }
        self.calls.push((function.into(), p.clone()));
        self.stamps.push(stamp.clone());
        if let Some(error) = self.fail.get(function) {
            return Err(error.clone());
        }
        if action["type"] == "enqueue" {
            return Ok(json!({ "message_receipt_id": "r" }));
        }
        let scope = p["scope"].as_str().unwrap_or_default();
        let key = p["key"].as_str().unwrap_or_default();
        let session = p["session_id"].as_str().unwrap_or_default();
        let id = p["id"].as_str().unwrap_or_default();
        // What cron does with an agent's call that nobody checked.
        if CHECKED.contains(&function)
            && !stamp["__harness_session"].is_null()
            && stamp["__harness_schedule_checked"] != true
        {
            return Err("HARNESS_OUTDATED".into());
        }
        match function {
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            "state::set" | "harness::state::set" => {
                self.put(scope, key, p["value"].clone());
                Ok(json!({}))
            }
            "state::delete" | "harness::state::delete" => {
                self.put(scope, key, Value::Null);
                Ok(json!({}))
            }
            "state::list" | "harness::state::list" => Ok(self
                .state
                .iter()
                .filter(|((s, _), _)| s == scope)
                .map(|(_, v)| v.clone())
                .collect()),
            "state::list_keys" => Ok(json!({ "keys": [] })),
            "harness::state::compare-and-set" => {
                let current = self.get(scope, key);
                let swapped = current == p["expected"];
                if swapped {
                    self.put(scope, key, p["value"].clone());
                }
                Ok(json!({ "swapped": swapped, "current": current }))
            }
            "state::claim-namespace" => Ok(json!({ "claimed": true })),
            "session::get" => Ok(self
                .sessions
                .get(session)
                .map_or(Value::Null, |meta| json!({ "meta": meta }))),
            "session::list" => Ok(json!({ "sessions": [] })),
            "session::messages" => Ok(json!({ "messages": [] })),
            "session::set-status" | "session::append" => Ok(json!({})),
            "session::delete" => Ok(json!({
                "deleted": self.sessions.remove(session).is_some()
            })),
            "approval::evaluate" if self.no_gate => Err("function_not_found".into()),
            "approval::evaluate" if self.gate_down => Err("state unavailable".into()),
            "approval::evaluate" if self.gate_misses > 0 => {
                self.gate_misses -= 1;
                Err("state unavailable".into())
            }
            "approval::evaluate" => {
                let target = p["function_id"].as_str().unwrap().to_string();
                let asks = ASKS.contains(&target.as_str())
                    || p["arguments"]["danger"] == true
                    || self.asks.contains(&(session.into(), target.clone()));
                let always = self.always.contains(&(session.into(), target.clone()));
                let asks_for = format!("asks by policy: {}", p["arguments"]);
                Ok(if self.denied.contains(&target) {
                    json!({ "verdict": "deny", "reason": "denied by policy" })
                } else if asks && !always {
                    json!({ "verdict": "needs_approval", "reason": asks_for })
                } else {
                    json!({ "verdict": "allow" })
                })
            }
            "approval::on-session-deleted" => {
                let gone = p["output"]["session_id"].as_str().unwrap_or(session);
                self.always.retain(|(s, _)| s != gone);
                self.asks.retain(|(s, _)| s != gone);
                Ok(json!({ "ok": true }))
            }
            "approval::list-pending" => Ok(json!({ "pending": [] })),
            "approval::get-settings" => {
                let own = self.always.iter().any(|(s, _)| s == session);
                Ok(json!({ "source": if own { "session" } else { "defaults" } }))
            }
            "engine::workers::info" => Ok(match p["name"].as_str() {
                Some("cron") => json!({
                    "worker": { "id": "w-cron", "name": "cron" },
                    "functions": [{ "function_id": CREATE_ID, "namespace": "default" }],
                }),
                Some("other") => json!({
                    "worker": { "id": "w-other", "name": "other" },
                    "functions": [{ "function_id": "other::do", "namespace": "default" }],
                }),
                _ => return Err("not_found".into()),
            }),
            "engine::workers::register" => Ok(json!({ "success": true })),
            "engine::workers::list" => Ok(json!({ "workers": [] })),
            CREATE_ID => {
                let id = match p["id"].as_str() {
                    Some(id) => id.to_string(),
                    None => format!("sch_{}", self.schedules.len() + 1),
                };
                // Asked again: the one there is, if it asks for the same.
                if let Some(there) = self.schedules.get(&id) {
                    if there["target"] != p["target"] {
                        return Err("ALREADY_EXISTS".into());
                    }
                    if let Some(grant) = p["authority"]["grant"].as_str() {
                        self.released.push(grant.into());
                    }
                    return Ok(self.answer(&id, stamp));
                }
                let mut schedule = p.clone();
                schedule["id"] = json!(id);
                schedule["revision"] = json!(1);
                schedule["owner"] = owner(&schedule["authority"], stamp);
                self.schedules.insert(id.clone(), schedule);
                Ok(self.answer(&id, stamp))
            }
            GET_ID if !self.schedules.contains_key(id) => Err("no such schedule".into()),
            GET_ID | PAUSE_ID | SKIP_ID => Ok(self.answer(id, stamp)),
            UPDATE_ID | RESUME_ID => {
                let stored = self.schedules.get_mut(id).ok_or("no such schedule")?;
                if !p["revision"].is_null() && p["revision"] != stored["revision"] {
                    return Err("REVISION_CONFLICT".into());
                }
                let before = stored["authority"]["grant"].as_str().map(String::from);
                let sent = p["authority"]["grant"].as_str().map(String::from);
                let moves = p.get("target").is_some_and(|t| *t != stored["target"]);
                for (field, value) in p.as_object().unwrap() {
                    if field != "authority" {
                        stored[field] = value.clone();
                    }
                }
                stored["revision"] = json!(stored["revision"].as_u64().unwrap() + 1);
                if function == RESUME_ID {
                    stored["enabled"] = json!(true);
                }
                let dropped = p.get("authority").is_some_and(Value::is_null);
                if moves || dropped {
                    stored["authority"] = p.get("authority").cloned().unwrap_or(Value::Null);
                    stored["owner"] = owner(&stored["authority"], stamp);
                    self.released.extend(before);
                } else {
                    self.released.extend(sent);
                }
                Ok(self.answer(id, stamp))
            }
            RUN_ID => {
                self.runs.push((id.into(), p["authority"].clone()));
                Ok(json!({ "started": true }))
            }
            LIST_ID => {
                let rows = self.schedules.keys();
                let rows = rows.map(|id| self.answer(id, stamp)["schedule"].clone());
                let store = if self.store_starting {
                    "starting"
                } else {
                    "ready"
                };
                Ok(json!({ "store": store, "schedules": rows.collect::<Vec<_>>() }))
            }
            PREVIEW_ID | FIRES_ID | RUNS_ID | DELETE_ID => Ok(json!({ "id": id })),
            f if f.starts_with("jobs::") || f.starts_with("shell::") || f == "fp::get" => {
                Ok(json!({ "did": f }))
            }
            _ => Err(format!("unexpected RPC {function}")),
        }
    }

    /// `{ schedule, durable }`, the grant never in it. Whoever is not its
    /// conversation is told less.
    fn answer(&self, id: &str, stamp: &Value) -> Value {
        let mut schedule = self.schedules[id].clone();
        if schedule["authority"].is_object() {
            schedule["authority"] = json!({ "via": "harness" });
        }
        let session = &stamp["__harness_session"];
        let others = !session.is_null() && schedule["owner"]["session_id"] != *session;
        if self.redacts_all || others {
            schedule["redacted"] = json!(true);
            schedule["owner"] = json!({ "kind": schedule["owner"]["kind"] });
            if let Some(target) = schedule["target"].as_object_mut() {
                target.remove("input");
            }
        }
        json!({ "schedule": schedule, "durable": true })
    }
}

/// Whose a saved schedule is, as cron says.
fn owner(authority: &Value, stamp: &Value) -> Value {
    match authority {
        Value::Null => json!({ "kind": "person" }),
        _ => json!({ "kind": "agent", "session_id": stamp["__harness_session"] }),
    }
}

struct Stack {
    deps: Deps,
    world: Arc<Mutex<World>>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.deps.iii.shutdown();
        self.server.abort();
    }
}

fn policy(allow: &[&str]) -> FunctionPolicy {
    FunctionPolicy {
        allow: allow.iter().map(|s| s.to_string()).collect(),
        deny: vec![],
        expose: Default::default(),
    }
}

impl Stack {
    /// Session `s` with an approval gate, whose agent may call `jobs::*`,
    /// `shell::*` and cron's.
    async fn new() -> Self {
        let stack = Self::with_hooks(vec![]).await;
        stack
            .session("s", policy(&["jobs::*", "shell::*", "cron::*"]))
            .await;
        stack
    }

    async fn with_hooks(hooks: Vec<Value>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let world = Arc::new(Mutex::new(World {
            hooks,
            ..World::default()
        }));
        let shared = world.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let text = |value: Value| {
                tokio_tungstenite::tungstenite::Message::Text(value.to_string().into())
            };
            let hello = json!({
                "type": "workerregistered", "worker_id": "schedules-offline",
                "features": ["observe.v1", "observe.v2", "local-dispatch.v1"]
            });
            socket.send(text(hello)).await.unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(raw) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(raw) else {
                    continue;
                };
                let reply = match request["type"].as_str() {
                    Some("registerfunction") => {
                        revision += 1;
                        let pre_call =
                            request["id"] == crate::hooks::HookPoint::PreCall.function_id();
                        let observers = if pre_call {
                            json!(shared.lock().unwrap().hooks)
                        } else {
                            json!([])
                        };
                        json!({
                            "type": "functionregistered", "id": request["id"],
                            "namespace": "default", "revision": revision,
                            "local_dispatch": true, "observers": observers
                        })
                    }
                    Some("invokefunction") => {
                        let function = request["function_id"].as_str().unwrap();
                        let late = shared.lock().unwrap().slow.get(function).copied();
                        tokio::time::sleep(Duration::from_millis(late.unwrap_or(0))).await;
                        let result = shared.lock().unwrap().rpc(function, &request);
                        let mut reply = json!({
                            "type": "invocationresult",
                            "invocation_id": request["invocation_id"],
                            "function_id": function
                        });
                        match result {
                            Ok(value) => reply["result"] = value,
                            Err(error) if error == NO_REPLY => continue,
                            Err(error) => {
                                reply["error"] = json!({ "code": error, "message": error })
                            }
                        }
                        reply
                    }
                    _ => continue,
                };
                if socket.send(text(reply)).await.is_err() {
                    break;
                }
            }
        });
        let iii = Arc::new(iii_sdk::register_worker(
            &url,
            iii_sdk::InitOptions::default(),
        ));
        wait.await.unwrap();
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(WorkerConfig {
                session_timeout_ms: 1_000,
                dispatch_timeout_ms: 1_000,
                ..Default::default()
            }))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Self {
            deps,
            world,
            server,
        }
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }

    async fn session(&self, id: &str, functions: FunctionPolicy) {
        self.turn(id, functions, |_| {}).await;
    }

    async fn turn(&self, id: &str, functions: FunctionPolicy, with: impl Fn(&mut TurnRecord)) {
        self.world().sessions.insert(
            id.into(),
            json!({ "session_id": id, "title": "Nightly jobs", "metadata": {} }),
        );
        let mut record = crate::types::turn::tests::record();
        record.session_id = id.into();
        record.turn_id = format!("t_{id}");
        record.status = TurnStatus::Completed;
        record.calls.clear();
        record.options.functions = Some(functions);
        record.options.metadata = Some(json!({ "fs_scope": { "root": "/work" } }));
        with(&mut record);
        crate::state::put_turn(&self.deps.iii, &record, 1_000)
            .await
            .unwrap();
    }

    /// An agent's call in session `s`'s turn.
    async fn agent(&self, function_id: &str, arguments: Value) -> ResultData {
        self.agent_in("s", None, function_id, arguments).await
    }

    async fn agent_in(
        &self,
        session_id: &str,
        namespace: Option<&str>,
        function_id: &str,
        arguments: Value,
    ) -> ResultData {
        let record = crate::state::get_turn(&self.deps.iii, session_id, 1_000)
            .await
            .unwrap()
            .unwrap();
        let policy = CompiledPolicy::from(record.options.functions.as_ref());
        observe::invoke(
            &self.deps,
            &EngineClient::new(self.deps.iii.clone(), 300),
            &policy,
            function_id,
            namespace,
            &arguments,
            session_id,
            true,
            Some(observe::CallerModel::from_options(&record.options)),
        )
        .await
    }

    /// A schedule of `target` the agent of `s` made; its id.
    async fn made(&self, target: Value) -> String {
        let made = self.agent(CREATE_ID, create(target)).await;
        assert!(!made.is_error, "{:?}", made.details);
        made.details["schedule"]["id"].as_str().unwrap().into()
    }

    /// A schedule a person made, with no authority; its id.
    fn a_persons(&self, target: Value) -> String {
        let id = format!("person_{}", self.world().schedules.len());
        let schedule = json!({ "id": id, "revision": 1, "target": target, "enabled": false,
            "owner": { "kind": "person" } });
        self.world().schedules.insert(id.clone(), schedule);
        id
    }

    /// `s` already keeps `count` schedules more, like its first one.
    fn keeps(&self, count: usize) {
        let template = self.grants().remove(0);
        for n in 0..count {
            let grant = Grant {
                id: format!("grt_{n}"),
                schedule_id: Some(format!("other_{n}")),
                ..template.clone()
            };
            let row = serde_json::to_value(&grant).unwrap();
            self.world().put(grant::SCOPE, &grant.id, row);
        }
    }

    fn grant_of(&self, schedule: &str) -> String {
        self.world().schedules[schedule]["authority"]["grant"]
            .as_str()
            .unwrap_or_default()
            .into()
    }

    fn grants(&self) -> Vec<Grant> {
        let rows = self.world();
        rows.state
            .iter()
            .filter(|((scope, _), _)| scope == grant::SCOPE)
            .map(|(_, v)| serde_json::from_value(v.clone()).unwrap())
            .collect()
    }

    /// What cron sends for a fire of `schedule` as it is now.
    fn request(&self, schedule: &str, grant: &str) -> FireRequest {
        let target = self.world().schedules[schedule]["target"].clone();
        serde_json::from_value(json!({
            "grant": grant, "schedule_id": schedule, "scheduled_at": 1,
            "function_id": target["function_id"], "namespace": target["namespace"],
            "input": target["input"], "timeout_ms": 300
        }))
        .unwrap()
    }

    async fn fire(&self, schedule: &str) -> FireResponse {
        let req = self.request(schedule, &self.grant_of(schedule));
        self.fire_as(req).await
    }

    async fn fire_as(&self, req: FireRequest) -> FireResponse {
        fire::handle(&self.deps, req, cron()).await.unwrap()
    }

    /// The fire of the last `run` cron took.
    async fn fire_run(&self) -> FireResponse {
        let (schedule, authority) = self.world().runs.last().cloned().unwrap();
        self.fire_as(self.request(&schedule, authority["grant"].as_str().unwrap()))
            .await
    }

    /// Cron drops the grants its writes replaced.
    async fn cron_releases(&self) {
        let released = std::mem::take(&mut self.world().released);
        for grant in released {
            fire::release(&self.deps, ReleaseRequest { grant }, cron())
                .await
                .unwrap();
        }
    }

    fn calls(&self, function: &str) -> Vec<Value> {
        self.world()
            .calls
            .iter()
            .filter(|(f, _)| f == function)
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Delete the session as the app does, its approval settings included.
    async fn delete(&self, session_id: &str) {
        assert_eq!(self.try_to_delete(session_id).await, None);
        assert!(!self.world().sessions.contains_key(session_id));
    }

    /// One try of a deletion, and why it did not end.
    async fn try_to_delete(&self, session_id: &str) -> Option<String> {
        let asked = deletion::handle(
            &self.deps,
            serde_json::from_value(json!({ "session_id": session_id })).unwrap(),
        )
        .await
        .unwrap();
        let done = deletion::run(
            &self.deps,
            serde_json::from_value(json!({ "operation_id": asked.operation_id })).unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
        done.error
    }
}

fn cron() -> RelayCaller {
    RelayCaller {
        worker_id: Some("w-cron".into()),
        worker_name: Some("cron".into()),
        activation: false,
    }
}

fn create(target: Value) -> Value {
    json!({ "name": "Nightly", "expression": "0 0 3 * * *", "target": target })
}

fn sync() -> Value {
    json!({ "function_id": "jobs::sync", "input": { "full": true } })
}

fn why(result: &ResultData) -> String {
    assert!(result.is_error, "not refused: {:?}", result.details);
    result.details["error"]["message"]
        .as_str()
        .unwrap()
        .to_string()
}

fn blocked(response: &FireResponse) -> &str {
    assert_eq!(response.status, FireStatus::Blocked, "{response:?}");
    assert_eq!(response.result, None);
    response.error.as_deref().unwrap()
}

// ---- The check, as the agent asks -----------------------------------------

#[tokio::test]
async fn a_create_is_checked_granted_and_forwarded_with_the_harness_authority() {
    let stack = Stack::new().await;
    let mut asked = create(sync());
    asked["authority"] = json!({ "via": "harness", "grant": "grt_forged" });
    asked["created_by"] = json!("someone");

    let made = stack.agent(CREATE_ID, asked).await;

    assert!(!made.is_error, "{:?}", made.details);
    let grants = stack.grants();
    assert_eq!(grants.len(), 1);
    let grant = &grants[0];
    assert_eq!(grant.session_id, "s");
    let sent = &stack.calls(CREATE_ID)[0];
    assert_eq!(grant.schedule_id.as_deref(), sent["id"].as_str());
    assert_eq!(made.details["schedule"]["id"], sent["id"]);
    assert_eq!(sent["id"].as_str().unwrap().len(), 32);
    assert_eq!(grant.target.function_id, "jobs::sync");
    assert_eq!(grant.target.input, json!({ "full": true }));
    assert_eq!(grant.policy.allow, ["jobs::*", "shell::*", "cron::*"]);
    assert_eq!(grant.scope.root.as_deref(), Some("/work"));
    assert!(grant.gated && !grant.once);

    let sent = &stack.calls(CREATE_ID)[0];
    assert_eq!(
        sent["authority"],
        json!({ "via": "harness", "grant": grant.id })
    );
    assert_eq!(sent["target"], sync());
    assert_eq!(sent["expression"], "0 0 3 * * *");
    assert!(sent.get("created_by").is_none());
}

/// What each of the four is refused for, and nothing reaches cron or stays.
#[tokio::test]
async fn a_target_the_agent_may_not_call_unasked_is_refused_by_all_four() {
    let stack = Stack::new().await;
    stack.world().denied.insert("jobs::forbidden".into());
    let of_its_input = "with the input the schedule has";
    for (target, says) in [
        (
            json!({ "function_id": "mail::send", "input": {} }),
            "dispatch policy",
        ),
        (
            json!({ "function_id": "jobs::risky", "input": {} }),
            "needs_approval",
        ),
        (
            json!({ "function_id": "jobs::forbidden", "input": {} }),
            "denied by policy",
        ),
        (
            // Allowed as a function, not with this input.
            json!({ "function_id": "jobs::sync", "input": { "danger": true } }),
            "needs_approval",
        ),
        (
            json!({ "function_id": "harness::send", "input": {} }),
            "cron::on-tick",
        ),
        (
            json!({ "function_id": CREATE_ID, "input": {} }),
            "Call it from the turn",
        ),
        (
            json!({ "agent": { "prompt": "hi" } }),
            "only a person's schedule starts an agent",
        ),
        (
            json!({ "function_id": "workflow::start", "input": {} }),
            "pre-call hook",
        ),
    ] {
        let theirs = stack.a_persons(target.clone());
        let mine = stack.a_persons(sync());
        let of_theirs = match says {
            "needs_approval" | "denied by policy" => of_its_input,
            says => says,
        };
        for (function, arguments, says) in [
            (CREATE_ID, create(target.clone()), says),
            (UPDATE_ID, json!({ "id": mine, "target": target }), says),
            (
                UPDATE_ID,
                json!({ "id": theirs, "expression": "0 * * * * *" }),
                of_theirs,
            ),
            (RESUME_ID, json!({ "id": theirs }), of_theirs),
            (RUN_ID, json!({ "id": theirs }), of_theirs),
        ] {
            let refused = why(&stack.agent(function, arguments).await);
            assert!(refused.contains(says), "{function} {target}: {refused}");
        }
    }
    for function in [CREATE_ID, UPDATE_ID, RESUME_ID, RUN_ID] {
        assert_eq!(stack.calls(function), Vec::<Value>::new(), "{function}");
    }
    assert_eq!(stack.grants(), vec![]);
}

#[tokio::test]
async fn a_gate_that_does_not_answer_refuses_and_an_absent_one_allows() {
    let stack = Stack::new().await;
    stack.world().gate_down = true;
    let refused = why(&stack.agent(CREATE_ID, create(sync())).await);
    assert!(refused.contains("never runs unchecked"), "{refused}");

    stack.world().gate_down = false;
    stack.world().no_gate = true;
    stack.made(sync()).await;
    assert!(!stack.grants()[0].gated);
}

#[tokio::test]
async fn a_session_with_no_policy_to_freeze_makes_no_schedule() {
    let stack = Stack::new().await;
    let refused = observe::invoke(
        &stack.deps,
        &EngineClient::new(stack.deps.iii.clone(), 300),
        &CompiledPolicy::from(Some(&policy(&["*"]))),
        CREATE_ID,
        None,
        &create(sync()),
        "s",
        true,
        None,
    )
    .await;
    assert!(why(&refused).contains("no dispatch policy"));
    assert_eq!(stack.calls(CREATE_ID), Vec::<Value>::new());
}

/// Another machine's cron worker is in a namespace of its own, or under the
/// machine's prefix.
#[tokio::test]
async fn schedules_are_made_and_read_in_this_machines_cron_only() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let reads = [
        GET_ID,
        LIST_ID,
        PREVIEW_ID,
        FIRES_ID,
        RUNS_ID,
        PAUSE_ID,
        SKIP_ID,
        "cron::schedules::one_cron_may_gain",
    ];
    for function in CHECKED.into_iter().chain(reads) {
        let refused = stack
            .agent_in("s", Some("laptop"), function, create(sync()))
            .await;
        assert!(why(&refused).contains("this machine's cron"), "{function}");
        let prefixed = format!("laptop::{function}");
        let refused = stack.agent(&prefixed, create(sync())).await;
        assert!(why(&refused).contains("this machine's cron"), "{prefixed}");
        assert_eq!(stack.calls(function), Vec::<Value>::new());
        assert_eq!(stack.calls(&prefixed), Vec::<Value>::new());
    }
    // One that answers with no schedule.
    let its = json!({ "id": "theirs" });
    stack
        .agent_in("s", Some("laptop"), DELETE_ID, its.clone())
        .await;
    assert_eq!(stack.calls(DELETE_ID), vec![its]);
}

#[tokio::test]
async fn a_target_is_read_strictly() {
    let stack = Stack::new().await;
    for (target, says) in [
        (json!("jobs::sync"), "must be an object"),
        (Value::Null, "must be an object"),
        (json!({ "input": {} }), "function_id"),
        (
            json!({ "function_id": "jobs::sync", "payload": {} }),
            "`target.payload` is not a field",
        ),
        (
            json!({ "function_id": "jobs::sync", "namespace": 3 }),
            "must be a string",
        ),
    ] {
        let refused = why(&stack.agent(CREATE_ID, create(target.clone())).await);
        assert!(refused.contains(says), "{target}: {refused}");
    }
    let theirs = stack.a_persons(sync());
    for function in [RESUME_ID, RUN_ID] {
        let refused = stack
            .agent(function, json!({ "id": theirs, "target": sync() }))
            .await;
        assert!(why(&refused).contains("takes no `target`"), "{function}");
    }
    let refused = stack.agent(CREATE_ID, json!({ "name": "x" })).await;
    assert!(why(&refused).contains("`target` is missing"));
}

#[tokio::test]
async fn a_hook_that_must_run_before_the_target_keeps_it_out_of_schedules() {
    let hook = |target: &str, functions: Value, on_error: &str| {
        json!({ "id": target, "target": target, "args": {
            "functions": functions, "on_error": on_error
        } })
    };
    let stack = Stack::with_hooks(vec![
        hook("approval::gate", json!(["*"]), "fail_closed"),
        hook("jobs::stamp", json!(["jobs::stamped"]), "fail_closed"),
        hook("shell::watch", json!(["jobs::*"]), "fail_open"),
    ])
    .await;
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !stack.deps.hooks.approval_gate_bound() {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    stack.session("s", policy(&["jobs::*", "cron::*"])).await;

    let stamped = json!({ "function_id": "jobs::stamped", "input": {} });
    let refused = why(&stack.agent(CREATE_ID, create(stamped)).await);
    assert!(refused.contains("`jobs::stamp` has to run"), "{refused}");
    stack.made(sync()).await;

    // That gate away for a moment is not a bus without one.
    stack.world().no_gate = true;
    let refused = why(&stack.agent(CREATE_ID, create(sync())).await);
    assert!(refused.contains("is not running"), "{refused}");
}

/// Also one that keeps the control plane, as an orchestrating child does.
#[tokio::test]
async fn a_sub_agent_keeps_no_schedule_and_may_run_one() {
    for allowed in [
        &["jobs::*", "cron::*"][..],
        &["jobs::*", "cron::*", "harness::spawn"],
    ] {
        let stack = Stack::new().await;
        stack
            .turn("child", policy(allowed), |record| {
                record.display_parent_session_id = Some("s".into());
            })
            .await;
        let theirs = stack.a_persons(sync());
        for (function, arguments) in [
            (CREATE_ID, create(sync())),
            (UPDATE_ID, json!({ "id": theirs, "name": "x" })),
            (RESUME_ID, json!({ "id": theirs })),
        ] {
            let refused = why(&stack.agent_in("child", None, function, arguments).await);
            assert!(refused.contains("sub-agent"), "{function}: {refused}");
        }
        let its = json!({ "id": theirs });
        let ran = stack.agent_in("child", None, RUN_ID, its).await;
        assert!(!ran.is_error, "{:?}", ran.details);
        assert_eq!(stack.fire_run().await.status, FireStatus::Ok);
    }
}

#[tokio::test]
async fn one_conversation_keeps_a_bounded_number_of_schedules() {
    let stack = Stack::new().await;
    let first = stack.made(sync()).await;
    stack.keeps(grant::MAX_PER_SESSION - 1);
    let refused = why(&stack.agent(CREATE_ID, create(sync())).await);
    assert!(refused.contains("already keeps 64"), "{refused}");
    // One it already has may change, and may run.
    let other = json!({ "function_id": "jobs::sync", "input": { "full": false } });
    for (function, arguments) in [
        (UPDATE_ID, json!({ "id": first, "target": other })),
        (RUN_ID, json!({ "id": first })),
    ] {
        let done = stack.agent(function, arguments).await;
        assert!(!done.is_error, "{function}: {:?}", done.details);
    }
}

/// Each reads the others before any of them is written: the count after the
/// write is the one that holds.
#[tokio::test]
async fn creates_at_once_do_not_pass_the_bound() {
    let stack = Stack::new().await;
    stack.made(sync()).await;
    stack.keeps(grant::MAX_PER_SESSION - 2);
    let creates = (0..3).map(|_| stack.agent(CREATE_ID, create(sync())));
    let done = futures_util::future::join_all(creates).await;
    let made = done.iter().filter(|done| !done.is_error).count();
    assert!(made <= 1, "{made} made");
    assert_eq!(stack.grants().len(), grant::MAX_PER_SESSION - 1 + made);
    assert_eq!(stack.world().schedules.len(), 1 + made);
    // One that gave way left its place.
    if made == 0 {
        stack.made(sync()).await;
    }
}

/// A `create` cron never answered may have made its schedule: its grant
/// stays, and holds a place until cron is seen without it an hour later.
#[tokio::test]
async fn a_grant_whose_schedule_never_was_is_swept() {
    let stack = Stack::new().await;
    let down = [(CREATE_ID.to_string(), NO_REPLY.to_string())];
    stack.world().fail.extend(down);
    assert!(stack.agent(CREATE_ID, create(sync())).await.is_error);
    stack.world().fail.clear();
    let grant = stack.grants().remove(0);
    let sent = stack.calls(CREATE_ID).pop().unwrap();
    assert_eq!(grant.schedule_id.as_deref(), sent["id"].as_str());

    stack.keeps(grant::MAX_PER_SESSION - 1);
    let full = async || {
        let asked = stack.agent(CREATE_ID, create(sync())).await;
        asked.is_error && why(&asked).contains("already keeps 64")
    };
    assert!(full().await);
    let aged = |grant: &Grant| {
        let long_ago = Grant {
            created_at: grant.created_at - 3_700_000,
            ..grant.clone()
        };
        let row = serde_json::to_value(&long_ago).unwrap();
        stack.world().put(grant::SCOPE, &grant.id, row);
    };
    aged(&grant);
    // Nor while cron's store is not ready.
    stack.world().store_starting = true;
    assert!(full().await);
    stack.world().store_starting = false;
    let last = stack.made(sync()).await;
    assert!(stack.grants().iter().all(|held| held.id != grant.id));
    assert!(full().await);

    // One whose schedule cron has stays, however old.
    aged(
        &stack
            .grants()
            .into_iter()
            .find(|g| g.schedule_id.as_deref() == Some(&last))
            .unwrap(),
    );
    assert!(full().await);
    assert!(!stack.grant_of(&last).is_empty());
    assert!(
        stack
            .grants()
            .iter()
            .any(|held| held.id == stack.grant_of(&last))
    );
}

/// A grant whose schedule a person took over, or another conversation's
/// agent, or that calls another function now, is swept once old: its release
/// never came.
#[tokio::test]
async fn a_grant_its_schedule_no_longer_carries_is_swept() {
    for change in ["person", "other session", "other function", "none"] {
        let stack = Stack::new().await;
        let id = stack.made(sync()).await;
        let grant = stack.grants().remove(0);
        {
            let mut world = stack.world();
            let row = world.schedules.get_mut(&id).unwrap();
            match change {
                "person" => row["owner"] = json!({ "kind": "person" }),
                "other session" => row["owner"]["session_id"] = json!("s_other"),
                "other function" => row["target"]["function_id"] = json!("jobs::other"),
                _ => {}
            }
            let long_ago = Grant {
                created_at: grant.created_at - 3_700_000,
                ..grant.clone()
            };
            world.put(
                grant::SCOPE,
                &grant.id,
                serde_json::to_value(&long_ago).unwrap(),
            );
        }
        stack.made(sync()).await;
        let kept = stack.grants().iter().any(|held| held.id == grant.id);
        assert_eq!(kept, change == "none", "{change}");
    }
}

/// A `run` grant nothing fired is gone once its hour has passed.
#[tokio::test]
async fn a_run_grant_past_its_hour_is_swept() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack
        .world()
        .fail
        .insert(RUN_ID.into(), "ALREADY_RUNNING".into());
    stack.agent(RUN_ID, json!({ "id": id })).await;
    stack.world().fail.clear();
    let run = Grant {
        id: "grt_run".into(),
        once: true,
        expires_at: Some(crate::types::message::AgentMessage::now_ms() - 1),
        ..stack.grants().remove(0)
    };
    stack
        .world()
        .put(grant::SCOPE, &run.id, serde_json::to_value(&run).unwrap());
    assert_eq!(stack.grants().len(), 2);
    stack.made(sync()).await;
    assert!(stack.grants().iter().all(|held| held.id != run.id));
}

// ---- Who holds a schedule's authority --------------------------------------

#[tokio::test]
async fn moving_its_own_schedule_to_another_hour_frees_it_from_nothing() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let held = stack.grant_of(&id);

    for authority in [None, Some(Value::Null), Some(json!({ "via": "person" }))] {
        let mut asked = json!({ "id": id, "expression": "0 0 4 * * *" });
        if let Some(authority) = authority {
            asked["authority"] = authority;
        }
        for (function, mut asked) in [(UPDATE_ID, asked.clone()), (RESUME_ID, asked)] {
            asked["id"] = json!(id);
            let done = stack.agent(function, asked).await;
            assert!(!done.is_error, "{:?}", done.details);
            let sent = stack.calls(function).pop().unwrap();
            assert!(sent.get("authority").is_none(), "{function} sent {sent}");
        }
    }
    stack.cron_releases().await;
    assert_eq!(stack.grant_of(&id), held);
    assert_eq!(stack.grants().len(), 1);

    // Its fires are still checked.
    stack.world().denied.insert("jobs::sync".into());
    assert!(blocked(&stack.fire(&id).await).contains("denied by policy"));
}

#[tokio::test]
async fn a_write_reaches_only_the_target_it_was_checked_on() {
    for function in [UPDATE_ID, RESUME_ID] {
        let stack = Stack::new().await;
        let id = stack.a_persons(sync());
        // The person gives it another target between the check and the write.
        let theirs = id.clone();
        stack.world().during.insert(
            function.into(),
            Box::new(move |world| {
                let schedule = world.schedules.get_mut(&theirs).unwrap();
                schedule["target"] = json!({ "function_id": "jobs::risky", "input": {} });
                schedule["revision"] = json!(2);
            }),
        );
        let done = stack.agent(function, json!({ "id": id })).await;
        assert!(done.is_error, "{function}: {:?}", done.details);
        assert_eq!(stack.calls(function)[0]["revision"], 1, "{function}");
        let stored = stack.world().schedules[&id].clone();
        assert_eq!(
            (&stored["revision"], &stored["enabled"]),
            (&json!(2), &json!(false))
        );

        // Nor does naming a revision ahead of time wait for one.
        let fine = stack.a_persons(sync());
        let ahead = json!({ "id": fine, "revision": 2 });
        let refused = why(&stack.agent(function, ahead).await);
        assert!(refused.contains("at revision 1, not 2"), "{refused}");
        let read = json!({ "id": fine, "revision": 1 });
        assert!(!stack.agent(function, read).await.is_error);
    }
}

#[tokio::test]
async fn a_persons_schedule_an_agent_resumes_stays_the_persons() {
    let stack = Stack::new().await;
    let id = stack.a_persons(sync());
    let done = stack.agent(RESUME_ID, json!({ "id": id })).await;
    assert!(!done.is_error, "{:?}", done.details);
    assert_eq!(stack.world().schedules[&id]["enabled"], true);
    assert_eq!(stack.grant_of(&id), "");
    assert_eq!(stack.grants(), vec![]);
}

#[tokio::test]
async fn an_agent_that_changes_a_target_answers_for_the_new_one() {
    let stack = Stack::new().await;
    let id = stack.a_persons(sync());
    let other = json!({ "function_id": "jobs::sync", "input": { "full": false } });
    let done = stack
        .agent(UPDATE_ID, json!({ "id": id, "target": other }))
        .await;
    assert!(!done.is_error, "{:?}", done.details);
    let first = stack.grant_of(&id);
    assert_eq!(stack.grants()[0].id, first);

    // The same target again: cron keeps the grant it has, and drops the new one.
    stack
        .agent(UPDATE_ID, json!({ "id": id, "target": other }))
        .await;
    assert_eq!(stack.grants().len(), 2);
    stack.cron_releases().await;
    assert_eq!(stack.grant_of(&id), first);
    assert_eq!(stack.grants().len(), 1);

    // Another: the grant it replaces goes.
    stack
        .agent(UPDATE_ID, json!({ "id": id, "target": sync() }))
        .await;
    stack.cron_releases().await;
    assert_ne!(stack.grant_of(&id), first);
    assert_eq!(stack.grants()[0].id, stack.grant_of(&id));
    assert_eq!(stack.grants().len(), 1);
}

#[tokio::test]
async fn a_refusal_comes_before_the_person_is_asked_and_after() {
    let stack = Stack::new().await;
    let id = stack.a_persons(json!({ "function_id": "jobs::risky", "input": {} }));
    let frozen = policy(&["jobs::*", "cron::*"]);
    let compiled = CompiledPolicy::from(Some(&frozen));
    let before = |function: &'static str, arguments: Value| {
        let (stack, compiled, frozen) = (&stack, &compiled, &frozen);
        async move {
            agent::refused_before_asking(
                &stack.deps,
                compiled,
                Some(frozen),
                function,
                None,
                &arguments,
                "s",
            )
            .await
        }
    };
    for function in [UPDATE_ID, RESUME_ID] {
        let refused = before(function, json!({ "id": id })).await.unwrap();
        assert!(why(&refused).contains("not a call"));
    }
    // A call in another namespace, or in a carrier, is refused before as well.
    let elsewhere = agent::refused_before_asking(
        &stack.deps,
        &compiled,
        Some(&frozen),
        PAUSE_ID,
        Some("laptop"),
        &json!({ "id": id }),
        "s",
    )
    .await
    .unwrap();
    assert!(why(&elsewhere).contains("this machine's cron"));
    let carried = json!({ "function_id": PAUSE_ID, "data": { "id": id } });
    let carried = before("engine::queue::enqueue", carried).await.unwrap();
    assert_eq!(carried.details["error"]["code"], "carried_call_refused");
    // It writes and calls nothing by itself, and says nothing of the others.
    let fine = stack.a_persons(sync());
    let moved = json!({ "id": fine, "target": sync() });
    assert!(before(UPDATE_ID, moved.clone()).await.is_none());
    assert!(before(CREATE_ID, create(sync())).await.is_none());
    assert!(before("jobs::sync", json!({})).await.is_none());
    assert_eq!(stack.grants(), vec![]);
    assert_eq!(stack.calls(UPDATE_ID), Vec::<Value>::new());

    // The person took a while to say yes: what was allowed then is not now.
    stack.world().denied.insert("jobs::sync".into());
    let refused = why(&stack.agent(UPDATE_ID, moved).await);
    assert!(refused.contains("denied by policy"), "{refused}");
}

// ---- What a failed call leaves ----------------------------------------------

#[tokio::test]
async fn a_call_cron_refuses_leaves_no_grant() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let other = json!({ "function_id": "jobs::sync", "input": {} });
    for (function, arguments, code) in [
        (CREATE_ID, create(sync()), "INVALID_SCHEDULE"),
        (CREATE_ID, create(sync()), "STORE_UNAVAILABLE"),
        (CREATE_ID, create(sync()), "NO_FUTURE_FIRE"),
        (CREATE_ID, create(sync()), "ALREADY_EXISTS"),
        (CREATE_ID, create(sync()), "function_not_found"),
        (
            UPDATE_ID,
            json!({ "id": id, "target": other }),
            "REVISION_CONFLICT",
        ),
        (
            UPDATE_ID,
            json!({ "id": id, "target": other }),
            "STORE_UNAVAILABLE",
        ),
        (RUN_ID, json!({ "id": id }), "ALREADY_RUNNING"),
    ] {
        stack.world().fail.insert(function.into(), code.into());
        let refused = stack.agent(function, arguments).await;
        assert!(refused.is_error, "{function}");
        assert_eq!(stack.grants().len(), 1, "{function} {code}");
    }
}

/// Cron lost State's answer, the harness lost cron's, or a handler broke:
/// nobody said that nothing was saved.
#[tokio::test]
async fn an_update_that_may_have_been_made_keeps_its_grant() {
    for answer in [
        "OUTCOME_UNKNOWN",
        "invocation_failed",
        "A_CODE_NOT_KNOWN_YET",
        NO_REPLY,
    ] {
        let stack = Stack::new().await;
        let id = stack.made(sync()).await;
        let stored = stack.grant_of(&id);
        stack.world().fail.insert(UPDATE_ID.into(), answer.into());
        let target = json!({ "function_id": "jobs::sync", "input": { "full": false } });
        let sent = json!({ "id": id, "target": target });
        assert!(stack.agent(UPDATE_ID, sent).await.is_error);
        let mut grants = stack.grants();
        grants.retain(|grant| grant.id != stored);
        assert_eq!(grants.len(), 1, "{answer}");

        // Cron had saved it: the schedule runs what it was changed to.
        let mut req = stack.request(&id, &grants[0].id);
        req.input = target["input"].clone();
        let fired = stack.fire_as(req).await;
        assert_eq!(fired.status, FireStatus::Ok, "{answer}: {fired:?}");
    }
}

#[tokio::test]
async fn an_unanswered_create_keeps_its_grant_and_an_unanswered_run_does_not() {
    for answer in ["OUTCOME_UNKNOWN", "invocation_failed"] {
        let stack = Stack::new().await;
        stack.world().fail.insert(CREATE_ID.into(), answer.into());
        assert!(stack.agent(CREATE_ID, create(sync())).await.is_error);
        assert_eq!(stack.grants().len(), 1, "{answer}");
    }
    let stack = Stack::new().await;
    stack.world().fail.insert(CREATE_ID.into(), NO_REPLY.into());
    let lost = stack.agent(CREATE_ID, create(sync())).await;
    assert!(lost.is_error);
    let grants = stack.grants();
    assert_eq!(grants.len(), 1, "cron may have saved it");
    let sent = stack.calls(CREATE_ID).pop().unwrap();
    let id = sent["id"].as_str().unwrap().to_string();
    assert_eq!(grants[0].schedule_id.as_deref(), Some(id.as_str()));
    // The agent is told which, to look before it asks again.
    let told = serde_json::to_string(&lost.content).unwrap();
    assert!(told.contains(&id), "{told}");

    // Cron did: its fires run, and no other schedule's.
    let mut saved = sent.clone();
    saved["revision"] = json!(1);
    saved["owner"] = json!({ "kind": "agent", "session_id": "s" });
    stack.world().schedules.insert(id.clone(), saved);
    let fired = stack.fire_as(stack.request(&id, &grants[0].id)).await;
    assert_eq!(fired.status, FireStatus::Ok);
    let other = stack.a_persons(sync());
    let fired = stack.fire_as(stack.request(&other, &grants[0].id)).await;
    assert!(blocked(&fired).contains("another schedule"));

    stack.world().fail.insert(RUN_ID.into(), NO_REPLY.into());
    assert!(stack.agent(RUN_ID, json!({ "id": id })).await.is_error);
    assert_eq!(stack.grants().len(), 1);
}

/// Asked again with the id it was told, a create makes no second schedule.
#[tokio::test]
async fn a_create_asked_again_by_its_id_makes_no_second_schedule() {
    let stack = Stack::new().await;
    let first = stack.made(sync()).await;
    let mut again = create(sync());
    again["id"] = json!(first);
    let answered = stack.agent(CREATE_ID, again).await;
    assert_eq!(answered.details["schedule"]["id"], json!(first));
    assert_eq!(stack.world().schedules.len(), 1);
    // Both grants name it: it counts once.
    let grants = stack.grants();
    assert!(
        grants
            .iter()
            .all(|g| g.schedule_id.as_deref() == Some(first.as_str()))
    );

    // One whose id is another schedule's, asking for another call, is not
    // made, and leaves no grant.
    let theirs = stack.a_persons(json!({ "function_id": "jobs::other", "input": {} }));
    let mut clash = create(sync());
    clash["id"] = json!(theirs);
    let before = stack.grants().len();
    assert!(stack.agent(CREATE_ID, clash).await.is_error);
    assert_eq!(stack.grants().len(), before);

    let mut odd = create(sync());
    odd["id"] = json!(7);
    assert!(why(&stack.agent(CREATE_ID, odd).await).contains("`id` must be a string"));
}

// ---- The fire ----------------------------------------------------------------

#[tokio::test]
async fn a_fire_calls_the_grants_target_as_its_session_would() {
    let stack = Stack::new().await;
    let id = stack
        .made(json!({ "function_id": "shell::exec", "input": {
            "command": "ls", "fs_scope": { "root": "/", "grants": ["/"] }
        } }))
        .await;
    let fired = stack.fire(&id).await;
    assert_eq!(fired.status, FireStatus::Ok, "{fired:?}");
    assert_eq!(fired.result, Some(json!({ "did": "shell::exec" })));
    let sent = &stack.calls("shell::exec")[0];
    assert_eq!(sent["command"], "ls");
    assert_eq!(sent["fs_scope"]["root"], "/work");
    assert_eq!(sent["fs_scope"]["grants"], json!([]));
}

#[tokio::test]
async fn a_job_a_schedule_starts_is_no_sessions() {
    let stack = Stack::new().await;
    let id = stack
        .made(json!({ "function_id": "shell::exec_bg", "input": {
            "command": "ls", "session_id": "s_other"
        } }))
        .await;
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);
    let sent = &stack.calls("shell::exec_bg")[0];
    assert!(sent["command"] == "ls" && sent.get("session_id").is_none());
}

#[tokio::test]
async fn a_failed_target_is_failed_and_one_that_does_not_answer_may_have_run() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack
        .world()
        .fail
        .insert("jobs::sync".into(), "disk full".into());
    let fired = stack.fire(&id).await;
    assert_eq!(fired.status, FireStatus::Failed);
    assert!(fired.error.unwrap().contains("disk full"));

    stack
        .world()
        .fail
        .insert("jobs::sync".into(), NO_REPLY.into());
    let fired = stack.fire(&id).await;
    assert_eq!(fired.status, FireStatus::Failed);
    assert!(fired.error.unwrap().contains("may still have run"));
}

#[tokio::test]
async fn another_call_than_the_one_checked_is_blocked() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let grant = stack.grant_of(&id);
    for (field, value) in [
        ("function_id", json!("jobs::wipe")),
        ("namespace", json!("laptop")),
        ("input", json!({ "full": false })),
        ("input", Value::Null),
    ] {
        let mut req = json!({
            "grant": grant, "schedule_id": id, "scheduled_at": 1,
            "function_id": "jobs::sync", "input": { "full": true }, "timeout_ms": 300
        });
        req[field] = value;
        let fired = stack.fire_as(serde_json::from_value(req).unwrap()).await;
        assert!(
            blocked(&fired).contains("no longer makes the call"),
            "{field}"
        );
    }
    let stolen = stack.a_persons(sync());
    let fired = stack.fire_as(stack.request(&stolen, &grant)).await;
    assert!(blocked(&fired).contains("another schedule"));
    assert!(stack.calls("jobs::wipe").is_empty() && stack.calls("jobs::sync").is_empty());
}

#[tokio::test]
async fn a_fire_is_checked_as_things_are_now() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);

    stack.world().denied.insert("jobs::sync".into());
    assert!(blocked(&stack.fire(&id).await).contains("denied by policy"));
    stack.world().denied.clear();

    stack.world().gate_down = true;
    assert!(blocked(&stack.fire(&id).await).contains("never runs unchecked"));
    stack.world().gate_down = false;

    // A gate that answered the check must answer the fire.
    stack.world().no_gate = true;
    assert!(blocked(&stack.fire(&id).await).contains("is not running"));
    stack.world().no_gate = false;

    stack
        .world()
        .fail
        .insert("session::get".into(), "store unavailable".into());
    assert!(blocked(&stack.fire(&id).await).contains("could not be read"));
    stack.world().fail.clear();

    stack
        .world()
        .fail
        .insert("harness::state::get".into(), "state unavailable".into());
    assert!(blocked(&stack.fire(&id).await).contains("could not be read"));
    stack.world().fail.clear();
    assert_eq!(stack.calls("jobs::sync").len(), 1);
}

/// The policy is the one the target was checked with: a session given more
/// since gives its old schedules nothing, and the record rules, not the
/// session.
#[tokio::test]
async fn the_frozen_policy_decides() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.session("s", policy(&["*"])).await;
    let grant = stack.grants().remove(0);
    let mut narrowed = grant.clone();
    narrowed.policy = policy(&["mail::*"]);
    stack.world().put(
        grant::SCOPE,
        &grant.id,
        serde_json::to_value(&narrowed).unwrap(),
    );
    assert!(blocked(&stack.fire(&id).await).contains("dispatch policy"));
}

#[tokio::test]
async fn a_grant_that_is_gone_or_unreadable_runs_nothing() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let grant = stack.grant_of(&id);
    let released = ReleaseRequest {
        grant: grant.clone(),
    };
    let unreadable = json!({ "id": grant, "session_id": "s" });
    stack.world().put(grant::SCOPE, &grant, unreadable);
    assert!(blocked(&stack.fire(&id).await).contains("could not be read"));

    let first = fire::release(&stack.deps, released.clone(), cron())
        .await
        .unwrap();
    let again = fire::release(&stack.deps, released, cron()).await.unwrap();
    assert!(first.released && !again.released);
    assert!(blocked(&stack.fire(&id).await).contains("is gone"));
    assert!(stack.calls("jobs::sync").is_empty());
}

#[tokio::test]
async fn folders_granted_later_or_taken_back_are_not_the_schedules() {
    let stack = Stack::new().await;
    let folders = |roots: Value| {
        stack.world().put(
            crate::filesystem_grants::FILESYSTEM_GRANTS_SCOPE,
            "s",
            json!({ "roots": roots }),
        )
    };
    folders(json!(["/a", "/b"]));
    let id = stack
        .made(json!({ "function_id": "shell::exec", "input": {} }))
        .await;
    folders(json!(["/b", "/c"]));
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);
    let sent = stack.calls("shell::exec").remove(0);
    assert_eq!(sent["fs_scope"]["grants"], json!(["/b"]));

    stack.delete("s").await;
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);
    let sent = stack.calls("shell::exec").remove(1);
    assert_eq!(sent["fs_scope"]["root"], "/work");
    assert_eq!(sent["fs_scope"]["grants"], json!([]));
}

#[tokio::test]
async fn only_the_cron_worker_fires_and_releases() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let grant = stack.grant_of(&id);
    let other = RelayCaller {
        worker_id: Some("w-other".into()),
        worker_name: Some("other".into()),
        activation: false,
    };
    // Another connection under cron's name, an observer's activation, a
    // caller the engine did not stamp.
    let imposter = RelayCaller {
        worker_id: Some("w-other".into()),
        ..cron()
    };
    let activation = RelayCaller {
        activation: true,
        ..cron()
    };
    for caller in [other, imposter, activation, RelayCaller::default()] {
        let req = stack.request(&id, &grant);
        let refused = fire::handle(&stack.deps, req, caller.clone()).await;
        assert!(refused.is_err(), "{caller:?}");
        let grant = grant.clone();
        let refused = fire::release(&stack.deps, ReleaseRequest { grant }, caller.clone()).await;
        assert!(refused.is_err(), "{caller:?}");
    }
    // Not known: blocked, with the reason in the run.
    stack
        .world()
        .fail
        .insert("engine::workers::info".into(), "engine busy".into());
    let fired = stack.fire(&id).await;
    assert!(blocked(&fired).contains("could not check who asks"));
    assert_eq!(stack.grants().len(), 1);
    assert!(stack.calls("jobs::sync").is_empty());
}

// ---- A run -------------------------------------------------------------------

#[tokio::test]
async fn a_run_fires_once_and_leaves_the_schedule_as_it_was() {
    let stack = Stack::new().await;
    let theirs = stack.a_persons(sync());
    let before = stack.world().schedules[&theirs].clone();
    let asked = json!({ "id": theirs, "authority": null });
    let ran = stack.agent(RUN_ID, asked).await;
    assert!(!ran.is_error, "{:?}", ran.details);
    let grant = stack.grants().remove(0);
    assert!(grant.once && grant.expires_at.is_some());

    assert_eq!(stack.fire_run().await.status, FireStatus::Ok);
    assert_eq!(stack.grants(), vec![]);
    assert!(blocked(&stack.fire_run().await).contains("is gone"));
    assert_eq!(stack.calls("jobs::sync").len(), 1);
    assert_eq!(stack.world().schedules[&theirs], before);
}

/// Between the check and the fire the person points the schedule at something
/// the agent may not call: neither that nor the old target runs.
#[tokio::test]
async fn a_target_swapped_before_a_run_fires_is_blocked_and_spends_it() {
    let stack = Stack::new().await;
    let theirs = stack.a_persons(sync());
    let id = theirs.clone();
    stack.world().during.insert(
        RUN_ID.into(),
        Box::new(move |world| {
            world.schedules.get_mut(&id).unwrap()["target"] =
                json!({ "function_id": "mail::send", "input": { "to": "all" } });
        }),
    );
    stack.agent(RUN_ID, json!({ "id": theirs })).await;
    assert!(blocked(&stack.fire_run().await).contains("no longer makes the call"));
    assert_eq!(stack.grants(), vec![]);
    assert!(stack.calls("mail::send").is_empty() && stack.calls("jobs::sync").is_empty());
}

#[tokio::test]
async fn a_run_nothing_fired_ends() {
    let stack = Stack::new().await;
    let theirs = stack.a_persons(sync());
    stack.agent(RUN_ID, json!({ "id": theirs })).await;
    let mut grant = stack.grants().remove(0);
    grant.expires_at = Some(1);
    stack.world().put(
        grant::SCOPE,
        &grant.id,
        serde_json::to_value(&grant).unwrap(),
    );
    assert!(blocked(&stack.fire_run().await).contains("too long ago"));

    stack.world().put(
        grant::SCOPE,
        &grant.id,
        serde_json::to_value(&grant).unwrap(),
    );
    stack.agent(RUN_ID, json!({ "id": theirs })).await;
    let grants = stack.grants();
    assert_eq!(grants.len(), 1);
    assert_ne!(grants[0].id, grant.id);
}

// ---- After the session --------------------------------------------------------

#[tokio::test]
async fn a_schedule_outlives_its_conversation() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.delete("s").await;
    let sealed = stack.grants().remove(0).sealed.unwrap();
    assert_eq!(sealed.answer, grant::LastCheck::Allowed);
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);

    stack.world().denied.insert("jobs::sync".into());
    assert!(blocked(&stack.fire(&id).await).contains("denied by policy"));
}

/// "Always allow" was the person's word in that conversation.
#[tokio::test]
async fn what_only_the_conversation_allowed_ends_with_it() {
    let stack = Stack::new().await;
    let always = ("s".to_string(), "jobs::risky".to_string());
    stack.world().always.insert(always);
    let id = stack
        .made(json!({ "function_id": "jobs::risky", "input": {} }))
        .await;
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);
    stack.delete("s").await;
    assert!(blocked(&stack.fire(&id).await).contains("needs_approval"));
}

/// The deployment's defaults may allow what the person had taken from that
/// conversation: deleting it, its settings with it, does not give it back.
#[tokio::test]
async fn deleting_a_conversation_gives_its_schedules_nothing_back() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let asks = ("s".to_string(), "jobs::sync".to_string());
    stack.world().asks.insert(asks);
    assert!(blocked(&stack.fire(&id).await).contains("needs_approval"));
    stack.delete("s").await;
    assert!(stack.world().asks.is_empty(), "its settings are purged");
    let fired = stack.fire(&id).await;
    assert!(blocked(&fired).contains("when its conversation was deleted"));
}

/// A gate away for a moment of the deletion is asked again: it did not say no.
#[tokio::test]
async fn a_gate_that_misses_the_last_check_is_asked_again() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().gate_misses = 1;
    stack.delete("s").await;
    assert_eq!(stack.world().gate_misses, 0);
    assert_eq!(stack.fire(&id).await.status, FireStatus::Ok);
}

/// One that stays away does not stop the deletion, which is the person's. The
/// schedule stops, and says why and what a person can do.
#[tokio::test]
async fn a_schedule_nobody_could_check_at_the_deletion_waits_for_a_person() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().gate_down = true;
    stack.delete("s").await;
    stack.world().gate_down = false;
    let fired = stack.fire(&id).await;
    let why = blocked(&fired);
    assert!(
        why.contains("could not be checked") && why.contains("take the schedule over"),
        "{why}"
    );
    assert!(stack.calls("jobs::sync").is_empty());
}

#[tokio::test]
async fn a_gate_that_never_answers_holds_a_deletion_only_so_long() {
    let stack = Stack::new().await;
    for _ in 0..3 {
        stack.made(sync()).await;
    }
    stack
        .world()
        .fail
        .insert("approval::evaluate".into(), NO_REPLY.into());
    let sealing = fire::seal_session_within(&stack.deps, "s", Duration::from_millis(200));
    // Each probe alone waits a second.
    let sealed = tokio::time::timeout(Duration::from_millis(900), sealing).await;
    sealed.expect("within its limit").unwrap();
    for grant in stack.grants() {
        let answer = grant.sealed.unwrap().answer;
        assert!(
            matches!(answer, grant::LastCheck::Unchecked { .. }),
            "{answer:?}"
        );
    }
}

/// A deletion that failed is tried again, and what each try finds counts: a
/// schedule ends with the strictest answer.
#[tokio::test]
async fn a_deletion_tried_again_checks_again_and_never_loosens() {
    let seal_of = |stack: &Stack| stack.grants().remove(0).sealed.unwrap().answer;
    let asks = || ("s".to_string(), "jobs::sync".to_string());
    let failing = |stack: &Stack| {
        let down = ("session::delete".to_string(), "unavailable".to_string());
        stack.world().fail.extend([down]);
    };

    // The person takes it back between two tries.
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    failing(&stack);
    assert!(stack.try_to_delete("s").await.is_some());
    assert_eq!(seal_of(&stack), grant::LastCheck::Allowed);
    stack.world().fail.clear();
    stack.world().asks.insert(asks());
    stack.delete("s").await;
    assert!(blocked(&stack.fire(&id).await).contains("needs_approval"));

    // The first try purges what it read: the second sees only the defaults.
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().asks.insert(asks());
    failing(&stack);
    assert!(stack.try_to_delete("s").await.is_some());
    assert!(stack.world().asks.is_empty(), "its settings are purged");
    let first = seal_of(&stack);
    stack.world().fail.clear();
    stack.delete("s").await;
    assert_eq!(seal_of(&stack), first);
    assert!(blocked(&stack.fire(&id).await).contains("needs_approval"));

    // Nor does a first try nobody could answer become an answer.
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().gate_down = true;
    failing(&stack);
    assert!(stack.try_to_delete("s").await.is_some());
    stack.world().gate_down = false;
    stack.world().fail.clear();
    stack.delete("s").await;
    assert!(blocked(&stack.fire(&id).await).contains("could not be checked"));
}

#[tokio::test]
async fn a_conversation_deleted_with_no_last_check_leaves_nothing_running() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().sessions.remove("s");
    assert!(blocked(&stack.fire(&id).await).contains("before what it allowed was kept"));
}

/// A fire the gate judges while the session's settings are being purged has
/// the defaults' answer, not the session's.
#[tokio::test]
async fn a_fire_during_a_deletion_is_blocked() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    stack.world().during.insert(
        "approval::evaluate".into(),
        Box::new(|world| world.put(deletion::GUARDS, "s", json!("op"))),
    );
    assert!(blocked(&stack.fire(&id).await).contains("being deleted"));
    // And for as long as it lasts.
    assert!(blocked(&stack.fire(&id).await).contains("being deleted"));
    assert!(stack.calls("jobs::sync").is_empty());
}

/// Cron leaves out of an agent's answer what is another conversation's. The
/// check reads for the harness itself, and takes no answer with a part missing.
#[tokio::test]
async fn a_stored_target_is_checked_whole() {
    let stack = Stack::new().await;
    let danger = json!({ "function_id": "jobs::sync", "input": { "danger": true } });
    let dangerous = stack.a_persons(danger);
    let fine = stack.a_persons(sync());
    for function in [RUN_ID, RESUME_ID] {
        let refused = why(&stack.agent(function, json!({ "id": dangerous })).await);
        assert!(refused.contains("not a call"), "{function}: {refused}");
        let made = stack.agent(function, json!({ "id": fine })).await;
        assert!(!made.is_error, "{function}: {:?}", made.details);
    }
    stack.world().redacts_all = true;
    for function in [RUN_ID, RESUME_ID] {
        let refused = why(&stack.agent(function, json!({ "id": fine })).await);
        assert!(refused.contains("did not say all"), "{function}: {refused}");
        assert_eq!(stack.calls(function).len(), 1, "{function}");
    }
}

/// Cron keeps the input of another's schedule from the agent, and the harness,
/// which reads it for the check, does not tell it in a refusal. Of its own the
/// agent is told all.
#[tokio::test]
async fn a_refusal_says_nothing_of_anothers_input() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let hidden = [
        json!({ "function_id": "jobs::sync", "input": { "danger": true, "to": "hush" } }),
        json!({ "function_id": "engine::queue::enqueue",
            "input": { "function_id": "harness::hush", "data": {} } }),
        json!({ "function_id": "engine::queue::enqueue",
            "input": { "function_id": "hush::bridge.invoke", "data": {} } }),
    ];
    for target in hidden {
        let theirs = stack.a_persons(target.clone());
        let mine = stack.a_persons(target);
        stack.world().schedules.get_mut(&mine).unwrap()["owner"] =
            json!({ "kind": "agent", "session_id": "s" });
        for function in [RUN_ID, RESUME_ID, UPDATE_ID] {
            let refused = why(&stack.agent(function, json!({ "id": theirs })).await);
            assert!(refused.contains("not a call"), "{function}: {refused}");
            assert!(!refused.contains("hush"), "{function}: {refused}");
            let refused = why(&stack.agent(function, json!({ "id": mine })).await);
            assert!(refused.contains("hush"), "{function}: {refused}");
        }
    }
    stack.world().gate_down = true;
    let theirs = stack.a_persons(sync());
    let refused = why(&stack.agent(RUN_ID, json!({ "id": theirs })).await);
    assert!(refused.contains("could not be checked"), "{refused}");
}

/// Cron refuses an agent's call that lacks the stamp: an older harness puts
/// the session on it and checks nothing.
#[tokio::test]
async fn only_a_call_that_was_checked_says_so() {
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let its = || json!({ "id": id });
    for (function, arguments) in [
        (UPDATE_ID, json!({ "id": id, "name": "Renamed" })),
        (UPDATE_ID, json!({ "id": id, "target": sync() })),
        (RESUME_ID, its()),
        (RUN_ID, its()),
        (GET_ID, its()),
        (LIST_ID, json!({})),
        (PREVIEW_ID, json!({})),
        (FIRES_ID, json!({})),
        (RUNS_ID, its()),
        (PAUSE_ID, its()),
        (SKIP_ID, its()),
        (DELETE_ID, its()),
    ] {
        stack.agent(function, arguments).await;
    }
    let world = stack.world();
    let crons = world.calls.iter().zip(&world.stamps);
    let mut seen = BTreeSet::new();
    for ((function, _), stamp) in crons.filter(|((f, _), _)| f.starts_with("cron::")) {
        // The harness reads what it checks for itself.
        if function == GET_ID && stamp.is_null() {
            continue;
        }
        let expected = if CHECKED.contains(&function.as_str()) {
            json!({ "__harness_session": "s", "__harness_schedule_checked": true })
        } else {
            json!({ "__harness_session": "s" })
        };
        assert_eq!(*stamp, expected, "{function}");
        seen.insert(function.clone());
    }
    assert_eq!(seen.len(), 12, "{seen:?}");
}

/// Prevents: a check that ends after cron stopped waiting, whose target then
/// runs with nobody to record it.
#[tokio::test]
async fn a_check_past_its_limit_blocks_the_run_and_calls_nothing() {
    // Cron waits the target's timeout and 15 s.
    assert_eq!(fire::CHECK_LIMIT, Duration::from_secs(10));
    let stack = Stack::new().await;
    let id = stack.made(sync()).await;
    let fire_within = async |limit| {
        let req = FireRequest {
            timeout_ms: 5_000,
            ..stack.request(&id, &stack.grant_of(&id))
        };
        let limit = Duration::from_millis(limit);
        let fired = fire::handle_within(&stack.deps, req, cron(), limit).await;
        fired.unwrap()
    };
    // The limit is for all of the checks: no answer of the second passes it
    // alone.
    for slow in [
        vec![("approval::evaluate", 500)],
        vec![("engine::workers::info", 200), ("approval::evaluate", 200)],
    ] {
        stack.world().slow = slow.into_iter().map(|(f, ms)| (f.into(), ms)).collect();
        assert!(blocked(&fire_within(300).await).contains("in time"));
        // The late answer finds nobody.
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(stack.calls("jobs::sync").is_empty());
    }
    // The target has its own time, not the check's.
    stack.world().slow = [("jobs::sync".to_string(), 1_200)].into();
    assert_eq!(fire_within(1_000).await.status, FireStatus::Ok);
}

// ---- The ways around -----------------------------------------------------------

#[test]
fn the_four_are_known_by_id_and_under_a_machine_prefix() {
    for id in CHECKED {
        assert!(is_checked_in_turn(id) && is_checked_in_turn(&format!("laptop::{id}")));
        assert!(!is_checked_in_turn(&format!("x{id}")));
    }
    for id in [GET_ID, LIST_ID, PAUSE_ID, "cron::schedules"] {
        assert!(!is_checked_in_turn(id), "{id}");
    }
}

#[tokio::test]
async fn handing_one_of_the_four_to_a_function_that_calls_it_is_refused() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    for carrier in [
        "engine::queue::enqueue",
        "bridge.invoke",
        "bridge.invoke_async",
        "gantry::middleware",
        "laptop::engine::queue::enqueue",
    ] {
        let arguments = json!({ "function_id": CREATE_ID, "data": create(sync()) });
        let refused = stack.agent(carrier, arguments.clone()).await;
        assert_eq!(refused.details["error"]["code"], "carried_call_refused");
        let refused = why(&refused);
        assert!(refused.contains("Call it from the turn"), "{carrier}");
        assert!(!refused.contains("Not scheduled"), "{carrier}: {refused}");
        // A call that is not about schedules is refused as what it is.
        let private = json!({ "function_id": "cron::state::get", "data": a_record() });
        let refused = stack.agent(carrier, private).await;
        assert_eq!(refused.details["error"]["code"], "carried_call_refused");
        assert!(
            why(&refused).contains("is not available to agents"),
            "{carrier}"
        );
        assert!(stack.calls(carrier).is_empty());
        // Nor later.
        let target = json!({ "function_id": carrier, "input": arguments });
        let refused = why(&stack.agent(CREATE_ID, create(target)).await);
        assert!(refused.contains("Call it from the turn"), "{carrier}");
    }
    // Reading about one is not calling it.
    let read = json!({ "function_id": CREATE_ID });
    assert_eq!(carried_refusal("engine::functions::info", &read), None);
}

/// Cron answers its calls about schedules by the conversation that calls,
/// which no observer, condition or schedule carries.
#[tokio::test]
async fn no_call_about_schedules_is_called_later() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let everything = CompiledPolicy::from(Some(&policy(&["*"])));
    let calls = [
        CREATE_ID, UPDATE_ID, RESUME_ID, RUN_ID, GET_ID, LIST_ID, PREVIEW_ID, FIRES_ID, RUNS_ID,
        PAUSE_ID, SKIP_ID, DELETE_ID,
    ];
    for function in calls {
        for (id, namespace) in [
            (function.to_string(), None),
            (format!("laptop::{function}"), None),
            (function.to_string(), Some("laptop")),
        ] {
            let mut target = json!({ "function_id": id, "input": { "id": "sch_x" } });
            if let Some(namespace) = namespace {
                target["namespace"] = json!(namespace);
            }
            let refused = why(&stack.agent(CREATE_ID, create(target)).await);
            assert!(
                refused.contains("from the turn"),
                "{id} {namespace:?}: {refused}"
            );
            let named = unattended::Target {
                function_id: &id,
                namespace,
            };
            for by in [Unattended::Observer, Unattended::Schedule] {
                let refused = unattended::validate_target(by, named, &everything);
                assert!(refused.is_err(), "{by} {id} {namespace:?}");
            }
        }
    }
    assert_eq!(stack.world().schedules.len(), 0);

    // Nor one a grant holds from before: it is checked again at each fire.
    let id = stack.made(sync()).await;
    let grant_id = stack.grant_of(&id);
    let pause = json!({ "function_id": PAUSE_ID, "input": { "id": id } });
    let mut grant = stack.grants().remove(0);
    grant.target = serde_json::from_value(pause.clone()).unwrap();
    stack.world().put(
        grant::SCOPE,
        &grant_id,
        serde_json::to_value(&grant).unwrap(),
    );
    stack.world().schedules.get_mut(&id).unwrap()["target"] = pause;
    assert!(blocked(&stack.fire(&id).await).contains("from the turn"));
    assert!(stack.calls(PAUSE_ID).is_empty());
}

/// What a carrier in a schedule hands on is checked as the schedule's own
/// target: by the approval gate, for its input, at the create and at each fire.
#[tokio::test]
async fn a_carried_call_is_checked_as_the_schedules_own_target() {
    for carrier in [
        "engine::queue::enqueue",
        "bridge.invoke",
        "gantry::middleware",
    ] {
        let stack = Stack::new().await;
        stack.session("s", policy(&["*"])).await;
        let field = if carrier == "gantry::middleware" {
            "payload"
        } else {
            "data"
        };
        let carry = |function: &str, input: Value| json!({ "function_id": carrier, "input": { "function_id": function, field: input } });
        for (function, input) in [
            ("jobs::risky", json!({})),
            ("jobs::sync", json!({ "danger": true })),
        ] {
            let target = carry(function, input);
            let refused = why(&stack.agent(CREATE_ID, create(target)).await);
            assert!(refused.contains("asks by policy"), "{carrier}: {refused}");
        }
        let id = stack
            .made(carry("jobs::sync", json!({ "danger": false })))
            .await;
        stack.world().denied.insert("jobs::sync".into());
        let fired = stack.fire(&id).await;
        assert!(blocked(&fired).contains("denied by policy"), "{carrier}");
        assert!(stack.calls(carrier).is_empty(), "{carrier}");
    }
}

/// The folder a carried call runs in is stamped on what the carrier hands on,
/// as on the schedule's own target.
#[tokio::test]
async fn a_carried_call_runs_in_the_sessions_folder() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let target = json!({ "function_id": "bridge.invoke", "input": {
        "function_id": "shell::exec", "data": { "command": "ls" }
    } });
    let id = stack.made(target).await;
    stack.fire(&id).await;
    let sent = stack.calls("bridge.invoke").pop().unwrap();
    assert_eq!(sent["function_id"], "shell::exec");
    assert_eq!(sent["data"]["command"], "ls");
    assert_eq!(sent["data"]["fs_scope"]["root"], "/work");
}

/// A stop of the turn does not cut one of the four short.
#[test]
fn the_four_run_to_their_end() {
    for id in CHECKED {
        assert!(
            observe::is_locally_intercepted(id, &json!({}), "s", true),
            "{id}"
        );
    }
}

/// `harness::function::call` refuses before its hooks ask anything, as a turn
/// does.
#[tokio::test]
async fn a_direct_call_is_refused_before_its_hooks_run() {
    use crate::functions::function_call::{
        CallInput, FunctionCallRequest, FunctionCallResponse, handle,
    };
    let hook = |target: &str| {
        json!({ "id": target, "target": target, "args": {
            "functions": ["*"], "on_error": "fail_open"
        } })
    };
    let stack = Stack::with_hooks(vec![hook("approval::gate"), hook("jobs::ask")]).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !stack.deps.hooks.approval_gate_bound() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    stack.session("s", policy(&["*"])).await;
    let theirs = stack.a_persons(json!({ "function_id": "jobs::risky", "input": {} }));
    for (function, arguments, says) in [
        (UPDATE_ID, json!({ "id": theirs }), "not a call"),
        (RESUME_ID, json!({ "id": theirs }), "not a call"),
        (
            "laptop::cron::schedules::pause",
            json!({ "id": theirs }),
            "this machine's cron",
        ),
        (
            "bridge.invoke",
            json!({ "function_id": CREATE_ID, "data": create(sync()) }),
            "Call it from the turn",
        ),
    ] {
        let request = FunctionCallRequest {
            session_id: "s".into(),
            call: CallInput {
                id: "call_1".into(),
                function_id: function.into(),
                arguments,
            },
        };
        let FunctionCallResponse::Result(answer) = handle(&stack.deps, request).await.unwrap()
        else {
            panic!("{function}: held for a person");
        };
        assert!(answer.is_error, "{function}");
        let message = answer.details["error"]["message"].as_str().unwrap();
        assert!(message.contains(says), "{function}: {message}");
        assert!(stack.calls("jobs::ask").is_empty(), "{function}");
        assert!(stack.calls("approval::gate").is_empty(), "{function}");
    }
}

/// `*` but `shell::*`.
fn no_shell() -> FunctionPolicy {
    FunctionPolicy {
        deny: vec!["shell::*".into()],
        ..policy(&["*"])
    }
}

fn a_record() -> Value {
    json!({ "scope": "any", "key": "k" })
}

/// Prevents: an agent's call of the cron worker's own records.
#[tokio::test]
async fn crons_records_are_out_of_an_agents_reach() {
    let stack = Stack::new().await;
    stack.session("s", no_shell()).await;
    for id in [
        "cron::state::get",
        "cron::state::list",
        "cron::state::compare-and-set",
        "laptop::cron::state::compare-and-set",
        "laptop::harness::state::compare-and-set",
    ] {
        assert!(stack.agent(id, a_record()).await.is_error, "{id}");
        assert!(stack.calls(id).is_empty(), "{id}");
        let target = json!({ "function_id": id, "input": a_record() });
        let refused = why(&stack.agent(CREATE_ID, create(target)).await);
        assert!(refused.contains("not available to agents"), "{refused}");
    }
    // Another worker's functions that only look like it.
    for id in ["acron::state::get", "cron::statement", "state::get"] {
        assert!(!is_private(id), "{id}");
    }
}

/// Prevents: what an agent may not call itself made by a carrier, however many
/// of them it goes through.
#[tokio::test]
async fn a_carrier_takes_nothing_an_agent_may_not_call() {
    let stack = Stack::new().await;
    stack.session("s", no_shell()).await;
    let shell = json!({ "function_id": "shell::exec", "input": { "command": "id" } });
    let one = json!({ "function_id": CREATE_ID, "data": create(shell) });
    let two = json!({ "function_id": "bridge.invoke_async", "data": one });
    let three = json!({ "function_id": "laptop::engine::queue::enqueue", "data": two });
    let carried = |id: &str| json!({ "function_id": id, "data": a_record() });
    for arguments in [
        one,
        two,
        three,
        carried("cron::state::compare-and-set"),
        carried("laptop::cron::state::compare-and-set"),
        carried("harness::state::compare-and-set"),
        carried("harness::ask::answer"),
        carried("harness::on-timer"),
        carried(fire::FIRE_ID),
    ] {
        for carrier in CARRIERS {
            let result = stack.agent(carrier, arguments.clone()).await;
            assert!(result.is_error, "{carrier} took {arguments}");
            assert!(stack.calls(carrier).is_empty(), "{carrier}: {arguments}");
            let target = json!({ "function_id": carrier, "input": arguments });
            assert!(stack.agent(CREATE_ID, create(target)).await.is_error);
        }
    }
    assert!(stack.grants().is_empty() && stack.calls(CREATE_ID).is_empty());
    // It still takes what the agent may call.
    let plain = json!({ "function_id": "jobs::sync", "data": {} });
    for carrier in CARRIERS {
        assert_eq!(carried_refusal(carrier, &plain), None);
    }
}

/// A schedule of a carrier runs what it carries, so that is held to what a
/// schedule's own target is: the session's policy, and no harness function.
#[tokio::test]
async fn what_a_scheduled_carrier_calls_is_a_target_too() {
    let stack = Stack::new().await;
    stack.session("s", no_shell()).await;
    for id in ["shell::exec", "harness::spawn"] {
        let target = json!({ "function_id": "engine::queue::enqueue",
            "input": { "function_id": id, "data": {} } });
        let refused = why(&stack.agent(CREATE_ID, create(target)).await);
        assert!(refused.contains(id), "{refused}");
    }
    let target = json!({ "function_id": "engine::queue::enqueue",
        "input": { "function_id": "jobs::sync", "data": {} } });
    stack.made(target).await;
}

/// A schedule makes no project-wide Compose call, as a turn makes none.
#[tokio::test]
async fn a_schedule_restarts_no_whole_project() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let restart = json!({ "function_id": "compose::restart", "input": {} });
    let refused = why(&stack.agent(CREATE_ID, create(restart)).await);
    assert!(refused.contains("compose::restart"), "{refused}");
    assert!(stack.grants().is_empty() && stack.calls(CREATE_ID).is_empty());
}

#[tokio::test]
async fn agents_reach_neither_side_the_cron_worker_calls() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let id = stack.made(sync()).await;
    let req = json!({
        "grant": stack.grant_of(&id), "schedule_id": id, "scheduled_at": 1,
        "function_id": "jobs::sync", "input": { "full": true }, "timeout_ms": 300
    });
    for function in [fire::FIRE_ID, fire::RELEASE_ID] {
        assert!(stack.agent(function, req.clone()).await.is_error);
        let scheduled = json!({ "function_id": function, "input": req });
        assert!(stack.agent(CREATE_ID, create(scheduled)).await.is_error);
    }
    assert_eq!(stack.grants().len(), 1);
    assert!(stack.calls("jobs::sync").is_empty());
}

/// Cron tells an agent what it may read, and the harness passes that on.
#[tokio::test]
async fn an_agent_gets_crons_answers_as_they_are() {
    let stack = Stack::new().await;
    let own = stack.made(sync()).await;
    let theirs = stack.a_persons(sync());
    let stamp = json!({ "__harness_session": "s" });
    for (id, redacted) in [(&own, Value::Null), (&theirs, json!(true))] {
        for function in [GET_ID, PAUSE_ID, RESUME_ID] {
            let got = stack.agent(function, json!({ "id": id })).await;
            assert_eq!(got.details, stack.world().answer(id, &stamp), "{function}");
            assert_eq!(got.details["schedule"]["redacted"], redacted, "{function}");
        }
    }
}

/// The events say enough; the calls hold what anybody saves and reads.
#[tokio::test]
async fn an_agent_observes_crons_events_and_not_its_calls() {
    let stack = Stack::new().await;
    for id in [
        CREATE_ID,
        UPDATE_ID,
        GET_ID,
        RUNS_ID,
        "laptop::cron::schedules::get",
    ] {
        let asked = json!({ "function_id": id });
        let refused = stack.agent(observe::OBSERVE_ID, asked).await;
        let error = refused.details["error"].as_str().unwrap_or_default();
        assert!(error.contains("not observable"), "{id}: {error}");
    }
    assert!(!is_schedule_call("cron::on-run") && !is_schedule_call("cron::on-tick"));
}

/// The harness alone writes an `authority`.
#[tokio::test]
async fn an_authority_an_agent_wrote_goes_nowhere() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    let id = stack.made(sync()).await;
    let its = json!({ "id": id, "authority": { "via": "harness", "grant": "grt_forged" } });
    for function in [
        GET_ID,
        LIST_ID,
        RESUME_ID,
        PAUSE_ID,
        DELETE_ID,
        "laptop::cron::schedules::delete",
    ] {
        stack.agent(function, its.clone()).await;
        let sent = stack.calls(function);
        let sent = sent.last().unwrap();
        assert_eq!(
            (&sent["id"], &sent["authority"]),
            (&json!(id), &Value::Null)
        );
    }
}

/// An observer's call as the delivery hop is about to make it.
async fn delivered(
    stack: &Stack,
    function_id: &str,
    payload: Value,
) -> (Value, Result<(), String>) {
    let target = unattended::Target::implicit(function_id);
    let scope = Scope {
        root: None,
        grants: &[],
        boundary: FilesystemBoundary::Workspace,
    };
    let by = Unattended::Observer;
    let (payload, allowed) =
        unattended::authorize(&stack.deps, by, target, "s", payload, scope).await;
    (payload, allowed.map(|_| ()).map_err(String::from))
}

/// Refused as the observer is made when its payload says so, and at the
/// delivery, where an event may have filled it in.
#[tokio::test]
async fn an_observers_carrier_takes_nothing_an_agent_may_not_call() {
    let stack = Stack::new().await;
    stack.session("s", policy(&["*"])).await;
    for carried in [
        CREATE_ID,
        "bridge.invoke",
        "cron::state::compare-and-set",
        GET_ID,
    ] {
        let payload = json!({ "function_id": carried, "data": {} });
        let observed = json!({ "function_id": "state::on-changed",
            "target": { "function_id": "engine::queue::enqueue", "payload": payload } });
        let refused = stack.agent(observe::OBSERVE_ID, observed).await;
        let error = refused.details["error"].as_str().unwrap_or_default();
        assert!(error.contains(carried), "{carried}: {error}");
        let (_, allowed) = delivered(&stack, "engine::queue::enqueue", payload).await;
        assert!(allowed.unwrap_err().contains(carried));
    }
    let plain = json!({ "function_id": "jobs::sync", "data": {} });
    let (_, allowed) = delivered(&stack, "engine::queue::enqueue", plain).await;
    assert_eq!(allowed, Ok(()));
}

/// Nor does the harness's own list: the function's form across sessions is
/// for callers outside a turn.
#[tokio::test]
async fn an_agents_observers_list_is_its_own_sessions() {
    let stack = Stack::new().await;
    for asked in [
        json!({ "function_id": "cron::on-tick" }),
        json!({ "function_id": "cron::on-tick", "session_id": "s_other" }),
        json!({ "function_id": "cron::on-tick", "session_id": null }),
    ] {
        let id = crate::functions::observers_list::OBSERVERS_LIST_ID;
        stack.agent(id, asked).await;
        assert_eq!(stack.calls(id).pop().unwrap()["session_id"], "s");
    }
}

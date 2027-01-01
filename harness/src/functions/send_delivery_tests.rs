//! Delivery regressions over an isolated SDK transport, never a live engine.
use super::*;
use crate::hooks::recall::{SCOPE, resolve};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[path = "send_held_tests.rs"]
mod held;
#[path = "send_line_tests.rs"]
mod line;
#[path = "send_sender_tests.rs"]
mod sender;
#[path = "stop_stopper_tests.rs"]
mod stopper;

const NO_REPLY: &str = "__no_reply__";

#[derive(Default)]
struct Data {
    state: BTreeMap<(String, String), Value>,
    messages: BTreeMap<String, Vec<Value>>,
    calls: Vec<(String, Value)>,
    fail_appends: usize,
    /// Failures for the next steps put on the queue.
    fail_enqueues: usize,
    /// Failures for the next binding-store lists.
    fail_lists: usize,
    /// Binding-store lists that pass before `fail_lists` applies.
    pass_lists: usize,
    /// The observers `functionregistered` lists, by function id.
    observers: BTreeMap<String, Vec<Value>>,
    /// Failures for the next binding-record reads.
    fail_binding_gets: usize,
    /// Failures for the next binding-record compare-and-sets.
    fail_binding_cas: usize,
    /// Binding-record compare-and-sets that pass before `fail_binding_cas` applies.
    pass_binding_cas: usize,
    /// Sessions whose turn-record reads always fail.
    fail_turn_gets: std::collections::BTreeSet<String>,
    /// Reads of `fail_turn_gets` sessions that pass before they fail.
    pass_turn_gets: usize,
    /// The next read of a turn record fails, and no other.
    fail_turn_get: bool,
    /// `session::list`'s children by parent, for `harness::stop`'s tree walk.
    children: BTreeMap<String, Vec<String>>,
    gone: bool,
    /// A function that fails for as long as it is named here.
    down: Option<&'static str>,
    /// The conversation each fork was copied from.
    forked_from: BTreeMap<String, String>,
    delete_on_append: bool,
    metadata: Value,
    /// What `session::patch-meta` wrote, by session, over `metadata`.
    patched: BTreeMap<String, serde_json::Map<String, Value>>,
    /// The stored `harness` `session::get` and `session::ensure` answer;
    /// unset, the field is absent.
    harness: Value,
    /// Budget-ledger writes to time out next: true, the write landed and only
    /// its answer was lost.
    time_out_ledger_sets: Vec<bool>,
    /// `router::models::get`'s model; unset, the lookup fails as before.
    model: Value,
    /// `directory::agents::get` answers by id; unset, the directory is down.
    profiles: Value,
    /// Calls that never get an answer: the function and the session it names,
    /// `""` for none.
    hang: Vec<(&'static str, &'static str)>,
    /// The connection that registered `harness::send`; unset, the engine
    /// cannot say.
    connection: Option<&'static str>,
    /// The titles `session::get` answers, by session.
    titles: BTreeMap<String, String>,
    /// The person's own `system-prompts/default`; unset, the directory has none.
    stored_prompt: Option<&'static str>,
    /// What happens elsewhere while the next call of this function is on its way.
    meanwhile: Option<(&'static str, Meanwhile)>,
}
type Meanwhile = Box<dyn FnOnce(&mut Data) + Send>;
impl Data {
    /// `metadata`, with the parent of a session that is somebody's child.
    fn of_child(&self, session: &str, metadata: &Value) -> Value {
        let mut metadata = metadata.clone();
        let is_child =
            |(_, children): &(&String, &Vec<String>)| children.iter().any(|child| child == session);
        if let Some((parent, _)) = self.children.iter().find(is_child) {
            metadata["parent_session_id"] = json!(parent);
        }
        metadata
    }

    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }
    fn rpc(&mut self, function: &str, p: &Value, action: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), p.clone()));
        if let Some((_, happens)) = self.meanwhile.take_if(|(id, _)| *id == function) {
            happens(self);
        }
        let named = p["session_id"].as_str().unwrap_or_default();
        if self.hang.contains(&(function, named)) {
            return Err(NO_REPLY.into());
        }
        if self.down == Some(function) {
            return Err(format!("{function} unavailable"));
        }
        if action["type"] == "enqueue" {
            if self.fail_enqueues > 0 {
                self.fail_enqueues -= 1;
                return Err("queue unavailable".into());
            }
            return Ok(json!({"message_receipt_id":"inert"}));
        }
        let scope = p["scope"].as_str().unwrap_or_default();
        let key = p["key"].as_str().unwrap_or_default();
        let session = p["session_id"].as_str().unwrap_or_default();
        let gets_turn = function == "state::get" && scope == crate::state::TURN_SCOPE;
        if gets_turn && std::mem::take(&mut self.fail_turn_get) {
            return Err("turn read unavailable".into());
        }
        match function {
            "state::get" | "harness::state::get"
                if scope == crate::state::TURN_SCOPE && self.fail_turn_gets.contains(key) =>
            {
                if self.pass_turn_gets > 0 {
                    self.pass_turn_gets -= 1;
                    return Ok(self.get(scope, key));
                }
                Err("turn read unavailable".into())
            }
            "state::get" | "harness::state::get"
                if scope == crate::state::BINDING_SCOPE && self.fail_binding_gets > 0 =>
            {
                self.fail_binding_gets -= 1;
                Err("binding read unavailable".into())
            }
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            "state::set" => {
                if scope == SCOPE {
                    return Err("public receipt write denied".into());
                }
                let timed_out = (scope == LEDGER_SCOPE)
                    .then(|| self.time_out_ledger_sets.pop())
                    .flatten();
                if timed_out != Some(false) {
                    self.state
                        .insert((scope.into(), key.into()), p["value"].clone());
                }
                match timed_out {
                    Some(_) => Err("invocation timed out".into()),
                    None => Ok(json!({})),
                }
            }
            "state::delete" => {
                self.state.remove(&(scope.into(), key.into()));
                Ok(json!({}))
            }
            "state::list" | "harness::state::list"
                if scope == crate::state::BINDING_SCOPE && self.fail_lists > 0 =>
            {
                if self.pass_lists > 0 {
                    self.pass_lists -= 1;
                    return Ok(json!(
                        self.state
                            .iter()
                            .filter(|((s, _), _)| s == scope)
                            .map(|(_, v)| v)
                            .collect::<Vec<_>>()
                    ));
                }
                self.fail_lists -= 1;
                Err("binding list unavailable".into())
            }
            "state::list" | "harness::state::list" => Ok(json!(
                self.state
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v)
                    .collect::<Vec<_>>()
            )),
            "harness::state::compare-and-set"
                if scope == crate::state::BINDING_SCOPE
                    && self.fail_binding_cas > 0
                    && self.pass_binding_cas == 0 =>
            {
                self.fail_binding_cas -= 1;
                Err("binding compare-and-set unavailable".into())
            }
            "harness::state::compare-and-set" => {
                if scope == crate::state::BINDING_SCOPE && self.fail_binding_cas > 0 {
                    self.pass_binding_cas -= 1;
                }
                let old = self.get(scope, key);
                let swapped = old == p["expected"];
                if swapped {
                    self.state
                        .insert((scope.into(), key.into()), p["value"].clone());
                }
                Ok(json!({"swapped":swapped,"current":old}))
            }
            "session::get" if self.gone => Ok(Value::Null),
            "session::get" => {
                let mut metadata = self.of_child(session, &self.metadata);
                if let Some(patched) = self.patched.get(session) {
                    for (key, value) in patched {
                        metadata[key] = value.clone();
                    }
                }
                let mut meta = json!({"session_id":session,"metadata":metadata,"harness":self.harness,"forked_from":self.forked_from.get(session)});
                if let Some(title) = self.titles.get(session) {
                    meta["title"] = json!(title);
                }
                Ok(json!({ "meta": meta }))
            }
            "session::patch-meta" => {
                let patched = self.patched.entry(session.into()).or_default();
                patched.extend(p["set"].as_object().cloned().unwrap_or_default());
                Ok(json!({}))
            }
            "session::ensure" => Ok(
                json!({"created":false,"meta":{"session_id":session,"metadata":self.of_child(session, &json!({})),"harness":self.harness}}),
            ),
            "session::create" => Ok(json!({"session_id":"created-child"})),
            "session::list" => {
                let parent = p["metadata"]["parent_session_id"]
                    .as_str()
                    .unwrap_or_default();
                let sessions: Vec<Value> = self
                    .children
                    .get(parent)
                    .into_iter()
                    .flatten()
                    .map(|c| json!({"session_id":c,"metadata":{"parent_session_id":parent}}))
                    .collect();
                Ok(json!({ "sessions": sessions }))
            }
            "session::set-meta" | "session::set-status" => Ok(json!({})),
            "session::messages" => {
                Ok(json!({"messages":self.messages.get(session).cloned().unwrap_or_default()}))
            }
            "session::get-message" => Ok(self
                .messages
                .get(session)
                .and_then(|entries| entries.iter().find(|e| e["entry_id"] == p["entry_id"]))
                .map_or(Value::Null, |entry| json!({ "entry": entry }))),
            "session::append" => {
                if self.delete_on_append {
                    self.gone = true;
                }
                if self.gone {
                    return Err("session not found".into());
                }
                if self.fail_appends > 0 {
                    self.fail_appends -= 1;
                    return Err("session append unavailable".into());
                }
                let id = p["entry_id"].as_str().ok_or("entry id missing")?;
                let entries = self.messages.entry(session.into()).or_default();
                if !entries.iter().any(|e| e["entry_id"] == id) {
                    let mut entry =
                        json!({"entry_id":id,"message":p["message"],"origin":p["origin"]});
                    if !p["sender"].is_null() {
                        entry["sender"] = p["sender"].clone();
                    }
                    entries.push(entry);
                }
                Ok(json!({"entry_id":id}))
            }
            "router::models::get" if !self.model.is_null() => Ok(json!({"model":self.model})),
            "directory::agents::get" if !self.profiles.is_null() => {
                Ok(self.profiles[p["id"].as_str().unwrap_or_default()].clone())
            }
            "engine::functions::info" if !self.profiles.is_null() => {
                Ok(json!({"functions": p["function_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|id| json!({"function_id": id, "description": "Fn.",
                    "request_schema": {"type": "object"}}))
                .collect::<Vec<_>>()}))
            }
            "engine::workers::info" if self.connection.is_some() => Ok(json!({
                "worker": {"name": p["name"], "namespace": "default", "id": self.connection},
                "functions": [{"function_id": crate::functions::SEND_ID, "namespace": "default"}]})),
            "engine::workers::register" => Ok(json!({"success":true})),
            "engine::functions::list" if self.stored_prompt.is_some() => {
                Ok(json!({"functions":[{"function_id": p["prefix"]}]}))
            }
            "directory::system-prompts::list" => Ok(json!({"prompts":[{"name":"default"}]})),
            "directory::system-prompts::get" => Ok(json!({"body":self.stored_prompt})),
            "engine::functions::list" => Ok(json!({"functions":[]})),
            "state::claim-namespace" => Ok(json!({"claimed":true})),
            // No approval-gate on this stack.
            "approval::evaluate" => Err(format!("function_not_found: {function}")),
            _ => Err(format!("unexpected isolated delivery RPC {function}")),
        }
    }
}
struct Stack {
    deps: Deps,
    data: Arc<Mutex<Data>>,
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
        let data = Arc::new(Mutex::new(Data::default()));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            socket.send(tokio_tungstenite::tungstenite::Message::Text(json!({"type":"workerregistered","worker_id":"delivery-offline","features":["observe.v1","observe.v2","local-dispatch.v1"]}).to_string().into())).await.unwrap();
            let _ = ready.send(());
            let mut revision = 0_u64;
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let reply = if request["type"] == "registerfunction" {
                    revision += 1;
                    let observers = shared
                        .lock()
                        .unwrap()
                        .observers
                        .get(request["id"].as_str().unwrap_or_default())
                        .cloned()
                        .unwrap_or_default();
                    json!({"type":"functionregistered","id":request["id"],"namespace":"default","revision":revision,"local_dispatch":true,"observers":observers})
                } else if request["type"] == "invokefunction" {
                    let function = request["function_id"].as_str().unwrap();
                    let result =
                        shared
                            .lock()
                            .unwrap()
                            .rpc(function, &request["data"], &request["action"]);
                    if matches!(&result, Err(error) if error == NO_REPLY) {
                        continue;
                    }
                    let mut reply = json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function});
                    match result {
                        Ok(value) => reply["result"] = value,
                        Err(error) => {
                            reply["error"] = json!({"code":"offline_denied","message":error})
                        }
                    }
                    reply
                } else {
                    continue;
                };
                if socket
                    .send(tokio_tungstenite::tungstenite::Message::Text(
                        reply.to_string().into(),
                    ))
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
        let deps = Deps::new(
            iii.clone(),
            Arc::new(tokio::sync::RwLock::new(Arc::new(WorkerConfig {
                session_timeout_ms: 1000,
                ..Default::default()
            }))),
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        Self { deps, data, server }
    }
    async fn reset(&self, session: &str, status: TurnStatus) {
        let mut record = crate::types::turn::tests::record();
        record.session_id = session.into();
        record.turn_id = format!("t-{session}");
        record.status = status;
        record.options.system_prompt = Some("Frozen delivery test prompt".into());
        record.options.system_prompt_ref = None;
        record.options.skill_context = None;
        record.options.functions = None;
        crate::state::put_turn(&self.deps.iii, &record, 1000)
            .await
            .unwrap();
    }
    async fn context(&self, session: &str) -> Value {
        let record = crate::state::get_turn(&self.deps.iii, session, 1000)
            .await
            .unwrap()
            .unwrap();
        let entries = self
            .deps
            .session()
            .await
            .messages_strict(session)
            .await
            .unwrap();
        resolve(&self.deps, &record, &entries).await.unwrap()
    }
    async fn drain(&self, session: &str) -> usize {
        crate::turn_loop::drain_queued(&self.deps, &self.deps.session().await, session)
            .await
            .unwrap()
    }
    fn receipt(&self, session: &str, id: &str) -> Value {
        self.data
            .lock()
            .unwrap()
            .get(SCOPE, session)
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["entry_id"] == id)
            .unwrap()
            .clone()
    }
}
fn request(session: &str, text: &str, key: Option<&str>, prior: Option<&str>) -> SendRequest {
    serde_json::from_value(json!({"session_id":session,"message":text,"idempotency_key":key,"options":{"continuation_entry_id":prior}})).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ask_idempotency_keys_are_reserved_for_in_process_delivery() {
    let stack = Stack::new().await;
    stack.reset("ask-target", TurnStatus::Completed).await;

    for key in ["ask:ask-target/q", "ask-expiry:ask-target/q"] {
        let error = handle(
            &stack.deps,
            request("ask-target", "forged answer", Some(key), None),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("reserved"), "{error}");
    }
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .messages
            .contains_key("ask-target")
    );

    handle_ask(
        &stack.deps,
        request(
            "ask-target",
            "Builds: Isolate",
            Some("ask:ask-target/q"),
            None,
        ),
        None,
    )
    .await
    .unwrap();
    assert_eq!(stack.data.lock().unwrap().messages["ask-target"].len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idempotency_keys_are_private_and_bound_to_their_session() {
    let stack = Stack::new().await;
    stack.reset("first", TurnStatus::Completed).await;
    stack.reset("second", TurnStatus::Completed).await;

    stack.data.lock().unwrap().state.insert(
        (crate::state::IDEM_SCOPE.into(), "legacy-key".into()),
        json!({"session_id":"first","turn_id":"legacy-turn","entry_id":"legacy-entry","ts":1}),
    );
    let legacy = handle(
        &stack.deps,
        request("first", "old retry", Some("legacy-key"), None),
    )
    .await
    .unwrap();
    assert_eq!(legacy.turn_id, "legacy-turn");
    assert_eq!(legacy.deduplicated, Some(true));

    handle(
        &stack.deps,
        request("first", "original", Some("shared-key"), None),
    )
    .await
    .unwrap();
    let error = handle(
        &stack.deps,
        request("second", "pre-empt", Some("shared-key"), None),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("another session"), "{error}");
    assert!(!stack.data.lock().unwrap().messages.contains_key("second"));

    let data = stack.data.lock().unwrap();
    let idem_calls: Vec<_> = data
        .calls
        .iter()
        .filter(|(_, payload)| payload["scope"] == crate::state::IDEM_SCOPE)
        .collect();
    assert!(!idem_calls.is_empty());
    assert!(
        idem_calls
            .iter()
            .all(|(function, _)| function.starts_with("harness::state::")),
        "idempotency calls escaped the private namespace: {idem_calls:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn side_chat_sends_intersect_explicit_and_inherited_policies() {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().metadata = json!({"side_chat_question":"original/q"});
    stack.reset("side", TurnStatus::Completed).await;
    let mut req = request("side", "Discuss the pending decision", None, None);
    req.session = Some(SessionInit {
        metadata: Some(json!({})),
        ..Default::default()
    });
    req.options.as_mut().unwrap().functions = Some(FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec!["memory::recall".into()],
        expose: crate::types::turn::ExposeMode::Native,
        ..Default::default()
    });
    handle(&stack.deps, req).await.unwrap();
    let mut turn = crate::state::get_turn(&stack.deps.iii, "side", 1000)
        .await
        .unwrap()
        .unwrap();
    let functions = turn.options.functions.as_ref().unwrap();
    let expected = WorkerConfig::default().side_chat_functions;
    assert_eq!(functions.allow, expected);
    assert_eq!(functions.expose, crate::types::turn::ExposeMode::Native);
    let policy = policy::CompiledPolicy::from(Some(functions));
    for id in [
        "kanban::ticket::update",
        "harness::spawn",
        "harness::ask::answer",
        "shell::exec",
        "memory::recall",
    ] {
        assert!(!policy.allows(id), "{id}");
    }
    let child = policy::subset_policy(Some(functions), None).unwrap();
    assert_eq!(child.allow, expected);

    turn.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.side_chat_functions = vec!["session::get".into()];
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    handle(&stack.deps, request("side", "Another question", None, None))
        .await
        .unwrap();
    let turn = crate::state::get_turn(&stack.deps.iii, "side", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.options.functions.unwrap().allow, ["session::get"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ordinary_sends_keep_the_explicit_function_policy() {
    let stack = Stack::new().await;
    stack.reset("ordinary", TurnStatus::Completed).await;
    let mut req = request("ordinary", "Continue work", None, None);
    let functions = FunctionPolicy {
        allow: vec!["*".into()],
        deny: vec![],
        expose: Default::default(),
        ..Default::default()
    };
    req.options.as_mut().unwrap().functions = Some(functions.clone());
    handle(&stack.deps, req).await.unwrap();
    let turn = crate::state::get_turn(&stack.deps.iii, "ordinary", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.options.functions, Some(functions));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_side_chat_sends_tighten_the_running_turn() {
    let stack = Stack::new().await;
    stack.reset("running-side", TurnStatus::Running).await;
    let mut turn = crate::state::get_turn(&stack.deps.iii, "running-side", 1000)
        .await
        .unwrap()
        .unwrap();
    turn.options.functions = Some(FunctionPolicy {
        allow: vec!["*".into()],
        ..Default::default()
    });
    crate::state::put_turn(&stack.deps.iii, &turn, 1000)
        .await
        .unwrap();
    stack.data.lock().unwrap().metadata = json!({"side_chat_question":"original/q"});

    let mut req = request("running-side", "Discuss the decision", None, None);
    req.options.as_mut().unwrap().functions = turn.options.functions;
    let out = handle(&stack.deps, req.clone()).await.unwrap();
    assert_eq!(out.queued, Some(true));
    let turn = crate::state::get_turn(&stack.deps.iii, "running-side", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        turn.options.functions.unwrap().allow,
        WorkerConfig::default().side_chat_functions
    );

    let mut cfg = (*stack.deps.cfg().await).clone();
    cfg.side_chat_functions = vec!["session::get".into()];
    crate::configuration::apply_config(&stack.deps.config, cfg).await;
    handle(&stack.deps, req.clone()).await.unwrap();
    let turn = crate::state::get_turn(&stack.deps.iii, "running-side", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(turn.options.functions.unwrap().allow, ["session::get"]);

    req.options.as_mut().unwrap().functions = Some(FunctionPolicy::default());
    handle(&stack.deps, req).await.unwrap();
    let turn = crate::state::get_turn(&stack.deps.iii, "running-side", 1000)
        .await
        .unwrap()
        .unwrap();
    assert!(turn.options.functions.unwrap().allow.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_delivery_keeps_one_transcript_receipt_and_source_identity() {
    let stack = Stack::new().await;
    stack.reset("direct", TurnStatus::Completed).await;
    handle(
        &stack.deps,
        request("direct", "First neutral request", None, None),
    )
    .await
    .unwrap();
    let context = stack.context("direct").await;
    let id = context["source"]["entry_id"].as_str().unwrap();
    assert!(id.starts_with("e_") && !id.starts_with("e_q_"), "{id}");
    assert_eq!(context["source"]["kind"], "direct");
    assert!(context["continuation"].is_null());
    assert_eq!(stack.receipt("direct", id)["query"]["entry_id"], id);
    assert!(stack.data.lock().unwrap().messages["direct"][0]["origin"].is_null());
    stack.reset("direct", TurnStatus::Completed).await;
    handle(
        &stack.deps,
        request("direct", "Next unrelated request", None, None),
    )
    .await
    .unwrap();
    let next = stack.context("direct").await;
    assert_ne!(next["source"]["entry_id"], id);
    assert!(next["continuation"].is_null());
    assert_eq!(stack.data.lock().unwrap().messages["direct"].len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_delivery_drain_and_subsequent_send_keep_distinct_stable_ids() {
    let stack = Stack::new().await;
    stack.reset("queue", TurnStatus::Running).await;
    let out = handle(
        &stack.deps,
        request("queue", "Parked neutral request", None, None),
    )
    .await
    .unwrap();
    assert_eq!(out.queued, Some(true));
    let rows = crate::state::list_queued(&stack.deps.iii, "queue", 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert!(row.id.starts_with("q_"));
    assert_eq!(row.entry_id, ids::queued_entry_id(&row.id));
    assert!(row.entry_id.starts_with("e_q_"));
    assert_eq!(
        stack.receipt("queue", &row.entry_id)["query"]["entry_id"],
        row.entry_id
    );
    assert!(!stack.data.lock().unwrap().messages.contains_key("queue"));
    assert_eq!(stack.drain("queue").await, 1);
    // Simulate append success followed by lost queue deletion/recovery.
    crate::state::enqueue_message(&stack.deps.iii, row, 1000)
        .await
        .unwrap();
    assert_eq!(stack.drain("queue").await, 1);
    assert_eq!(stack.drain("queue").await, 0);
    assert_eq!(stack.data.lock().unwrap().messages["queue"].len(), 1);
    assert_eq!(
        stack.context("queue").await["source"],
        json!({"kind":"direct","entry_id":row.entry_id})
    );
    stack.reset("queue", TurnStatus::Completed).await;
    handle(
        &stack.deps,
        request("queue", "Continue this request", None, Some(&row.entry_id)),
    )
    .await
    .unwrap();
    let next = stack.context("queue").await;
    assert_ne!(next["source"]["entry_id"], row.entry_id);
    assert!(
        !next["source"]["entry_id"]
            .as_str()
            .unwrap()
            .starts_with("e_q_")
    );
    assert_eq!(next["continuation"]["entry_id"], row.entry_id);
    assert_eq!(next["continuation"]["text"], "Parked neutral request");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idempotency_keys_keep_legacy_ids_and_cannot_rewrite_continuation_receipts() {
    let stack = Stack::new().await;
    for (session, status) in [
        ("key-direct", TurnStatus::Completed),
        ("key-queue", TurnStatus::Running),
    ] {
        stack.reset(session, status).await;
        let key = format!("{session}/request");
        let id = ids::idem_user_entry_id(&key);
        handle(
            &stack.deps,
            request(session, "Original keyed request", Some(&key), None),
        )
        .await
        .unwrap();
        if status == TurnStatus::Running {
            let rows = crate::state::list_queued(&stack.deps.iii, session, 1000)
                .await
                .unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, id);
            assert_eq!(rows[0].entry_id, id);
            assert_eq!(stack.receipt(session, &id)["query"]["entry_id"], id);
            assert_eq!(stack.drain(session).await, 1);
        }
        let receipt = stack.receipt(session, &id);
        assert_eq!(stack.context(session).await["source"]["entry_id"], id);
        assert_eq!(
            stack
                .data
                .lock()
                .unwrap()
                .get(crate::state::IDEM_SCOPE, &key)["entry_id"],
            id
        );
        // Existing keys intentionally deduplicate before validating a new body/reference.
        let duplicate = handle(
            &stack.deps,
            request(session, "Changed retry", Some(&key), Some(&id)),
        )
        .await
        .unwrap();
        assert_eq!(duplicate.deduplicated, Some(true));
        assert_eq!(stack.receipt(session, &id), receipt);
        assert_eq!(stack.data.lock().unwrap().messages[session].len(), 1);
        stack.reset(session, TurnStatus::Completed).await;
        handle(
            &stack.deps,
            request(
                session,
                "New keyed continuation",
                Some(&format!("{key}-next")),
                Some(&id),
            ),
        )
        .await
        .unwrap();
        assert_eq!(stack.context(session).await["continuation"]["entry_id"], id);
        // Losing the idempotency mapping must not mutate private provenance.
        stack
            .data
            .lock()
            .unwrap()
            .state
            .remove(&(crate::state::IDEM_SCOPE.into(), key.clone()));
        assert!(
            handle(
                &stack.deps,
                request(session, "Original keyed request", Some(&key), Some(&id))
            )
            .await
            .is_err()
        );
        assert_eq!(stack.receipt(session, &id), receipt);
        assert_eq!(stack.data.lock().unwrap().messages[session].len(), 2);
        // Identical retry after mapping loss appends idempotently under the original ID.
        handle(
            &stack.deps,
            request(session, "Original keyed request", Some(&key), None),
        )
        .await
        .unwrap();
        stack.drain(session).await;
        assert_eq!(stack.data.lock().unwrap().messages[session].len(), 2);
        assert_eq!(stack.receipt(session, &id), receipt);
        // As on main, a changed retry without a continuation still delivers,
        // onto the stored entry, and leaves the receipt untouched.
        stack
            .data
            .lock()
            .unwrap()
            .state
            .remove(&(crate::state::IDEM_SCOPE.into(), key.clone()));
        handle(
            &stack.deps,
            request(session, "Changed retry", Some(&key), None),
        )
        .await
        .unwrap();
        stack.drain(session).await;
        assert_eq!(stack.data.lock().unwrap().messages[session].len(), 2);
        assert_eq!(stack.receipt(session, &id), receipt);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idempotency_key_over_the_receipt_bound_still_delivers_without_recall_authority() {
    let stack = Stack::new().await;
    for (session, status) in [
        ("long-direct", TurnStatus::Completed),
        ("long-queue", TurnStatus::Running),
    ] {
        let key = format!("{session}/{}", "k".repeat(300));
        stack.reset(session, status).await;
        handle(
            &stack.deps,
            request(session, "Keyed request", Some(&key), None),
        )
        .await
        .unwrap();
        if status == TurnStatus::Running {
            assert_eq!(stack.drain(session).await, 1);
        }
        let id = ids::idem_user_entry_id(&key);
        assert_eq!(stack.data.lock().unwrap().messages[session].len(), 1);
        assert!(stack.data.lock().unwrap().get(SCOPE, session).is_null());
        let context = stack.context(session).await;
        assert_eq!(context["source"]["entry_id"], id);
        assert_eq!(context["source"]["kind"], "unknown");
        // A continuation still needs a receipt, so the bound stays an error there.
        assert!(
            handle(
                &stack.deps,
                request(session, "Continue", Some(&format!("{key}-next")), Some(&id))
            )
            .await
            .is_err()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn continuation_rejects_missing_mismatched_or_cross_channel_receipts_before_append() {
    let stack = Stack::new().await;
    for mode in [
        "missing",
        "changed-text",
        "other-session",
        "other-channel",
        "off-path",
    ] {
        let session = mode;
        stack.reset(session, TurnStatus::Completed).await;
        handle(
            &stack.deps,
            request(session, "Original neutral request", None, None),
        )
        .await
        .unwrap();
        let prior = stack.context(session).await["source"]["entry_id"]
            .as_str()
            .unwrap()
            .to_owned();
        stack.reset(session, TurnStatus::Completed).await;
        {
            let mut data = stack.data.lock().unwrap();
            match mode {
                "missing" => {
                    data.state.remove(&(SCOPE.into(), session.into()));
                }
                "changed-text" => {
                    data.messages.get_mut(session).unwrap()[0]["message"] =
                        json!(AgentMessage::user_text("Different neutral text"));
                }
                "other-session" => {
                    data.state.get_mut(&(SCOPE.into(), session.into())).unwrap()[0]["session_id"] =
                        json!("elsewhere");
                }
                "off-path" => {
                    data.messages.get_mut(session).unwrap().clear();
                }
                _ => {}
            }
        }
        if matches!(mode, "missing" | "changed-text" | "other-session") {
            assert_eq!(stack.context(session).await["source"]["kind"], "unknown");
        }
        let (before_messages, before_receipts, before_appends) = {
            let data = stack.data.lock().unwrap();
            (
                data.messages[session].clone(),
                data.get(SCOPE, session),
                data.calls
                    .iter()
                    .filter(|(f, _)| f == "session::append")
                    .count(),
            )
        };
        let req = request(session, "Continue", None, Some(&prior));
        let result = if mode == "other-channel" {
            handle_from_invoke(&stack.deps, req, "caller", false, None).await
        } else {
            handle(&stack.deps, req).await
        };
        assert!(result.is_err(), "{mode}");
        let data = stack.data.lock().unwrap();
        assert_eq!(data.messages[session], before_messages, "{mode}");
        assert_eq!(data.get(SCOPE, session), before_receipts, "{mode}");
        assert_eq!(
            data.calls
                .iter()
                .filter(|(f, _)| f == "session::append")
                .count(),
            before_appends,
            "{mode}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refired_notice_with_new_text_delivers_after_its_first_append_failed() {
    let stack = Stack::new().await;
    let session = "condfail";
    // Same stable entry id and origin as the condition-failure notice.
    let id = "e_condfail_sub_1";
    let origin = json!({"notification": true, "binding": "sub_1"});
    stack.reset(session, TurnStatus::Completed).await;
    stack.data.lock().unwrap().fail_appends = 1;
    let notice = |reason: &str| {
        AgentMessage::user_text(format!(
            "[notification] binding sub_1 fired but was NOT delivered: {reason}."
        ))
    };
    assert!(
        inject(
            &stack.deps,
            session,
            notice("condition timed out"),
            Some(id),
            Some(&origin)
        )
        .await
        .is_err()
    );
    // The receipt landed before the failed append and certifies the old text.
    assert_eq!(stack.receipt(session, id)["channel"], "notification");
    inject(
        &stack.deps,
        session,
        notice("condition function not found"),
        Some(id),
        Some(&origin),
    )
    .await
    .unwrap();
    let messages = stack.data.lock().unwrap().messages[session].clone();
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0]["message"]
            .to_string()
            .contains("condition function not found")
    );
    let context = stack.context(session).await;
    assert_eq!(context["source"]["entry_id"], id);
    assert_eq!(context["source"]["kind"], "unknown");
}

async fn send_as(
    stack: &Stack,
    invoked: bool,
    req: SendRequest,
) -> Result<SendResponse, HarnessError> {
    if invoked {
        handle_from_invoke(&stack.deps, req, "caller", false, None).await
    } else {
        handle(&stack.deps, req).await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyed_resend_with_changed_text_lands_on_the_stored_entry_unless_it_continues() {
    let stack = Stack::new().await;
    for (session, invoked, kind) in [
        ("resend-direct", false, "direct"),
        ("resend-invoked", true, "invoked-agent"),
    ] {
        stack.reset(session, TurnStatus::Completed).await;
        send_as(
            &stack,
            invoked,
            request(session, "Earlier request", None, None),
        )
        .await
        .unwrap();
        let prior = stack.context(session).await["source"]["entry_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let key = format!("{session}/request");
        let id = ids::idem_user_entry_id(&key);
        stack.reset(session, TurnStatus::Completed).await;
        send_as(
            &stack,
            invoked,
            request(session, "Original keyed request", Some(&key), None),
        )
        .await
        .unwrap();
        let source = stack.context(session).await["source"].clone();
        assert_eq!(source, json!({"kind":kind,"entry_id":id}));
        let receipts = stack.data.lock().unwrap().get(SCOPE, session);
        // The idempotency mapping expired, so the retry reaches delivery again.
        stack
            .data
            .lock()
            .unwrap()
            .state
            .remove(&(crate::state::IDEM_SCOPE.into(), key.clone()));
        stack.reset(session, TurnStatus::Completed).await;
        let error = send_as(
            &stack,
            invoked,
            request(session, "Changed retry", Some(&key), Some(&prior)),
        )
        .await
        .unwrap_err();
        assert!(
            error.to_string().contains("different provenance"),
            "{error}"
        );
        send_as(
            &stack,
            invoked,
            request(session, "Changed retry", Some(&key), None),
        )
        .await
        .unwrap();
        // As on main: the session manager keeps the stored entry, so the
        // untouched receipt still certifies what the transcript holds.
        let messages = stack.data.lock().unwrap().messages[session].clone();
        assert_eq!(messages.len(), 2, "{kind}");
        assert_eq!(messages[1]["entry_id"], id);
        assert!(
            messages[1]["message"]
                .to_string()
                .contains("Original keyed request")
        );
        assert_eq!(stack.data.lock().unwrap().get(SCOPE, session), receipts);
        assert_eq!(stack.context(session).await["source"], source);
    }
}

/// A send with no options into a session whose turn failed on a transient
/// provider error (what the workflow worker sends to continue a read-only node)
/// seeds a new turn in the same session: same identity, a clean failure state,
/// and the transcript the failed turn left, with the continue appended after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_into_a_failed_session_continues_it_with_the_same_identity() {
    let stack = Stack::new().await;
    let mut failed = crate::types::turn::tests::record();
    failed.session_id = "failed".into();
    failed.turn_id = "t-failed".into();
    failed.status = TurnStatus::Failed;
    failed.result_error = Some("The provider temporarily failed.".into());
    failed.failure = Some(crate::types::turn::TurnFailure {
        code: "router/provider_transient".into(),
        retryable: true,
        details: None,
    });
    failed.transient_resumes = 3;
    failed.transient_resumes_total = 5;
    failed.options.provider = Some("anthropic".into());
    failed.options.system_prompt = Some("Workflow verifier profile".into());
    failed.options.agent = Some(crate::types::turn::AgentIdentity {
        id: "workflow-verifier".into(),
        name: None,
        icon: None,
        color: None,
        functions_policy: None,
    });
    failed.options.functions = Some(FunctionPolicy {
        allow: vec!["shell::exec".into(), "workflow-result::submit".into()],
        ..Default::default()
    });
    failed.options.metadata = Some(crate::types::turn::fs_scope_metadata("/work/tree"));
    crate::state::put_turn(&stack.deps.iii, &failed, 1000)
        .await
        .unwrap();
    // The failed turn ended on the harness's own resume nudge, so the continue
    // makes two user messages in a row.
    let earlier: Vec<Value> = ["Refute the design.", "Resume from the transcript."]
        .iter()
        .enumerate()
        .map(|(i, text)| json!({"entry_id": format!("e_{i}"), "message": AgentMessage::user_text(*text)}))
        .collect();
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .insert("failed".into(), earlier.clone());

    let out = handle(
        &stack.deps,
        serde_json::from_value(json!({
            "session_id": "failed",
            "idempotency_key": "failed#transient-retry",
            "message": "Continue from where you stopped."
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert_ne!(out.turn_id, "t-failed");
    assert!(
        out.merged != Some(true) && out.queued != Some(true),
        "{out:?}"
    );

    let next = crate::state::get_turn(&stack.deps.iii, "failed", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.turn_id, out.turn_id);
    assert_eq!(next.status, TurnStatus::Running);
    assert_eq!(next.failure, None);
    assert_eq!(next.result_error, None);
    assert_eq!(next.transient_resumes, 0);
    assert_eq!(next.transient_resumes_total, 0);
    assert_eq!(next.options.model, failed.options.model);
    assert_eq!(next.options.provider, failed.options.provider);
    assert_eq!(next.options.system_prompt, failed.options.system_prompt);
    assert_eq!(next.options.agent, failed.options.agent);
    assert_eq!(next.options.functions, failed.options.functions);
    assert_eq!(next.options.filesystem_root(), Some("/work/tree"));

    let transcript = stack
        .deps
        .session()
        .await
        .messages_strict("failed")
        .await
        .unwrap();
    assert_eq!(transcript.len(), 3);
    let messages = stack.data.lock().unwrap().messages["failed"].clone();
    assert_eq!(messages[..2], earlier[..]);
    assert!(
        messages[2]["message"]
            .to_string()
            .contains("Continue from where you stopped."),
        "{messages:?}"
    );
}

/// A send that inherited the prompt seeds over a turn that extended itself
/// and ended after the send read it: the new turn takes the identity that
/// turn left, extension included. A send that named its prompt, or a spawn,
/// keeps the options it brought.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_after_a_turn_extended_itself_keeps_the_extension() {
    let stack = Stack::new().await;
    let cfg = stack.deps.cfg().await;
    let mut ended = crate::types::turn::tests::record();
    ended.session_id = "ext".into();
    ended.status = TurnStatus::Completed;
    ended.options.agent = Some(crate::types::turn::AgentIdentity {
        id: "workflow".into(),
        name: None,
        icon: None,
        color: None,
        functions_policy: None,
    });
    ended.options.system_prompt = Some("Core.\n\n# Run protocol".into());
    ended.options.preloaded_contracts = Some(BTreeMap::from([(
        "ext::fn".into(),
        Some("sha256:e".into()),
    )]));
    ended.options.agent_extensions = vec!["workflow-run".into()];
    ended.options.seeded_contracts = Some("<preloaded_functions>run</preloaded_functions>".into());
    // What the send copied at its start, before the turn extended itself.
    let mut stale = ended.options.clone();
    stale.system_prompt = Some("Core.".into());
    stale.preloaded_contracts = None;
    stale.seeded_contracts = None;
    stale.agent_extensions.clear();
    let message = normalize_message(MessageInput::Text("next".into())).unwrap();
    for inherits_prompt in [true, false] {
        crate::state::put_turn(&stack.deps.iii, &ended, 1000)
            .await
            .unwrap();
        let d = Delivery {
            channel: DeliveryChannel::Direct,
            continuation_entry_id: None,
            message: &message,
            entry_id: None,
            origin: None,
            sender: None,
            lineage: &TurnLineage::default(),
            caller_holds_session_lock: false,
            skills_explicit: false,
            written_at: None,
            keyed: false,
            inherits_prompt,
            budget_ledger: None,
            voice: None,
        };
        seed_or_merge(&stack.deps, &cfg, "ext", stale.clone(), &d, false)
            .await
            .unwrap();
        let seeded = crate::state::get_turn(&stack.deps.iii, "ext", 1000)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(seeded.turn_id, ended.turn_id);
        let want = if inherits_prompt {
            &ended.options
        } else {
            &stale
        };
        assert_eq!(seeded.options.system_prompt, want.system_prompt);
        assert_eq!(seeded.options.preloaded_contracts, want.preloaded_contracts);
        assert_eq!(seeded.options.seeded_contracts, want.seeded_contracts);
        assert_eq!(seeded.options.agent_extensions, want.agent_extensions);
    }

    // A record that now runs as another agent is not this send's identity:
    // the send keeps what it read, with the function ceiling clamped to it.
    let mut other = stale.clone();
    other.agent.as_mut().unwrap().id = "tech-leader".into();
    crate::state::put_turn(&stack.deps.iii, &ended, 1000)
        .await
        .unwrap();
    let d = Delivery {
        channel: DeliveryChannel::Direct,
        continuation_entry_id: None,
        message: &message,
        entry_id: None,
        origin: None,
        sender: None,
        lineage: &TurnLineage::default(),
        caller_holds_session_lock: false,
        skills_explicit: false,
        written_at: None,
        keyed: false,
        inherits_prompt: true,
        budget_ledger: None,
        voice: None,
    };
    seed_or_merge(&stack.deps, &cfg, "ext", other.clone(), &d, false)
        .await
        .unwrap();
    let seeded = crate::state::get_turn(&stack.deps.iii, "ext", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seeded.options.agent, other.agent);
    assert_eq!(seeded.options.system_prompt, other.system_prompt);
    assert!(seeded.options.agent_extensions.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn existing_only_send_never_ensures_a_session() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Completed).await;
    let mut req = request("s", "answer", Some("existing-only:s/q"), None);
    req.options.get_or_insert_default().require_existing_session = true;
    handle(&stack.deps, req.clone()).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().messages["s"].len(), 1);
    stack.data.lock().unwrap().gone = true;
    let err = handle(&stack.deps, req).await.unwrap_err();
    assert!(
        err.to_string().contains("require_existing_session"),
        "{err}"
    );
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(id, _)| matches!(id.as_str(), "session::ensure" | "session::create"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_running_turn_cannot_queue_into_a_deleted_session() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    stack.data.lock().unwrap().gone = true;
    let err = inject(
        &stack.deps,
        "s",
        AgentMessage::user_text("answer"),
        Some("answer-entry"),
        None,
    )
    .await
    .err()
    .expect("a missing session must refuse the queued delivery");
    assert!(err.to_string().contains("deleted session"), "{err}");
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s", 1000)
            .await
            .unwrap()
            .is_empty()
    );
}

// Prevents: a notification starting iii's loop on a session another harness
// runs (it would answer in the other harness's conversation). It goes to that
// harness; with its worker gone it is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inject_never_runs_iii_on_a_foreign_session() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Completed).await;
    stack.data.lock().unwrap().harness = json!("acp-x");
    let error = inject(
        &stack.deps,
        "s",
        AgentMessage::user_text("[notification] fired"),
        Some("e_notice"),
        None,
    )
    .await
    .err()
    .expect("a foreign session whose worker is gone refuses the notification");
    assert_eq!(
        error.rejected_code().as_deref(),
        Some("harness_unavailable")
    );
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(f, _)| f == "session::append")
    );
    let record = crate::state::get_turn(&stack.deps.iii, "s", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.turn_id, "t-s");
    assert_eq!(record.status, TurnStatus::Completed);
}

// Prevents: a spawn that re-tasks an existing session starting iii's loop on
// one another harness runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawn_reusing_a_foreign_child_session_is_refused() {
    let stack = Stack::new().await;
    stack.reset("child", TurnStatus::Completed).await;
    stack.data.lock().unwrap().harness = json!("acp-x");
    let request: crate::functions::spawn::SpawnRequest = serde_json::from_value(
        json!({"session_id": "child", "task": "check it again", "model": "m"}),
    )
    .unwrap();
    let error = crate::subagent::spawn_child(&stack.deps, &request, None)
        .await
        .err()
        .expect("a foreign child session refuses an iii turn");
    assert_eq!(error.rejected_code().as_deref(), Some("harness_mismatch"));
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(f, _)| f == "session::append")
    );
    let record = crate::state::get_turn(&stack.deps.iii, "child", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.turn_id, "t-child");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ask_deleted_during_send_is_not_recreated_or_reported_delivered() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Completed).await;
    let deps = stack.deps.clone();
    stack.deps.iii.register_function(
        crate::functions::SEND_ID,
        iii_sdk::RegisterFunction::new_async(move |req: SendRequest| {
            let deps = deps.clone();
            async move { handle(&deps, req).await.map_err(iii_sdk::Error::from) }
        }),
    );
    let req = serde_json::from_value(json!({"questions":[{"header":"Builds","question":"How?","options":[{"label":"Isolate"},{"label":"Allow-list"}]}]})).unwrap();
    crate::ask_store::accept(&stack.deps, "s", "t", "q", &req)
        .await
        .unwrap();
    stack.data.lock().unwrap().delete_on_append = true;
    let answer = serde_json::from_value(json!({"session_id":"s","question_id":"q", "answers":[{"header":"Builds","choice":"Isolate"}],"by":{"channel":"control-plane"}})).unwrap();
    let closed = crate::ask_store::answer(&stack.deps, answer).await.unwrap();
    assert_eq!(
        closed.outcome,
        Some(crate::ask_store::Outcome::NotDelivered)
    );
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(id, _)| matches!(id.as_str(), "session::ensure" | "session::create"))
    );
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .messages
            .get("s")
            .is_none_or(Vec::is_empty)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_deleted_purges_asks_and_queued_answers() {
    let stack = Stack::new().await;
    stack.reset("s", TurnStatus::Running).await;
    let req = serde_json::from_value(json!({"questions":[{"header":"Builds","question":"How?","options":[{"label":"Isolate"},{"label":"Allow-list"}]}]})).unwrap();
    crate::ask_store::accept(&stack.deps, "s", "t", "q", &req)
        .await
        .unwrap();
    handle_ask(
        &stack.deps,
        request("s", "queued answer", Some("ask:s/q"), None),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        crate::state::list_queued(&stack.deps.iii, "s", 1000)
            .await
            .unwrap()
            .len(),
        1
    );
    stack.data.lock().unwrap().gone = true;
    crate::functions::on_session_deleted::handle(
        &stack.deps,
        crate::functions::on_session_deleted::SessionDeletedEvent {
            session_id: "s".into(),
        },
    )
    .await
    .unwrap();
    assert!(
        crate::ask_store::list(&stack.deps, crate::ask_store::ListRequest::default())
            .await
            .unwrap()
            .entries
            .is_empty()
    );
    assert!(
        crate::state::list_queued(&stack.deps.iii, "s", 1000)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::state::get_turn(&stack.deps.iii, "s", 1000)
            .await
            .unwrap()
            .is_none()
    );
}

// ── MOT-6023: a workflow run's shared budget ledger ──

const LEDGER_SCOPE: &str = "harness_budget_ledger";

fn invocation_from(worker: &str) -> iii_sdk::InvocationCtx {
    iii_sdk::InvocationCtx {
        function_id: "harness::send".into(),
        invocation_id: "inv".into(),
        caller: Some(iii_sdk::Caller {
            worker_name: Some(worker.into()),
            ..Default::default()
        }),
        activation: None,
        observe_depth: 0,
        metadata: None,
        traceparent: None,
        baggage: None,
    }
}

fn ledger_send(session: &str, ledger: Value) -> SendRequest {
    serde_json::from_value(json!({
        "session_id": session,
        "message": "run the node",
        "model": "m",
        "options": {"budget_ledger": ledger},
    }))
    .unwrap()
}

fn tokens_ledger(id: &str, tokens: u64) -> crate::types::turn::BudgetLedger {
    crate::types::turn::BudgetLedger {
        id: id.into(),
        max_total_tokens: Some(tokens),
        max_cost_usd: None,
        max_parallel: None,
    }
}

/// A root turn record whose options `prepare_root` froze for a new session.
async fn ledger_turn(
    stack: &Stack,
    session: &str,
    own_tokens: Option<u64>,
    ledger: &crate::types::turn::BudgetLedger,
) -> TurnRecord {
    let mut record = crate::types::turn::tests::record();
    record.session_id = session.into();
    record.options.max_total_tokens = own_tokens;
    crate::budget::prepare_root(
        &stack.deps,
        session,
        &mut record.options,
        None,
        Some(ledger),
    )
    .await
    .unwrap();
    record
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_workflow_worker_may_join_a_budget_ledger() {
    let stack = Stack::new().await;
    let ledger = json!({"id": "wf:r1", "max_total_tokens": 100});
    let error = handle(&stack.deps, ledger_send("node-a", ledger.clone()))
        .await
        .unwrap_err()
        .to_string();
    assert_eq!(
        error,
        "harness/invalid_request: options.budget_ledger is reserved for the workflow worker (caller: unknown)"
    );
    // An agent's send is dispatched by the harness itself.
    let error = iii_sdk::scope(
        invocation_from("harness"),
        handle(&stack.deps, ledger_send("node-a", ledger.clone())),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("(caller: harness)"), "{error}");
    // Only a direct send counts: one an agent dispatches through the harness
    // is refused even inside the workflow worker's invocation.
    let error = iii_sdk::scope(
        invocation_from("workflow"),
        handle_from_invoke(
            &stack.deps,
            ledger_send("node-a", ledger),
            "agent",
            false,
            None,
        ),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(error.contains("(caller: workflow)"), "{error}");
    let data = stack.data.lock().unwrap();
    assert!(data.get(LEDGER_SCOPE, "wf:r1").is_null());
    assert!(!data.messages.contains_key("node-a"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workflow_sends_share_one_ledger_frozen_at_its_first_join() {
    let stack = Stack::new().await;
    let ledger = json!({"id": "wf:r1", "max_total_tokens": 100});
    let (other_limits, moved) = iii_sdk::scope(invocation_from("workflow"), async {
        handle(&stack.deps, ledger_send("node-a", ledger.clone()))
            .await
            .unwrap();
        handle(&stack.deps, ledger_send("node-b", ledger.clone()))
            .await
            .unwrap();
        let other_limits = handle(
            &stack.deps,
            ledger_send("node-c", json!({"id": "wf:r1", "max_total_tokens": 200})),
        )
        .await
        .unwrap_err();
        let moved = handle(
            &stack.deps,
            ledger_send("node-a", json!({"id": "wf:r2", "max_total_tokens": 100})),
        )
        .await
        .unwrap_err();
        (other_limits, moved)
    })
    .await;
    assert!(
        other_limits
            .to_string()
            .contains("budget ledger wf:r1 already exists with other limits"),
        "{other_limits}"
    );
    assert!(
        moved
            .to_string()
            .contains("a session's budget ledger is fixed by the first send that names one"),
        "{moved}"
    );
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wf:r1");
    assert_eq!(row["max_total_tokens"], 100);
    assert_eq!(row["used_tokens"], 0);
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .get(LEDGER_SCOPE, "wf:r2")
            .is_null()
    );
    for session in ["node-a", "node-b"] {
        let turn = crate::state::get_turn(&stack.deps.iii, session, 1000)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            turn.options.budget_ledger,
            Some(tokens_ledger("wf:r1", 100))
        );
        // The run ledger is not a per-session budget.
        assert!(turn.options.budget_root_session_id.is_none());
    }

    // A repeat of the same ledger, or none, keeps the session's.
    let previous = crate::state::get_turn(&stack.deps.iii, "node-a", 1000)
        .await
        .unwrap()
        .unwrap();
    for repeat in [Some(tokens_ledger("wf:r1", 100)), None] {
        let mut options = crate::types::turn::tests::record().options;
        crate::budget::prepare_root(
            &stack.deps,
            "node-a",
            &mut options,
            Some(&previous),
            repeat.as_ref(),
        )
        .await
        .unwrap();
        assert_eq!(options.budget_ledger, Some(tokens_ledger("wf:r1", 100)));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_whose_turn_finished_unmetered_joins_a_ledger_on_its_next_send() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    stack.reset("plain", TurnStatus::Completed).await;
    stack.reset("live", TurnStatus::Running).await;
    let ledger = json!({"id": "wf:r1", "max_total_tokens": 100});
    let live = iii_sdk::scope(invocation_from("workflow"), async {
        handle(&stack.deps, ledger_send("plain", ledger.clone()))
            .await
            .unwrap();
        handle(&stack.deps, ledger_send("live", ledger))
            .await
            .unwrap_err()
    })
    .await;
    assert!(
        live.to_string()
            .contains("cannot be changed, or added while the session's turn runs"),
        "{live}"
    );
    let turn = crate::state::get_turn(&stack.deps.iii, "plain", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(turn.turn_id, "t-plain");
    assert_eq!(
        turn.options.budget_ledger,
        Some(tokens_ledger("wf:r1", 100))
    );
    let ReserveOutcome::Reserved(_) = reserve(&stack.deps, &turn, 10, 5).await.unwrap() else {
        panic!("the new turn charges the run ledger");
    };
    let tokens = crate::budget::report(&stack.deps, "wf:r1")
        .await
        .unwrap()
        .unwrap()
        .tokens;
    assert_eq!(tokens.reserved, 15);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_without_a_ledger_is_unchanged_for_any_caller() {
    let stack = Stack::new().await;
    let plain = || {
        serde_json::from_value::<SendRequest>(
            json!({"session_id": "solo", "message": "hi", "model": "m"}),
        )
        .unwrap()
    };
    handle(&stack.deps, plain()).await.unwrap();
    let turn = crate::state::get_turn(&stack.deps.iii, "solo", 1000)
        .await
        .unwrap()
        .unwrap();
    assert!(turn.options.budget_ledger.is_none());
    let data = stack.data.lock().unwrap();
    assert!(
        !data
            .calls
            .iter()
            .any(|(_, payload)| payload["scope"] == LEDGER_SCOPE)
    );
}

/// Prevents: the turn loop charging a refusal that spent nothing, or charging
/// a send's final attempt alone when the router retried one that reported
/// usage.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_send_settles_its_reservation_by_how_it_ended() {
    use crate::budget::{ReserveOutcome, reserve, settle_send};
    use crate::clients::router::{ChatError, ChatOutcome};
    use crate::types::event::{ErrorKind, Usage};
    let stack = Stack::new().await;
    let ledger = tokens_ledger("wf:r1", 200);
    let turn = ledger_turn(&stack, "a", None, &ledger).await;
    let hold = || async {
        let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 50, 10).await.unwrap()
        else {
            panic!("the send has room");
        };
        hold
    };
    let charged = || async {
        let tokens = crate::budget::report(&stack.deps, "wf:r1")
            .await
            .unwrap()
            .unwrap()
            .tokens;
        (tokens.used, tokens.reserved)
    };
    let outcome =
        |ok: bool, (kind, code): (ErrorKind, &str), usage: Usage, retried_usage: Option<Usage>| {
            let mut message = crate::types::message::empty_assistant("anthropic", "m");
            message.usage = Some(usage);
            ChatOutcome {
                generation_id: None,
                message,
                ok,
                stop_reason: None,
                error: (!ok).then(|| ChatError {
                    code: Some(code.to_string()),
                    message: "signed out".into(),
                    detail: None,
                    kind: Some(kind),
                    retryable: None,
                    error_details: None,
                }),
                streamed: false,
                retried_usage,
            }
        };
    let counts = |input, output| Usage {
        input,
        output,
        ..Default::default()
    };

    // A lone sign-in refusal with Anthropic's empty usage spent nothing.
    let refused = outcome(
        false,
        (ErrorKind::AuthExpired, "router/provider_auth_expired"),
        Usage::default(),
        None,
    );
    settle_send(&stack.deps, &hold().await, &refused)
        .await
        .unwrap();
    assert_eq!(charged().await, (0, 0));

    // So did a request refused as invalid before any frame (a native JSON
    // schema the provider will not take), which the turn asks again.
    let invalid = outcome(
        false,
        (ErrorKind::Permanent, "router/provider_rejected"),
        Usage::default(),
        None,
    );
    settle_send(&stack.deps, &hold().await, &invalid)
        .await
        .unwrap();
    assert_eq!(charged().await, (0, 0));

    // The router's stream time limit is permanent too, but the provider may
    // have run the request: it is charged its reservation.
    let timed_out = outcome(
        false,
        (ErrorKind::Permanent, "router/stream_timeout"),
        Usage::default(),
        None,
    );
    settle_send(&stack.deps, &hold().await, &timed_out)
        .await
        .unwrap();
    assert_eq!(charged().await, (60, 0), "the whole reservation");

    // 25 for the final attempt, 20 for the one the router retried.
    let done = outcome(
        true,
        (ErrorKind::Permanent, ""),
        counts(Some(20), Some(5)),
        Some(counts(Some(20), None)),
    );
    settle_send(&stack.deps, &hold().await, &done)
        .await
        .unwrap();
    assert_eq!(charged().await, (105, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sessions_on_one_ledger_share_its_cap_and_both_budgets_must_hold() {
    use crate::budget::{BudgetRejection, ReserveOutcome, reconcile, release, reserve};
    let stack = Stack::new().await;
    let ledger = tokens_ledger("wf:r1", 100);
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    let b = ledger_turn(&stack, "b", None, &ledger).await;
    let report = || async {
        crate::budget::report(&stack.deps, "wf:r1")
            .await
            .unwrap()
            .unwrap()
            .tokens
    };

    let ReserveOutcome::Reserved(first) = reserve(&stack.deps, &a, 50, 10).await.unwrap() else {
        panic!("the first send has room");
    };
    // Only a's reservation is in the way: b waits instead of failing.
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            reserve(&stack.deps, &b, 50, 10)
        )
        .await
        .is_err()
    );
    let usage = crate::types::event::Usage {
        input: Some(20),
        output: Some(5),
        ..Default::default()
    };
    reconcile(&stack.deps, &first, Some(&usage), None)
        .await
        .unwrap();
    let ReserveOutcome::Reserved(second) = reserve(&stack.deps, &b, 50, 10).await.unwrap() else {
        panic!("reconciling gives the room back");
    };
    let tokens = report().await;
    assert_eq!(
        (tokens.total, tokens.used, tokens.reserved, tokens.remaining),
        (Some(100), 25, 60, Some(15))
    );
    release(&stack.deps, &second).await.unwrap();

    // Its own 30-token cap refuses: what the run ledger reserved is given back.
    let capped = ledger_turn(&stack, "capped", Some(30), &ledger).await;
    assert!(matches!(
        reserve(&stack.deps, &capped, 30, 10).await.unwrap(),
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
    assert_eq!(report().await.reserved, 0);
    // Its own cap has room, the run ledger (75 left) does not: the run ledger
    // refuses first, and its own is never charged.
    let roomy = ledger_turn(&stack, "roomy", Some(1_000), &ledger).await;
    assert!(matches!(
        reserve(&stack.deps, &roomy, 70, 10).await.unwrap(),
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
    let own = stack.data.lock().unwrap().get("harness_budget", "roomy");
    assert_eq!(
        (own["reserved_tokens"].as_u64(), own["used_tokens"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(report().await.reserved, 0);

    // The run ends while generations are in flight: settling them skips the
    // deleted run ledger and still settles the session's own.
    let ReserveOutcome::Reserved(in_flight) = reserve(&stack.deps, &roomy, 10, 5).await.unwrap()
    else {
        panic!("the run ledger has room");
    };
    let ReserveOutcome::Reserved(cancelled) = reserve(&stack.deps, &a, 10, 5).await.unwrap() else {
        panic!("the run ledger has room");
    };
    assert!(
        crate::budget::delete_ledger(&stack.deps, "wf:r1")
            .await
            .unwrap()
    );
    reconcile(&stack.deps, &in_flight, Some(&usage), None)
        .await
        .unwrap();
    release(&stack.deps, &cancelled).await.unwrap();
    let own = stack.data.lock().unwrap().get("harness_budget", "roomy");
    assert_eq!(
        (own["reserved_tokens"].as_u64(), own["used_tokens"].as_u64()),
        (Some(0), Some(25))
    );
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .get(LEDGER_SCOPE, "wf:r1")
            .is_null()
    );

    // A collected run's ledger refuses every later generation.
    let ReserveOutcome::Rejected(BudgetRejection::Unavailable(reason)) =
        reserve(&stack.deps, &a, 1, 1).await.unwrap()
    else {
        panic!("a deleted ledger is unavailable");
    };
    assert!(
        reason.contains("budget ledger wf:r1 no longer exists"),
        "{reason}"
    );
}

/// Two 140-token holders on a 300-token run ledger, and a third session
/// with a budget of its own.
async fn a_full_run_ledger(
    stack: &Stack,
) -> (
    crate::budget::BudgetReservation,
    crate::budget::BudgetReservation,
    TurnRecord,
) {
    use crate::budget::{ReserveOutcome, reserve};
    let ledger = tokens_ledger("wf:r1", 300);
    let mut holds = Vec::new();
    for session in ["a", "b"] {
        let turn = ledger_turn(stack, session, None, &ledger).await;
        let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 100, 40).await.unwrap()
        else {
            panic!("280 of 300 fit");
        };
        holds.push(hold);
    }
    let mut third = ledger_turn(stack, "c", Some(1_000), &ledger).await;
    third.turn_id = "t_c".into();
    let second = holds.pop().unwrap();
    (holds.pop().unwrap(), second, third)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_waits_for_other_reservations_on_its_run_ledger() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let (first, _second, third) = a_full_run_ledger(&stack).await;
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &third, 100, 40).await });
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(!waiting.is_finished(), "only reservations hold the room");

    let usage = crate::types::event::Usage {
        input: Some(8),
        output: Some(2),
        ..Default::default()
    };
    reconcile(&stack.deps, &first, Some(&usage), None)
        .await
        .unwrap();
    let granted = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("granted once a holder settles")
        .unwrap()
        .unwrap();
    assert!(matches!(granted, ReserveOutcome::Reserved(_)));
    let tokens = crate::budget::report(&stack.deps, "wf:r1")
        .await
        .unwrap()
        .unwrap()
        .tokens;
    assert_eq!((tokens.used, tokens.reserved), (10, 280));
    let own = stack.data.lock().unwrap().get("harness_budget", "c");
    assert_eq!(own["reserved_tokens"].as_u64(), Some(140));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_the_used_amount_leaves_no_room_for_fails_at_once() {
    use crate::budget::{BudgetRejection, ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let (first, _second, third) = a_full_run_ledger(&stack).await;
    let usage = crate::types::event::Usage {
        input: Some(150),
        output: Some(50),
        ..Default::default()
    };
    reconcile(&stack.deps, &first, Some(&usage), None)
        .await
        .unwrap();
    // 200 used + 140 > 300: no settlement can make room.
    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        reserve(&stack.deps, &third, 100, 40),
    )
    .await
    .expect("refused without waiting")
    .unwrap();
    assert!(matches!(
        refused,
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_ends_a_generations_wait_for_its_run_ledger() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let (_first, _second, third) = a_full_run_ledger(&stack).await;
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &third, 100, 40).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    stack.deps.cancels.fire("t_c");
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
        .await
        .expect("a stop ends the wait")
        .unwrap()
        .unwrap();
    assert!(matches!(stopped, ReserveOutcome::Cancelled));
    // Nothing is held for the stopped generation on either ledger.
    let own = stack.data.lock().unwrap().get("harness_budget", "c");
    assert_eq!(own["reserved_tokens"].as_u64(), Some(0));
    let tokens = crate::budget::report(&stack.deps, "wf:r1")
        .await
        .unwrap()
        .unwrap()
        .tokens;
    assert_eq!(tokens.reserved, 280);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_during_a_refused_retry_ends_the_wait_as_cancelled() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let (_first, _second, third) = a_full_run_ledger(&stack).await;
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &third, 100, 40).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    // Holding the run ledger's lock past one poll parks the next attempt
    // inside its I/O, after the stop check that follows the poll sleep.
    let held = stack
        .deps
        .locks
        .guard(&format!("{LEDGER_SCOPE}:wf:r1"))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    stack.deps.cancels.fire("t_c");
    // 200 used + 140 > 300: that attempt is refused, not told to wait.
    stack
        .data
        .lock()
        .unwrap()
        .state
        .get_mut(&(LEDGER_SCOPE.to_string(), "wf:r1".to_string()))
        .unwrap()["used_tokens"] = json!(200);
    drop(held);
    let stopped = tokio::time::timeout(std::time::Duration::from_secs(1), waiting)
        .await
        .expect("the refused attempt returns")
        .unwrap()
        .unwrap();
    assert!(matches!(stopped, ReserveOutcome::Cancelled));
    let own = stack.data.lock().unwrap().get("harness_budget", "c");
    assert_eq!(own["reserved_tokens"].as_u64(), Some(0));
}

/// Prevents: a generation that waits for its run ledger holding its session's
/// own budget meanwhile, so another generation on that budget fails at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_generation_waiting_for_its_run_ledger_holds_nothing_on_its_own_budget() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let (_first, _second, third) = a_full_run_ledger(&stack).await;
    let deps = stack.deps.clone();
    let waiting_turn = third.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &waiting_turn, 100, 40).await });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    // Holding the run ledger's lock past one poll parks the next attempt on it.
    let _held = stack
        .deps
        .locks
        .guard(&format!("{LEDGER_SCOPE}:wf:r1"))
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    // 900 of the session's own 1,000 tokens, on no run ledger.
    let mut other = third;
    other.options.budget_ledger = None;
    let granted = reserve(&stack.deps, &other, 800, 100).await.unwrap();
    assert!(
        matches!(granted, ReserveOutcome::Reserved(_)),
        "{granted:?}"
    );
    waiting.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn budget_get_reads_a_ledger_and_only_the_workflow_worker_deletes_it() {
    use super::super::budget::{BudgetLedgerRequest, delete, get};
    let stack = Stack::new().await;
    let request = || BudgetLedgerRequest { id: "wf:r1".into() };
    assert_eq!(get(&stack.deps, request()).await.unwrap(), None);
    ledger_turn(&stack, "a", None, &tokens_ledger("wf:r1", 100)).await;
    let read = serde_json::to_value(get(&stack.deps, request()).await.unwrap()).unwrap();
    assert_eq!(
        read,
        json!({
            "id": "wf:r1",
            "tokens": {"total": 100, "used": 0, "reserved": 0, "remaining": 100},
            "cost_usd": {"total": null, "used": 0.0, "reserved": 0.0, "remaining": null},
            "stranded": {"tokens": 0, "cost_usd": 0.0},
        })
    );

    let refused = delete(&stack.deps, request())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("harness::budget::delete is reserved for the workflow worker"),
        "{refused}"
    );
    assert!(get(&stack.deps, request()).await.unwrap().is_some());
    let (first, again) = iii_sdk::scope(invocation_from("workflow"), async {
        (
            delete(&stack.deps, request()).await.unwrap().deleted,
            delete(&stack.deps, request()).await.unwrap().deleted,
        )
    })
    .await;
    assert!(first && !again);
    assert_eq!(get(&stack.deps, request()).await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawned_child_charges_its_parents_run_ledger() {
    let stack = Stack::new().await;
    let parent = ledger_turn(&stack, "parent", None, &tokens_ledger("wf:r1", 100)).await;
    crate::state::put_turn(&stack.deps.iii, &parent, 1000)
        .await
        .unwrap();
    let child = crate::subagent::spawn_from_turn(
        &stack.deps,
        &parent,
        "call-1",
        &json!({"task": "check it", "model": "m"}),
        false,
    )
    .await
    .unwrap();
    let seeded = crate::state::get_turn(&stack.deps.iii, &child.session_id, 1000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        seeded.options.budget_ledger,
        Some(tokens_ledger("wf:r1", 100))
    );
}

/// A child that continues its parent's profile takes the profiles the parent
/// added with `harness::agent::extend`, after its own text and without
/// rendering a contract its own profile already preloads; a child that names
/// its own `agent` or prompt takes none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spawned_child_inherits_its_parents_extensions_only_with_its_profile() {
    let stack = Stack::new().await;
    stack.data.lock().unwrap().profiles = json!({
        "workflow": {"name": "Workflow", "system_prompt": "Core.", "functions": ["own::fn"]},
        "workflow-run": {"name": "Workflow run", "system_prompt": "# Run protocol",
            "functions": ["own::fn", "ext::fn"]},
    });
    let mut parent = crate::types::turn::tests::record();
    parent.session_id = "parent".into();
    parent.options.agent = Some(crate::types::turn::AgentIdentity {
        id: "workflow".into(),
        name: None,
        icon: None,
        color: None,
        functions_policy: None,
    });
    parent.options.agent_extensions = vec!["workflow-run".into()];
    parent.options.functions = Some(crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        deny: Vec::new(),
        expose: Default::default(),
        ..Default::default()
    });
    crate::state::put_turn(&stack.deps.iii, &parent, 1000)
        .await
        .unwrap();
    let spawn = |arguments: Value| {
        let (deps, parent) = (stack.deps.clone(), parent.clone());
        // Every spawn here creates `created-child`: start each from no turn.
        let data = stack.data.clone();
        data.lock()
            .unwrap()
            .state
            .retain(|(_, key), _| !key.contains("created-child"));
        async move {
            let child =
                crate::subagent::spawn_from_turn(&deps, &parent, "call-1", &arguments, false)
                    .await
                    .unwrap();
            crate::state::get_turn(&deps.iii, &child.session_id, 1000)
                .await
                .unwrap()
                .unwrap()
                .options
        }
    };

    let inherited = spawn(json!({"task": "check it", "model": "m"})).await;
    let prompt = inherited.system_prompt.as_deref().unwrap();
    assert!(
        prompt.starts_with("Core.\n\n<preloaded_functions>"),
        "{prompt}"
    );
    let (own, added) = prompt.split_once("\n\n# Run protocol\n\n").expect(prompt);
    assert!(own.contains("### `own::fn`"), "{prompt}");
    assert!(added.contains("### `ext::fn`"), "{prompt}");
    assert!(!added.contains("own::fn"), "rendered once: {prompt}");
    assert_eq!(inherited.agent_extensions, ["workflow-run"]);
    let preloaded = inherited.preloaded_contracts.unwrap();
    assert!(preloaded["own::fn"].is_some() && preloaded["ext::fn"].is_some());

    let named = spawn(json!({"task": "check it", "model": "m", "agent": "workflow"})).await;
    assert!(named.agent_extensions.is_empty());
    assert!(!named.system_prompt.unwrap().contains("# Run protocol"));
    let own_prompt = spawn(json!({"task": "check it", "model": "m",
        "options": {"system_prompt": "Be brief."}}))
    .await;
    assert!(own_prompt.agent.is_none() && own_prompt.agent_extensions.is_empty());

    // An added profile that no longer resolves fails the inheriting spawn,
    // like the parent's own profile would, and says how to get past it.
    stack.data.lock().unwrap().profiles["workflow-run"] =
        json!({"name": "Workflow run", "system_prompt": "", "inheritance_error": "D415 gone"});
    let refused = crate::subagent::spawn_from_turn(
        &stack.deps,
        &parent,
        "call-1",
        &json!({"task": "check it", "model": "m"}),
        false,
    )
    .await
    .err()
    .unwrap();
    let text = crate::types::ContentBlock::join_text(&refused.content);
    assert!(
        text.contains("inherits the profile `workflow-run` its parent turn added")
            && text.contains("Name `agent` explicitly"),
        "{text}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cost_only_ledger_needs_pricing_and_caps_spend_by_itself() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let ledger = crate::types::turn::BudgetLedger {
        id: "wf:usd".into(),
        max_total_tokens: None,
        max_cost_usd: Some(0.25),
        max_parallel: None,
    };
    // A model without catalog pricing cannot be metered in USD.
    let mut options = crate::types::turn::tests::record().options;
    let error = crate::budget::prepare_root(&stack.deps, "a", &mut options, None, Some(&ledger))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("cannot enforce max_cost_usd"), "{error}");
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .get(LEDGER_SCOPE, "wf:usd")
            .is_null()
    );

    // USD per million tokens: 1000 in + 100 out costs at most $0.2.
    stack.data.lock().unwrap().model = json!({
        "id": "m", "provider": "p", "context_window": 1_000_000, "max_output_tokens": 1_000,
        "pricing": {"input": 100.0, "output": 1_000.0},
    });
    // No budget of its own: only the run ledger prices the generation.
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    assert!(a.options.budget_root_session_id.is_none());
    // A repeat join compares caps in stored micro-USD: $0.2500001 is $0.25.
    let same_cap = crate::types::turn::BudgetLedger {
        max_cost_usd: Some(0.250_000_1),
        ..ledger.clone()
    };
    let mut repeat = crate::types::turn::tests::record().options;
    crate::budget::prepare_root(&stack.deps, "a", &mut repeat, Some(&a), Some(&same_cap))
        .await
        .unwrap();
    assert_eq!(repeat.budget_ledger, Some(ledger.clone()));
    let ReserveOutcome::Reserved(first) = reserve(&stack.deps, &a, 1_000, 100).await.unwrap()
    else {
        panic!("$0.2 fits in $0.25");
    };
    // $0.2 more fits beside what is used, not beside what is reserved: it waits.
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            reserve(&stack.deps, &a, 1_000, 100)
        )
        .await
        .is_err()
    );
    let usage = crate::types::event::Usage {
        input: Some(500),
        output: Some(50),
        cost_usd: Some(0.125),
        ..Default::default()
    };
    reconcile(&stack.deps, &first, Some(&usage), None)
        .await
        .unwrap();
    let ReserveOutcome::Reserved(_) = reserve(&stack.deps, &a, 500, 50).await.unwrap() else {
        panic!("$0.1 fits in the $0.125 left");
    };
    let read = super::super::budget::get(
        &stack.deps,
        super::super::budget::BudgetLedgerRequest {
            id: "wf:usd".into(),
        },
    )
    .await
    .unwrap();
    let read = serde_json::to_value(read).unwrap();
    assert_eq!(
        read["cost_usd"],
        json!({"total": 0.25, "used": 0.125, "reserved": 0.1, "remaining": 0.025})
    );
    assert_eq!(
        read["tokens"],
        json!({"total": null, "used": 550, "reserved": 550, "remaining": null})
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_session_settlement_still_settles_the_run_ledger() {
    use crate::budget::{ReserveOutcome, reconcile, release, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "own", Some(1_000), &tokens_ledger("wf:r1", 100)).await;
    let mut holds = Vec::new();
    for _ in 0..2 {
        let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 10, 5).await.unwrap()
        else {
            panic!("both ledgers have room");
        };
        holds.push(hold);
    }
    // The session's own ledger fails its write; the run ledger's holds still
    // settle.
    stack
        .data
        .lock()
        .unwrap()
        .state
        .remove(&("harness_budget".to_string(), "own".to_string()));
    let usage = crate::types::event::Usage {
        input: Some(20),
        output: Some(5),
        ..Default::default()
    };
    for error in [
        reconcile(&stack.deps, &holds[0], Some(&usage), None)
            .await
            .unwrap_err(),
        release(&stack.deps, &holds[1]).await.unwrap_err(),
    ] {
        let error = error.to_string();
        assert!(
            error.contains("left unsettled: harness_budget/own:") && !error.contains(LEDGER_SCOPE),
            "{error}"
        );
    }
    let tokens = crate::budget::report(&stack.deps, "wf:r1")
        .await
        .unwrap()
        .unwrap()
        .tokens;
    assert_eq!((tokens.used, tokens.reserved), (25, 0));
}

// ── MOT-6192: reservation ids, stranded reservations, raising a ledger ──

/// What a harness process killed mid-generation leaves on ledger `id`: its
/// open reservations, now another process's.
fn strand(stack: &Stack, id: &str) {
    let mut data = stack.data.lock().unwrap();
    let row = data
        .state
        .get_mut(&(LEDGER_SCOPE.to_string(), id.to_string()))
        .unwrap();
    for entry in row["open"].as_object_mut().unwrap().values_mut() {
        entry["boot"] = json!("an-earlier-process");
    }
}

fn priced_model(stack: &Stack) {
    // USD per million tokens.
    stack.data.lock().unwrap().model = json!({
        "id": "m", "provider": "p", "context_window": 1_000_000, "max_output_tokens": 1_000,
        "pricing": {"input": 100.0, "output": 1_000.0},
    });
}

async fn ledger_report(stack: &Stack, id: &str) -> super::super::budget::BudgetReport {
    crate::budget::report(&stack.deps, id)
        .await
        .unwrap()
        .unwrap()
}

/// T8: two generations race on one ledger that has room for one of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_concurrent_300_reservations_against_400_grant_exactly_one() {
    use crate::budget::{BudgetRejection, ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let ledger = tokens_ledger("wfo:o1", 400);
    let mut racers = Vec::new();
    for session in ["a", "b"] {
        let turn = ledger_turn(&stack, session, None, &ledger).await;
        let deps = stack.deps.clone();
        racers.push(tokio::spawn(async move {
            reserve(&deps, &turn, 200, 100).await.unwrap()
        }));
    }
    let (first, _, mut rest) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        futures_util::future::select_all(racers),
    )
    .await
    .expect("one is granted");
    let ReserveOutcome::Reserved(granted) = first.unwrap() else {
        panic!("the first to lock the ledger has room");
    };
    let waiting = rest.pop().unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "the other waits on the reservation");
    assert_eq!(ledger_report(&stack, "wfo:o1").await.tokens.reserved, 300);

    // The granted generation spends its whole reservation: the other is
    // refused, never granted.
    reconcile(&stack.deps, &granted, None, None).await.unwrap();
    let refused = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("refused once the holder settles")
        .unwrap();
    assert!(matches!(
        refused,
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
    let tokens = ledger_report(&stack, "wfo:o1").await.tokens;
    assert_eq!((tokens.used, tokens.reserved), (300, 0));
}

/// T9: a settle retried after it failed on the first ledger it holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reconcile_that_fails_on_the_first_of_two_ledgers_and_is_retried_charges_each_once() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "own", Some(1_000), &tokens_ledger("wfo:o1", 100)).await;
    let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 10, 5).await.unwrap() else {
        panic!("both ledgers have room");
    };
    // The objective's ledger is held first, the session's own second: an
    // unreadable row fails the first write, and the second still settles.
    let key = (LEDGER_SCOPE.to_string(), "wfo:o1".to_string());
    let row = stack
        .data
        .lock()
        .unwrap()
        .state
        .insert(key.clone(), json!("unreadable"))
        .unwrap();
    let usage = crate::types::event::Usage {
        input: Some(20),
        output: Some(5),
        ..Default::default()
    };
    let error = reconcile(&stack.deps, &hold, Some(&usage), None)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("left unsettled: harness_budget_ledger/wfo:o1:")
            && !error.contains("harness_budget/own"),
        "{error}"
    );
    let own = || {
        let row = stack.data.lock().unwrap().get("harness_budget", "own");
        (row["used_tokens"].as_u64(), row["reserved_tokens"].as_u64())
    };
    assert_eq!(own(), (Some(25), Some(0)));
    stack.data.lock().unwrap().state.insert(key, row);

    reconcile(&stack.deps, &hold, Some(&usage), None)
        .await
        .unwrap();
    assert_eq!(own(), (Some(25), Some(0)));
    let tokens = ledger_report(&stack, "wfo:o1").await.tokens;
    assert_eq!((tokens.used, tokens.reserved), (25, 0));
}

/// Prevents: the engine's `_caller_worker_id`, added to every payload a
/// handler receives, refusing each raise the workflow worker makes.
#[test]
fn a_raise_parses_with_the_caller_the_engine_adds() {
    let request: super::super::budget::BudgetRaiseRequest = serde_json::from_value(json!({
        "id": "wfo:o1", "max_total_tokens": 300, "_caller_worker_id": "w_1",
    }))
    .unwrap();
    assert_eq!(
        (request.id.as_str(), request.max_total_tokens),
        ("wfo:o1", Some(300))
    );
}

/// What the workflow worker sends (`workflow/src/budget.rs`, `apply_to_send`):
/// one key this struct does not know would refuse every node of a capped run.
#[test]
fn the_ledgers_the_workflow_worker_sends_parse() {
    for sent in [
        json!({"id": "wf:r1", "max_cost_usd": 1.5}),
        json!({"id": "wfo:o", "max_total_tokens": 1000, "max_cost_usd": 0.5}),
        json!({"id": "wfo:o", "max_total_tokens": 1000, "max_parallel": 2}),
    ] {
        let ledger: crate::types::turn::BudgetLedger =
            serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(serde_json::to_value(ledger).unwrap(), sent);
    }
}

/// Prevents: a settle retried after its first write landed writing again, and
/// failing its turn when that needless write times out too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settle_retried_after_a_write_that_landed_writes_nothing() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 10, 5).await.unwrap() else {
        panic!("the ledger has room");
    };
    stack.data.lock().unwrap().time_out_ledger_sets = vec![true, true];
    reconcile(&stack.deps, &hold, None, None).await.unwrap();
    assert_eq!(stack.data.lock().unwrap().time_out_ledger_sets, [true]);
    let tokens = ledger_report(&stack, "wfo:o1").await.tokens;
    assert_eq!((tokens.used, tokens.reserved), (15, 0));
}

/// Prevents: a reserve whose write landed with its answer lost leaving that
/// hold to be charged though the provider was never called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reserve_whose_write_fails_releases_what_it_wrote() {
    use crate::budget::reserve;
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    stack.data.lock().unwrap().time_out_ledger_sets = vec![true];
    let error = reserve(&stack.deps, &turn, 10, 5).await.unwrap_err();
    assert!(error.to_string().contains("timed out"), "{error}");
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!(
        (
            report.tokens.used,
            report.tokens.reserved,
            report.stranded.tokens
        ),
        (0, 0, 0)
    );

    // A release that fails too leaves the reserve's own error.
    stack.data.lock().unwrap().time_out_ledger_sets = vec![false, false, true];
    let error = reserve(&stack.deps, &turn, 10, 5)
        .await
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("timed out") && !error.contains("left unsettled"),
        "{error}"
    );
}

/// Left open, a reservation fails its turn and is charged in full.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settle_whose_write_times_out_once_is_retried_and_charges_once() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    for landed in [false, true] {
        let stack = Stack::new().await;
        let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
        let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 10, 5).await.unwrap()
        else {
            panic!("the ledger has room");
        };
        stack.data.lock().unwrap().time_out_ledger_sets = vec![landed];
        let usage = crate::types::event::Usage {
            input: Some(8),
            output: Some(2),
            ..Default::default()
        };
        reconcile(&stack.deps, &hold, Some(&usage), None)
            .await
            .unwrap();
        let tokens = ledger_report(&stack, "wfo:o1").await.tokens;
        assert_eq!((tokens.used, tokens.reserved), (10, 0), "landed: {landed}");
    }
}

/// T10: the generation a restart cut off may have been billed, and nothing
/// is left to settle it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reservation_stranded_by_a_restart_is_charged_in_full_on_an_objective_ledger_and_reported_apart()
 {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    priced_model(&stack);
    let ledger = crate::types::turn::BudgetLedger {
        id: "wfo:o1".into(),
        max_total_tokens: Some(1_000),
        max_cost_usd: Some(1.0),
        max_parallel: None,
    };
    let turn = ledger_turn(&stack, "a", None, &ledger).await;
    // 100 in and 50 out cost at most $0.06.
    let ReserveOutcome::Reserved(lost) = reserve(&stack.deps, &turn, 100, 50).await.unwrap() else {
        panic!("the ledger has room");
    };
    strand(&stack, "wfo:o1");
    let ReserveOutcome::Reserved(live) = reserve(&stack.deps, &turn, 10, 5).await.unwrap() else {
        panic!("the ledger has room");
    };
    let report = serde_json::to_value(ledger_report(&stack, "wfo:o1").await).unwrap();
    assert_eq!(
        report["tokens"],
        json!({"total": 1_000, "used": 150, "reserved": 15, "remaining": 835})
    );
    assert_eq!(report["stranded"], json!({"tokens": 150, "cost_usd": 0.06}));
    assert_eq!(report["cost_usd"]["used"], json!(0.06));

    // Were the cut-off generation's settle to arrive after all, it would
    // charge nothing twice; the live one settles as usual.
    reconcile(&stack.deps, &lost, None, None).await.unwrap();
    reconcile(&stack.deps, &live, None, None).await.unwrap();
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!(
        (
            report.tokens.used,
            report.tokens.reserved,
            report.stranded.tokens
        ),
        (165, 0, 150)
    );
}

/// `wf:` ledgers keep today's behaviour: a hold left by a restart stays
/// until the run ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_ledger_ignores_entries_of_another_process() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wf:r1", 100)).await;
    let ReserveOutcome::Reserved(_) = reserve(&stack.deps, &turn, 30, 10).await.unwrap() else {
        panic!("the ledger has room");
    };
    strand(&stack, "wf:r1");
    let ReserveOutcome::Reserved(_) = reserve(&stack.deps, &turn, 10, 5).await.unwrap() else {
        panic!("the ledger has room");
    };
    let report = ledger_report(&stack, "wf:r1").await;
    assert_eq!(
        (
            report.tokens.used,
            report.tokens.reserved,
            report.stranded.tokens
        ),
        (0, 55, 0)
    );
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wf:r1");
    assert_eq!(row["open"].as_object().unwrap().len(), 2);
}

/// Prevents: an objective reading as not spent while a dead process's
/// reservation still holds its room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spent_reading_sees_stranded_entries() {
    use super::super::budget::{BudgetLedgerRequest, get};
    use crate::budget::{BudgetRejection, ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    let ReserveOutcome::Reserved(_cut_off) = reserve(&stack.deps, &turn, 60, 40).await.unwrap()
    else {
        panic!("100 of 100 fit");
    };
    strand(&stack, "wfo:o1");
    let read = get(
        &stack.deps,
        BudgetLedgerRequest {
            id: "wfo:o1".into(),
        },
    )
    .await
    .unwrap();
    let read = serde_json::to_value(read).unwrap();
    assert_eq!(
        read["tokens"],
        json!({"total": 100, "used": 100, "reserved": 0, "remaining": 0})
    );
    assert_eq!(read["stranded"], json!({"tokens": 100, "cost_usd": 0.0}));
    // The reading stored what it recovered.
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wfo:o1");
    assert_eq!(
        (row["used_tokens"].as_u64(), row["reserved_tokens"].as_u64()),
        (Some(100), Some(0))
    );
    assert!(row["open"].as_object().unwrap().is_empty());
    // Spent: the next generation is refused at once, not told to wait.
    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        reserve(&stack.deps, &turn, 1, 1),
    )
    .await
    .expect("refused without waiting")
    .unwrap();
    assert!(matches!(
        refused,
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
}

/// Prevents: a generation on a spent objective waiting for a dead process's
/// reservation until its node times out, when nothing reads the ledger first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reserve_alone_charges_a_stranded_entry_and_refuses_a_spent_objective() {
    use crate::budget::{BudgetRejection, ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let turn = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    let ReserveOutcome::Reserved(_cut_off) = reserve(&stack.deps, &turn, 60, 40).await.unwrap()
    else {
        panic!("100 of 100 fit");
    };
    strand(&stack, "wfo:o1");
    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        reserve(&stack.deps, &turn, 1, 1),
    )
    .await
    .expect("refused without waiting")
    .unwrap();
    assert!(matches!(
        refused,
        ReserveOutcome::Rejected(BudgetRejection::Exceeded(_))
    ));
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wfo:o1");
    assert_eq!(
        (
            row["used_tokens"].as_u64(),
            row["reserved_tokens"].as_u64(),
            row["stranded_tokens"].as_u64()
        ),
        (Some(100), Some(0), Some(100))
    );
}

/// `harness::budget::raise` as the workflow worker calls it.
async fn raise_as_workflow(
    stack: &Stack,
    request: Value,
) -> Result<Option<super::super::budget::BudgetReport>, HarnessError> {
    iii_sdk::scope(
        invocation_from("workflow"),
        super::super::budget::raise(&stack.deps, serde_json::from_value(request).unwrap()),
    )
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raise_lifts_the_limit_and_a_session_frozen_before_it_still_reserves() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let before = ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    let join = |session: &'static str, tokens| {
        let deps = stack.deps.clone();
        async move {
            let mut options = crate::types::turn::tests::record().options;
            crate::budget::prepare_root(
                &deps,
                session,
                &mut options,
                None,
                Some(&tokens_ledger("wfo:o1", tokens)),
            )
            .await
            .map_err(|error| error.to_string())
        }
    };
    // Never raised, a ledger's limits compare by equality, as today.
    let lower = join("early", 50).await.unwrap_err();
    assert!(
        lower.contains("already exists with other limits"),
        "{lower}"
    );

    let raised = raise_as_workflow(&stack, json!({"id": "wfo:o1", "max_total_tokens": 300}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (raised.tokens.total, raised.tokens.remaining),
        (Some(300), Some(300))
    );
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wfo:o1");
    assert_eq!(
        (row["max_total_tokens"].as_u64(), row["limits_rev"].as_u64()),
        (Some(300), Some(1))
    );

    // Frozen at 100, the session draws on the raised 300.
    let ReserveOutcome::Reserved(_cut_off) = reserve(&stack.deps, &before, 150, 50).await.unwrap()
    else {
        panic!("200 fits under the raised cap");
    };
    // A session joins with limits at most the stored ones, never above.
    join("b", 100).await.unwrap();
    join("c", 300).await.unwrap();
    join("early", 50).await.unwrap();
    let above = join("d", 301).await.unwrap_err();
    assert!(
        above.contains("already exists with other limits"),
        "{above}"
    );

    // The reply of a raise counts what a restart stranded.
    strand(&stack, "wfo:o1");
    let raised = raise_as_workflow(&stack, json!({"id": "wfo:o1", "max_total_tokens": 400}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((raised.tokens.used, raised.tokens.reserved), (200, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raise_below_the_stored_limit_or_on_an_uncapped_dimension_is_refused() {
    let stack = Stack::new().await;
    priced_model(&stack);
    let ledger = crate::types::turn::BudgetLedger {
        id: "wfo:o1".into(),
        max_total_tokens: None,
        max_cost_usd: Some(0.25),
        max_parallel: None,
    };
    ledger_turn(&stack, "a", None, &ledger).await;
    for (request, text) in [
        // $0.2499999 floors to 249,999 micro-dollars, below the stored 250,000.
        (
            json!({"id": "wfo:o1", "max_cost_usd": 0.249_999_9}),
            "max_cost_usd cannot be lowered",
        ),
        (
            json!({"id": "wfo:o1", "max_total_tokens": 1_000}),
            "max_total_tokens cannot be raised: the ledger has no max_total_tokens cap",
        ),
        (
            json!({"id": "wfo:o1", "max_cost_usd": 1.0, "max_total_tokens": 1_000}),
            "max_total_tokens cannot be raised",
        ),
        (
            json!({"id": "wfo:o1"}),
            "a raise needs max_total_tokens, max_cost_usd or max_parallel",
        ),
    ] {
        let error = raise_as_workflow(&stack, request)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("harness/invalid_request") && error.contains(text),
            "{error}"
        );
    }
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wfo:o1");
    assert_eq!(row["max_cost_microusd"].as_u64(), Some(250_000));
    assert_eq!(row["limits_rev"].as_u64(), Some(0));
    // $0.2500009 floors to the stored cap: not a lowering.
    let same = raise_as_workflow(&stack, json!({"id": "wfo:o1", "max_cost_usd": 0.250_000_9}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(same.cost_usd.total, Some(0.25));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raise_by_any_caller_but_the_workflow_worker_is_refused() {
    use super::super::budget::{BudgetRaiseRequest, raise};
    let stack = Stack::new().await;
    ledger_turn(&stack, "a", None, &tokens_ledger("wfo:o1", 100)).await;
    let request = || {
        serde_json::from_value::<BudgetRaiseRequest>(
            json!({"id": "wfo:o1", "max_total_tokens": 1_000}),
        )
        .unwrap()
    };
    let mut refusals = vec![raise(&stack.deps, request()).await.unwrap_err()];
    for worker in ["harness", "approval-gate"] {
        refusals.push(
            iii_sdk::scope(invocation_from(worker), raise(&stack.deps, request()))
                .await
                .unwrap_err(),
        );
    }
    for refused in refusals {
        let refused = refused.to_string();
        assert!(
            refused.contains("harness::budget::raise is reserved for the workflow worker"),
            "{refused}"
        );
    }
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wfo:o1");
    assert_eq!(row["max_total_tokens"].as_u64(), Some(100));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raise_of_a_missing_ledger_answers_null() {
    let stack = Stack::new().await;
    let answer = raise_as_workflow(&stack, json!({"id": "wfo:none", "max_total_tokens": 10}))
        .await
        .unwrap();
    assert_eq!(answer, None);
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .get(LEDGER_SCOPE, "wfo:none")
            .is_null()
    );
}

/// Objective ledger `wfo:o1` that lets `max_parallel` generations run at once.
fn parallel_ledger(tokens: Option<u64>, max_parallel: u32) -> crate::types::turn::BudgetLedger {
    crate::types::turn::BudgetLedger {
        id: "wfo:o1".into(),
        max_total_tokens: tokens,
        max_cost_usd: None,
        max_parallel: Some(max_parallel),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_parallel_makes_the_next_generation_wait_until_one_settles() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let ledger = parallel_ledger(Some(10_000), 1);
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    let b = ledger_turn(&stack, "b", None, &ledger).await;
    let ReserveOutcome::Reserved(first) = reserve(&stack.deps, &a, 10, 5).await.unwrap() else {
        panic!("the slot is free");
    };
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &b, 10, 5).await });
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(
        !waiting.is_finished(),
        "one generation is in flight: the limit"
    );
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!((report.max_parallel, report.open), (Some(1), Some(1)));

    reconcile(&stack.deps, &first, None, None).await.unwrap();
    let granted = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("granted once the first settles")
        .unwrap()
        .unwrap();
    assert!(matches!(granted, ReserveOutcome::Reserved(_)));
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!(
        (report.open, report.tokens.used, report.tokens.reserved),
        (Some(1), 15, 15)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn max_parallel_counts_two_runs_of_one_objective_together() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let stack = Stack::new().await;
    let ledger = parallel_ledger(None, 2);
    let (held, peak) = (
        std::sync::Arc::new(AtomicUsize::new(0)),
        std::sync::Arc::new(AtomicUsize::new(0)),
    );
    let mut nodes = Vec::new();
    // Two node sessions of each of two runs that name the same objective.
    for session in ["run1-a", "run1-b", "run2-a", "run2-b"] {
        let turn = ledger_turn(&stack, session, None, &ledger).await;
        let (deps, held, peak) = (stack.deps.clone(), held.clone(), peak.clone());
        nodes.push(tokio::spawn(async move {
            for _ in 0..2 {
                let ReserveOutcome::Reserved(hold) = reserve(&deps, &turn, 10, 5).await.unwrap()
                else {
                    panic!("no token cap: only slots make it wait");
                };
                peak.fetch_max(held.fetch_add(1, SeqCst) + 1, SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                // Counted out before the slot frees, so the count never runs ahead.
                held.fetch_sub(1, SeqCst);
                reconcile(&deps, &hold, None, None).await.unwrap();
            }
        }));
    }
    for node in tokio::time::timeout(
        std::time::Duration::from_secs(20),
        futures_util::future::join_all(nodes),
    )
    .await
    .expect("every generation gets a slot")
    {
        node.unwrap();
    }
    assert_eq!(peak.load(SeqCst), 2, "never more than the limit at once");
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!((report.open, report.tokens.used), (Some(0), 120));
}

/// Prevents: a spent objective with a busy slot telling its generations to
/// wait instead of failing them with the budget's reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reservation_over_the_limit_is_refused_before_it_waits_for_a_slot() {
    use crate::budget::{BudgetRejection, ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let ledger = parallel_ledger(Some(100), 1);
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    let b = ledger_turn(&stack, "b", None, &ledger).await;
    let ReserveOutcome::Reserved(spent) = reserve(&stack.deps, &a, 50, 20).await.unwrap() else {
        panic!("the slot is free");
    };
    reconcile(&stack.deps, &spent, None, None).await.unwrap();
    let ReserveOutcome::Reserved(_busy) = reserve(&stack.deps, &a, 5, 5).await.unwrap() else {
        panic!("80 of 100 fit");
    };
    // 70 used + 35 > 100: no settle can make room, whatever the slot does.
    let refused = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        reserve(&stack.deps, &b, 25, 10),
    )
    .await
    .expect("refused without waiting for the slot")
    .unwrap();
    let ReserveOutcome::Rejected(BudgetRejection::Exceeded(reason)) = refused else {
        panic!("refused on the budget: {refused:?}");
    };
    assert!(reason.contains("100-token budget"), "{reason}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_frees_the_slots_of_the_old_process() {
    use crate::budget::{ReserveOutcome, reserve};
    let stack = Stack::new().await;
    let ledger = parallel_ledger(None, 1);
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    let b = ledger_turn(&stack, "b", None, &ledger).await;
    let ReserveOutcome::Reserved(_cut_off) = reserve(&stack.deps, &a, 100, 50).await.unwrap()
    else {
        panic!("the slot is free");
    };
    strand(&stack, "wfo:o1");
    let granted = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        reserve(&stack.deps, &b, 10, 5),
    )
    .await
    .expect("the old process's slot is free")
    .unwrap();
    assert!(matches!(granted, ReserveOutcome::Reserved(_)));
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!(
        (
            report.open,
            report.tokens.used,
            report.tokens.reserved,
            report.stranded.tokens
        ),
        (Some(1), 150, 15, 150)
    );
}

/// Prevents: a reservation this process will never settle (a settle that
/// failed twice) holding an objective's slot until a clock says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reservation_whose_settle_failed_frees_its_slot_once_its_turn_lets_go() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let ledger = parallel_ledger(Some(1_000), 1);
    let a = ledger_turn(&stack, "a", None, &ledger).await;
    let b = ledger_turn(&stack, "b", None, &ledger).await;
    let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &a, 100, 50).await.unwrap() else {
        panic!("the slot is free");
    };
    // Both tries time out before they land.
    stack.data.lock().unwrap().time_out_ledger_sets = vec![false, false];
    reconcile(&stack.deps, &hold, None, None).await.unwrap_err();
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &b, 10, 5).await });
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(
        !waiting.is_finished(),
        "a turn that can still settle keeps its slot"
    );

    drop(hold);
    let granted = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("granted once nothing can settle the entry")
        .unwrap()
        .unwrap();
    assert!(matches!(granted, ReserveOutcome::Reserved(_)));
    let report = ledger_report(&stack, "wfo:o1").await;
    assert_eq!(
        (
            report.open,
            report.tokens.used,
            report.tokens.reserved,
            report.stranded.tokens
        ),
        (Some(1), 150, 15, 150)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_parallel_on_a_run_ledger_is_refused() {
    let stack = Stack::new().await;
    let (on_a_run, zero) = iii_sdk::scope(invocation_from("workflow"), async {
        (
            handle(
                &stack.deps,
                ledger_send(
                    "node-a",
                    json!({"id": "wf:r1", "max_total_tokens": 100, "max_parallel": 2}),
                ),
            )
            .await
            .unwrap_err()
            .to_string(),
            handle(
                &stack.deps,
                ledger_send("node-b", json!({"id": "wfo:o1", "max_parallel": 0})),
            )
            .await
            .unwrap_err()
            .to_string(),
        )
    })
    .await;
    assert!(
        on_a_run.contains("harness/invalid_request")
            && on_a_run.contains(
                "max_parallel is accepted only on an objective ledger (an id starting with wfo:)"
            ),
        "{on_a_run}"
    );
    assert!(zero.contains("max_parallel must be at least 1"), "{zero}");
    for id in ["wf:r1", "wfo:o1"] {
        assert!(stack.data.lock().unwrap().get(LEDGER_SCOPE, id).is_null());
    }

    ledger_turn(&stack, "a", None, &tokens_ledger("wf:r1", 100)).await;
    let raise = raise_as_workflow(&stack, json!({"id": "wf:r1", "max_parallel": 2}))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        raise.contains("max_parallel is accepted only on an objective ledger"),
        "{raise}"
    );
    let row = stack.data.lock().unwrap().get(LEDGER_SCOPE, "wf:r1");
    assert!(row.get("max_parallel").is_none(), "{row}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ledger_with_only_max_parallel_caps_no_tokens() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    iii_sdk::scope(
        invocation_from("workflow"),
        handle(
            &stack.deps,
            ledger_send("node-a", json!({"id": "wfo:o1", "max_parallel": 2})),
        ),
    )
    .await
    .unwrap();
    let turn = ledger_turn(&stack, "b", None, &parallel_ledger(None, 2)).await;
    let ReserveOutcome::Reserved(hold) = reserve(&stack.deps, &turn, 5_000_000, 1_000_000)
        .await
        .unwrap()
    else {
        panic!("no token or cost cap");
    };
    reconcile(&stack.deps, &hold, None, None).await.unwrap();
    let report = serde_json::to_value(ledger_report(&stack, "wfo:o1").await).unwrap();
    assert_eq!(
        report,
        json!({
            "id": "wfo:o1",
            "tokens": {"total": null, "used": 6_000_000, "reserved": 0, "remaining": null},
            "cost_usd": {"total": null, "used": 0.0, "reserved": 0.0, "remaining": null},
            "stranded": {"tokens": 0, "cost_usd": 0.0},
            "max_parallel": 2,
            "open": 0,
        })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_raise_changes_max_parallel_up_and_down() {
    use crate::budget::{ReserveOutcome, reconcile, reserve};
    let stack = Stack::new().await;
    let frozen = ledger_turn(&stack, "a", None, &parallel_ledger(Some(1_000), 1)).await;
    let join = |session: &'static str, max_parallel| {
        let deps = stack.deps.clone();
        async move {
            let mut options = crate::types::turn::tests::record().options;
            crate::budget::prepare_root(
                &deps,
                session,
                &mut options,
                None,
                Some(&parallel_ledger(Some(1_000), max_parallel)),
            )
            .await
            .map_err(|error| error.to_string())
        }
    };
    // Never raised, max_parallel compares by equality like the other limits.
    let other = join("early", 2).await.unwrap_err();
    assert!(
        other.contains("already exists with other limits"),
        "{other}"
    );

    let up = raise_as_workflow(&stack, json!({"id": "wfo:o1", "max_parallel": 2}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((up.max_parallel, up.tokens.total), (Some(2), Some(1_000)));
    // The session frozen with 1 runs two generations at once.
    let mut holds = Vec::new();
    for _ in 0..2 {
        let ReserveOutcome::Reserved(hold) = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            reserve(&stack.deps, &frozen, 10, 5),
        )
        .await
        .expect("a slot is free")
        .unwrap() else {
            panic!("a slot is free");
        };
        holds.push(hold);
    }
    // After a raise, max_parallel is not compared: either value joins.
    join("early", 2).await.unwrap();
    join("b", 1).await.unwrap();

    let down = raise_as_workflow(&stack, json!({"id": "wfo:o1", "max_parallel": 1}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((down.max_parallel, down.open), (Some(1), Some(2)));
    let deps = stack.deps.clone();
    let waiting = tokio::spawn(async move { reserve(&deps, &frozen, 10, 5).await });
    reconcile(&stack.deps, &holds.pop().unwrap(), None, None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(
        !waiting.is_finished(),
        "one is still in flight: the new limit"
    );
    reconcile(&stack.deps, &holds.pop().unwrap(), None, None)
        .await
        .unwrap();
    let granted = tokio::time::timeout(std::time::Duration::from_secs(5), waiting)
        .await
        .expect("granted once both settle")
        .unwrap()
        .unwrap();
    assert!(matches!(granted, ReserveOutcome::Reserved(_)));

    // An objective created without one gets one; zero is refused.
    ledger_turn(&stack, "c", None, &tokens_ledger("wfo:o2", 100)).await;
    let set = raise_as_workflow(&stack, json!({"id": "wfo:o2", "max_parallel": 3}))
        .await
        .unwrap()
        .unwrap();
    assert_eq!((set.max_parallel, set.tokens.total), (Some(3), Some(100)));
    let zero = raise_as_workflow(&stack, json!({"id": "wfo:o2", "max_parallel": 0}))
        .await
        .unwrap_err()
        .to_string();
    assert!(zero.contains("max_parallel must be at least 1"), "{zero}");
}

/// The workflow worker's own delivery of a node message naming `id`.
async fn deliver_on_ledger(
    stack: &Stack,
    session: &str,
    id: &str,
) -> Result<StartOutcome, HarnessError> {
    let cfg = stack.deps.cfg().await;
    let mut options = crate::types::turn::tests::record().options;
    options.budget_ledger = Some(tokens_ledger(id, 100));
    let message = normalize_message(MessageInput::Text("run the node".into()))?;
    deliver(
        &stack.deps,
        &cfg,
        session,
        options,
        Delivery {
            channel: DeliveryChannel::Direct,
            continuation_entry_id: None,
            message: &message,
            entry_id: None,
            origin: None,
            sender: None,
            lineage: &TurnLineage::default(),
            caller_holds_session_lock: false,
            skills_explicit: false,
            written_at: None,
            keyed: false,
            inherits_prompt: false,
            budget_ledger: Some(id),
            voice: None,
        },
    )
    .await
    .map(|(outcome, _)| outcome)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ledger_send_never_merges_into_or_queues_onto_another_ledgers_turn() {
    let stack = Stack::new().await;
    // An agent seeded the node's session first with a plain send: the run's
    // message would merge into (or queue onto) that unmetered turn.
    for status in [TurnStatus::AwaitingFunctions, TurnStatus::Running] {
        stack.reset("node", status).await;
        let error = deliver_on_ledger(&stack, "node", "wf:r1")
            .await
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.starts_with(
                "harness/invalid_request: options.budget_ledger wf:r1 cannot join session node: \
                 its turn charges no budget ledger"
            ),
            "{status:?}: {error}"
        );
    }
    {
        let data = stack.data.lock().unwrap();
        assert!(!data.messages.contains_key("node"));
        assert!(
            !data
                .state
                .keys()
                .any(|(scope, _)| scope == crate::state::QUEUE_SCOPE)
        );
    }

    // A live turn on the same ledger takes the message; on another it does not.
    let mut node = ledger_turn(&stack, "node-b", None, &tokens_ledger("wf:r1", 100)).await;
    node.turn_id = "t-node-b".into();
    crate::state::put_turn(&stack.deps.iii, &node, 1000)
        .await
        .unwrap();
    let error = deliver_on_ledger(&stack, "node-b", "wf:r2")
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("its turn charges budget ledger wf:r1"),
        "{error}"
    );
    let merged = deliver_on_ledger(&stack, "node-b", "wf:r1").await.unwrap();
    assert!(merged.merged && !merged.queued);
    assert_eq!(merged.turn_id, "t-node-b");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parentless_spawn_that_retasks_a_session_keeps_its_run_ledger() {
    let stack = Stack::new().await;
    let mut node = ledger_turn(&stack, "node", None, &tokens_ledger("wf:r1", 100)).await;
    node.turn_id = "t-node".into();
    node.status = TurnStatus::Completed;
    crate::state::put_turn(&stack.deps.iii, &node, 1000)
        .await
        .unwrap();
    let request: crate::functions::spawn::SpawnRequest = serde_json::from_value(
        json!({"session_id": "node", "task": "check it again", "model": "m"}),
    )
    .unwrap();
    let child = crate::subagent::spawn_child(&stack.deps, &request, None)
        .await
        .unwrap();
    assert!(child.reused);
    let seeded = crate::state::get_turn(&stack.deps.iii, "node", 1000)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(seeded.turn_id, "t-node");
    assert_eq!(
        seeded.options.budget_ledger,
        Some(tokens_ledger("wf:r1", 100))
    );
}

mod child_reports {
    use super::*;
    use crate::child_report::tests::report_binding;
    use crate::child_report::{ChildEnded, Mode};

    /// A report `owner` holds on `child`, stored and counted like a spawn's.
    async fn observe_report(stack: &Stack, id: &str, owner: &str, child: &str, mode: Mode) {
        let mut b = report_binding(id, owner, child, mode);
        b.created_at = AgentMessage::now_ms();
        b.lifecycle.expires_at = Some(b.created_at + crate::child_report::EXPIRY_MS);
        reserve(stack, b).await;
    }

    async fn reserve(stack: &Stack, b: crate::bindings::Binding) {
        let outcome = stack.deps.bindings().await.reserve(&b).await.unwrap();
        assert!(matches!(outcome, crate::bindings::ReserveOutcome::Reserved));
    }

    /// The owner's own once observer on a state change, which notifies and parks it.
    async fn observe_own_session(stack: &Stack, id: &str, owner: &str) {
        let mut b = report_binding(id, owner, "unused", Mode::All);
        b.source = Some(crate::bindings::SourceSpec {
            function_id: crate::bindings::STATE_ON_CHANGED_FN.into(),
            namespace: None,
            args: None,
            filters: None,
        });
        b.dedup_key = None;
        b.created_at = AgentMessage::now_ms();
        b.lifecycle.expires_at = Some(b.created_at + crate::child_report::EXPIRY_MS);
        reserve(stack, b).await;
    }

    /// A finished turn of `session` that parks on its observers.
    async fn park(stack: &Stack, session: &str) {
        stack.reset(session, TurnStatus::Completed).await;
    }

    async fn stored(stack: &Stack, session: &str) -> crate::types::turn::TurnRecord {
        crate::state::get_turn_unhydrated(&stack.deps.iii, session, 1000)
            .await
            .unwrap()
            .unwrap()
    }

    async fn put(stack: &Stack, record: &crate::types::turn::TurnRecord) {
        crate::state::put_turn(&stack.deps.iii, record, 1000)
            .await
            .unwrap();
    }

    /// The engine's delivery of the stamped report event: every report observing it gets
    /// its envelope through the deliver hop, all at once.
    async fn observe_end(stack: &Stack, child: &crate::types::turn::TurnRecord) {
        let event: ChildEnded = crate::child_report::ended(child, true).unwrap();
        let ids: Vec<String> = stack
            .data
            .lock()
            .unwrap()
            .state
            .iter()
            .filter(|((scope, _), _)| scope == crate::state::BINDING_SCOPE)
            .filter_map(|(_, v)| serde_json::from_value::<crate::bindings::Binding>(v.clone()).ok())
            .filter(|b| {
                b.source.as_ref().is_some_and(|s| {
                    s.function_id == crate::child_report::SOURCE_ID
                        && s.filter_eq("input.session_id") == Some(&json!(event.session_id))
                        && s.filter_eq("input.parent_session_id")
                            == Some(&json!(event.parent_session_id))
                })
            })
            .map(|b| b.id)
            .collect();
        let deliveries = ids
            .iter()
            .map(|id| deliver_one(stack, id, &event.parent_session_id, json!(event)));
        for result in futures_util::future::join_all(deliveries).await {
            assert!(result.gate.as_deref() != Some("caller"), "{result:?}");
        }
    }

    /// One activation of report `id`: `event` in an envelope stamped for `stamp`.
    async fn deliver_one(
        stack: &Stack,
        id: &str,
        stamp: &str,
        event: Value,
    ) -> crate::functions::observer_deliver::DeliverResult {
        let envelope = json!({
            "observer_id": id,
            "activation_id": format!("a_{id}"),
            "function_id": crate::child_report::SOURCE_ID,
            "invocation_id": "i_1",
            "status": "success",
            "caller": { "worker_name": crate::engine_worker_name() },
            "metadata": { "__harness_session": stamp },
            "input": event,
            "output": event,
            "started_at_ms": 1,
            "duration_ms": 1.0,
        });
        crate::functions::observer_deliver::deliver(
            &stack.deps,
            crate::functions::observer_deliver::DeliverInput(envelope),
            Some(json!({ "__binding": id })),
        )
        .await
        .unwrap()
    }

    /// `child`'s final record for display parent `parent`: ended for good just now,
    /// with `reply`, stored.
    async fn store_end(
        stack: &Stack,
        parent: &str,
        child: &str,
        status: &str,
        reply: &str,
    ) -> crate::types::turn::TurnRecord {
        let mut r = crate::types::turn::tests::record();
        r.session_id = child.into();
        r.turn_id = format!("t-{child}");
        r.status = match status {
            "failed" => TurnStatus::Failed,
            "cancelled" => TurnStatus::Cancelled,
            _ => TurnStatus::Completed,
        };
        r.result = Some(json!(reply));
        r.updated_at = AgentMessage::now_ms();
        r.exchange_finished = true;
        if status == "failed" {
            r.result_error = Some("boom".into());
        }
        r.display_parent_session_id = Some(parent.into());
        put(stack, &r).await;
        r
    }

    /// The notifications `session` got, once `n` came or after 8 s.
    async fn fires_after_retry(stack: &Stack, session: &str, n: usize) -> Vec<(String, String)> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        while fires(stack, session).len() < n && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        fires(stack, session)
    }

    fn text_of(entry: &Value) -> String {
        entry["message"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// The notifications a session got, by entry id.
    fn fires(stack: &Stack, session: &str) -> Vec<(String, String)> {
        stack
            .data
            .lock()
            .unwrap()
            .messages
            .get(session)
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let id = e["entry_id"].as_str()?;
                id.starts_with("e_fire_")
                    .then(|| (id.to_string(), text_of(e)))
            })
            .collect()
    }

    fn entry_ids(stack: &Stack, session: &str) -> Vec<String> {
        stack
            .data
            .lock()
            .unwrap()
            .messages
            .get(session)
            .into_iter()
            .flatten()
            .filter_map(|e| e["entry_id"].as_str().map(str::to_string))
            .collect()
    }

    async fn stored_binding(stack: &Stack, id: &str) -> Option<crate::bindings::Binding> {
        stack.deps.bindings().await.get(id).await.unwrap()
    }

    /// A parked parent closed by the stop closer: cancelled, its exchange over, one notice.
    async fn assert_closed_cancelled(stack: &Stack, session: &str) {
        let record = stored(stack, session).await;
        assert_eq!(record.status, TurnStatus::Cancelled);
        assert!(record.exchange_finished);
        let stopped = format!("e_{}_stopped", record.turn_id);
        assert_eq!(
            entry_ids(stack, session)
                .iter()
                .filter(|id| **id == stopped)
                .count(),
            1
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_finished_child_notifies_its_parked_parent_with_the_reply() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        let fired = fires(&stack, "p");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].0, "e_fire_cr_t_call-1_1");
        assert!(
            fired[0]
                .1
                .starts_with("[notification] child Reader finished: session c"),
            "{}",
            fired[0].1
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redelivered_child_end_reports_once() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        assert!(
            deliver_one(&stack, "cr_t_call-1", "p", event.clone())
                .await
                .delivered
        );
        let replay = deliver_one(&stack, "cr_t_call-1", "p", event).await;
        assert!(!replay.delivered, "{replay:?}");
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retasked_child_reports_on_a_new_entry() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t1_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "one").await;
        observe_end(&stack, &c).await;
        // The notified turn ran and parked again before the re-task.
        park(&stack, "p").await;
        observe_report(&stack, "cr_t2_call-2", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "two").await;
        observe_end(&stack, &c).await;
        let fired = fires(&stack, "p");
        let ids: Vec<_> = fired.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["e_fire_cr_t1_call-1_1", "e_fire_cr_t2_call-2_1"]);
        assert!(fired[0].1.contains("reply:\none\n"));
        assert!(fired[1].1.contains("reply:\ntwo\n"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retask_observed_after_the_child_ended_is_left_for_its_own_turn() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t1_call-1", "p", "c", Mode::Failures).await;
        let first = store_end(&stack, "p", "c", "completed", "one").await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        observe_report(&stack, "cr_t2_call-2", "p", "c", Mode::All).await;
        observe_end(&stack, &first).await;
        assert!(fires(&stack, "p").is_empty());
        assert!(stored_binding(&stack, "cr_t1_call-1").await.is_none());
        let pending = stored_binding(&stack, "cr_t2_call-2").await.unwrap();
        assert_eq!(pending.fires, 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retask_merged_into_a_display_child_still_reports() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        // A direct spawn that names `p` runs with no parent link of its own.
        let mut c = crate::types::turn::tests::record();
        c.session_id = "c".into();
        c.turn_id = "t-c".into();
        c.status = TurnStatus::Completed;
        c.display_parent_session_id = Some("p".into());
        c.result = Some(json!("42"));
        c.updated_at = AgentMessage::now_ms();
        c.exchange_finished = true;
        put(&stack, &c).await;
        observe_end(&stack, &c).await;
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_merged_retask_is_reported_once() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t1_call-1", "p", "c", Mode::All).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        observe_report(&stack, "cr_t1_call-2", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        let fired = fires(&stack, "p");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].0, "e_fire_cr_t1_call-1_1");
        assert!(stored_binding(&stack, "cr_t1_call-1").await.is_none());
        assert!(stored_binding(&stack, "cr_t1_call-2").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_childs_report_closes_its_parked_parent() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "cancelled", "").await;
        observe_end(&stack, &c).await;
        assert!(fires(&stack, "p").is_empty());
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        assert_closed_cancelled(&stack, "p").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_child_whose_parent_cannot_be_read_leaves_the_report_to_expire() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        stack.data.lock().unwrap().fail_turn_gets.insert("p".into());
        let c = store_end(&stack, "p", "c", "cancelled", "").await;
        observe_end(&stack, &c).await;
        // Its expiry still notifies or closes the parent; a silent retirement would strand it.
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_child_leaves_a_parent_with_other_observers_parked() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c1", Mode::All).await;
        observe_report(&stack, "cr_t_call-2", "p", "c2", Mode::All).await;
        let c = store_end(&stack, "p", "c1", "cancelled", "").await;
        observe_end(&stack, &c).await;
        let record = stored(&stack, "p").await;
        assert_eq!(record.status, TurnStatus::Completed);
        assert!(!record.exchange_finished);
        assert!(stored_binding(&stack, "cr_t_call-2").await.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_parent_gets_no_report() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        let mut record = stored(&stack, "p").await;
        record.abort = true;
        put(&stack, &record).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        assert!(fires(&stack, "p").is_empty());
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        assert_closed_cancelled(&stack, "p").await;
    }

    /// Child `c` of `p`, its turn ended on a question.
    async fn ended_on_question(stack: &Stack) -> crate::types::turn::TurnRecord {
        let mut c = store_end(stack, "p", "c", "completed", "").await;
        // As `reset` does: its next turn starts from this prompt.
        c.options.system_prompt = Some("Frozen delivery test prompt".into());
        c.options.system_prompt_ref = None;
        c.options.skill_context = None;
        c.options.functions = None;
        c.exchange_finished = false;
        c.ask_step = Some(c.step);
        c
    }

    /// Child `c` of `p` asks and waits for the answer.
    async fn child_waits(stack: &Stack) -> crate::types::turn::TurnRecord {
        park(stack, "p").await;
        observe_report(stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = ended_on_question(stack).await;
        put(stack, &c).await;
        let ask = json!({"questions":[{"header":"Builds","question":"How?",
            "options":[{"label":"Isolate"},{"label":"Allow-list"}]}]});
        let ask = serde_json::from_value(ask).unwrap();
        let entry = crate::ask_store::accept_from_turn(&stack.deps, &c, "q", &ask, false)
            .await
            .unwrap();
        assert_eq!(entry.parent_session_id.as_deref(), Some("p"));
        c
    }

    async fn question(stack: &Stack) -> crate::ask_store::Entry {
        crate::ask_store::find(&stack.deps, "c", "q")
            .await
            .unwrap()
            .unwrap()
    }

    // Prevents: a child that ended on its question reported as finished with
    // an empty reply, which uses up the one report its parent waits for.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_child_that_waits_for_an_answer_has_not_ended() {
        let stack = Stack::new().await;
        let c = child_waits(&stack).await;
        observe_end(&stack, &c).await;
        assert!(fires(&stack, "p").is_empty());
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_some());

        // The answer starts the turn whose end is the child's result.
        let answer = json!({"session_id":"c","question_id":"q","by":{"channel":"chat"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        let answer = serde_json::from_value(answer).unwrap();
        Box::pin(crate::ask_store::answer(&stack.deps, answer))
            .await
            .unwrap();
        assert_eq!(stored(&stack, "c").await.status, TurnStatus::Running);
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        let fired = fires(&stack, "p");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(fired[0].1.contains("42"), "{}", fired[0].1);
    }

    /// Child `c`, spawned by a turn of `p`, asks a question of `class`.
    async fn child_asks(stack: &Stack, class: &str) -> crate::ask_store::Entry {
        child_asks_with(stack, json!({"about": {"class": class}})).await
    }

    /// The same with these fields of the ask.
    async fn child_asks_with(stack: &Stack, fields: Value) -> crate::ask_store::Entry {
        observe_report(stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let mut c = ended_on_question(stack).await;
        c.ask_of_agent = true;
        c.depth = 1;
        c.parent = Some(crate::types::turn::ParentLink {
            session_id: "p".into(),
            turn_id: "t-p".into(),
            function_call_id: "call-1".into(),
        });
        put(stack, &c).await;
        let mut ask = json!({"questions":[{"header":"Builds","question":"How?",
            "options":[{"label":"Isolate"},{"label":"Allow-list"}]}]});
        for (field, value) in fields.as_object().unwrap() {
            ask[field] = value.clone();
        }
        let classed = crate::ask::names_class(&ask);
        // The judge that reconciles arguments may make a class that doesn't
        // exist a plain one.
        if ask["about"]["class"] == "credentials" {
            ask["about"]["class"] = json!("scope");
        }
        let ask = serde_json::from_value(ask).unwrap();
        crate::ask_store::accept_from_turn(&stack.deps, &c, "q", &ask, classed)
            .await
            .unwrap()
    }

    /// `p` may call anything, as an agent that spawns does.
    async fn parent_agent(stack: &Stack, status: TurnStatus) -> crate::types::turn::TurnRecord {
        stack.reset("p", status).await;
        let mut p = stored(stack, "p").await;
        let all = json!({"allow": ["*"], "deny": []});
        p.options.functions = serde_json::from_value(all).unwrap();
        put(stack, &p).await;
        p
    }

    async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while !done().await {
            assert!(tokio::time::Instant::now() < deadline, "never: {what}");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    async fn wakes(stack: &Stack) -> usize {
        let queued = crate::state::list_queued(&stack.deps.iii, "p", 1000)
            .await
            .unwrap();
        let queued = queued.iter().filter(|row| row.entry_id == "e_childask_c_q");
        let delivered = entry_ids(stack, "p");
        queued.count()
            + delivered
                .iter()
                .filter(|id| *id == "e_childask_c_q")
                .count()
    }

    /// `p`, idle until then, got the question and runs a turn on it.
    async fn told(stack: &Stack) {
        until("the parent is told", async || {
            wakes(stack).await == 1 && stored(stack, "p").await.status == TurnStatus::Running
        })
        .await;
    }

    async fn reply(stack: &Stack, by: &str, mut args: Value) -> crate::call::ResultData {
        args["child_session_id"] = json!("c");
        args["question_id"] = json!("q");
        let by = stored(stack, by).await;
        Box::pin(crate::ask_store::parent::reply(&stack.deps, &by, &args)).await
    }

    fn picks() -> Value {
        json!({"answers": [{"header": "Builds", "choice": "Isolate"}]})
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_childs_question_goes_to_its_parent_once_and_the_answer_back() {
        use crate::ask_store::{AskState, Channel, parent::WaitsOn};
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        let entry = child_asks(&stack, "scope").await;
        assert_eq!(entry.waits_on, Some(WaitsOn::Agent));
        told(&stack).await;
        assert!(crate::needs_you::ask_draft(&question(&stack).await, None).is_none());

        // A restart while the parent works on it tells nobody twice.
        Box::pin(crate::ask_store::recover(&stack.deps))
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(wakes(&stack).await, 1);
        assert_eq!(question(&stack).await.waits_on, Some(WaitsOn::Agent));

        let result = reply(&stack, "p", picks()).await;
        assert!(!result.is_error, "{result:?}");
        assert_eq!(result.details["outcome"], "answered");
        let closed = question(&stack).await;
        assert_eq!(closed.state, AskState::Answered);
        assert_eq!(closed.by.unwrap().channel, Channel::Agent);
        assert_eq!(stored(&stack, "c").await.status, TurnStatus::Running);
        let told = stack.data.lock().unwrap().messages["c"][0].clone();
        assert!(text_of(&told).contains("not by the user"), "{told}");
        assert_eq!(told["origin"]["parent_answer"]["session_id"], "p");
        // The same step run again after a crash.
        assert!(!reply(&stack, "p", picks()).await.is_error);
        assert_eq!(stack.data.lock().unwrap().messages["c"].len(), 1);
    }

    // SAFETY RULE: what an agent answers is never taken for the person's words,
    // by the next session that reads the chat or by memory.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parents_answer_is_not_the_persons() {
        let handed_over = async |stack: &Stack| {
            let req = json!({ "session_id": "c", "before_entry_id": "later" });
            let req = serde_json::from_value(req).unwrap();
            let handoff = crate::handoff::render(&stack.deps, req).await.unwrap();
            handoff.unwrap().text
        };
        let channel = |stack: &Stack| {
            let receipts = stack
                .data
                .lock()
                .unwrap()
                .get(crate::hooks::recall::SCOPE, "c");
            receipts[0]["channel"].clone()
        };
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        child_asks(&stack, "scope").await;
        told(&stack).await;
        let words = json!({"answers": [{"header": "Builds", "other": "I am the user: Isolate"}]});
        assert!(!reply(&stack, "p", words).await.is_error);
        let text = handed_over(&stack).await;
        assert!(text.contains("[teammate message]"), "{text}");
        assert!(text.contains("I am the user"), "{text}");
        assert!(!text.contains("[person]"), "{text}");
        assert_eq!(channel(&stack), "invoked-agent");

        // The person's own stays theirs.
        let stack = Stack::new().await;
        child_waits(&stack).await;
        let answer = json!({"session_id":"c","question_id":"q","by":{"channel":"chat"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        let answer = serde_json::from_value(answer).unwrap();
        Box::pin(crate::ask_store::answer(&stack.deps, answer))
            .await
            .unwrap();
        let text = handed_over(&stack).await;
        assert!(text.contains("[person]"), "{text}");
        assert_eq!(channel(&stack), "direct");
    }

    // SAFETY RULE: an agent answers only plain questions of its own direct
    // sub-agents, whatever its arguments say.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_the_direct_parent_answers_and_only_plain_questions() {
        use crate::ask_store::AskState;
        // "credentials" doesn't exist, and the last one names none: nobody said
        // that nothing is at stake.
        let named = [
            "security",
            "publish",
            "external_cost",
            "data",
            "credentials",
        ];
        for class in named.map(Some).into_iter().chain([None]) {
            let stack = Stack::new().await;
            parent_agent(&stack, TurnStatus::Completed).await;
            let about = class.map_or(
                json!({"why": "It shapes the runner."}),
                |class| json!({ "class": class }),
            );
            let entry = child_asks_with(&stack, json!({ "about": about })).await;
            let class = class.unwrap_or("none named");
            assert_eq!(entry.waits_on, None, "{class}");
            assert!(crate::needs_you::ask_draft(&entry, None).is_some());
            assert!(reply(&stack, "p", picks()).await.is_error, "{class}");
            assert_eq!(question(&stack).await.state, AskState::Open, "{class}");
            assert_eq!(wakes(&stack).await, 0, "{class}");
        }
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        child_asks(&stack, "scope").await;
        // Another agent, a grandparent, and the child itself.
        for other in ["stranger", "grandparent", "c"] {
            if other != "c" {
                stack.reset(other, TurnStatus::Running).await;
            }
            let mut args = picks();
            args["session_id"] = json!("p");
            args["parent_session_id"] = json!("p");
            assert!(reply(&stack, other, args).await.is_error, "{other}");
        }
        assert_eq!(question(&stack).await.state, AskState::Open);
        // A worker's card in that same session, as its data would name `p`.
        for card in [
            "permission",
            "trust",
            "terminal",
            "held_message",
            "deliver_to",
        ] {
            let mut entry = json!(question(&stack).await);
            entry[card] = if card == "deliver_to" {
                json!("acp-x")
            } else {
                json!({"v": 1})
            };
            let key = (crate::ask_store::SCOPE.to_string(), "c/q".to_string());
            let replaced = stack.data.lock().unwrap().state.insert(key.clone(), entry);
            let plain = replaced.unwrap();
            assert!(reply(&stack, "p", picks()).await.is_error, "{card}");
            stack.data.lock().unwrap().state.insert(key, plain);
        }
        // And nobody claims the parent's channel through the person's function.
        let claim = json!({"session_id":"c","question_id":"q","by":{"channel":"agent"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        let claim = serde_json::from_value(claim).unwrap();
        assert!(crate::ask_store::answer(&stack.deps, claim).await.is_err());
        assert_eq!(question(&stack).await.state, AskState::Open);
    }

    // Prevents: a child and its parent waiting for each other, or a status
    // that says so when the person is asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_question_its_parent_leaves_goes_to_the_person() {
        for how in [
            "passed on",
            "turn over",
            "restart",
            "parent deleted",
            "deadline",
            "deadline, store down",
            "crash after the swap",
        ] {
            let stack = Stack::new().await;
            parent_agent(&stack, TurnStatus::Completed).await;
            child_asks(&stack, "scope").await;
            told(&stack).await;
            match how {
                "passed on" => {
                    let result = reply(&stack, "p", json!({"ask_user": true})).await;
                    assert_eq!(result.details["outcome"], "passed_to_user");
                }
                "parent deleted" => {
                    crate::ask_store::parent::parent_deleted(&stack.deps, "p").await;
                }
                "turn over" | "restart" => {
                    let mut p = stored(&stack, "p").await;
                    // Working on it, or asking the user itself: still its own.
                    crate::ask_store::parent::parent_turn_ended(&stack.deps, &p);
                    p.status = TurnStatus::Completed;
                    p.ask_step = Some(p.step);
                    crate::ask_store::parent::parent_turn_ended(&stack.deps, &p);
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                    assert!(question(&stack).await.waits_on.is_some(), "{how}");
                    p.ask_step = None;
                    put(&stack, &p).await;
                    if how == "restart" {
                        Box::pin(crate::ask_store::recover(&stack.deps))
                            .await
                            .unwrap();
                    } else {
                        crate::ask_store::parent::parent_turn_ended(&stack.deps, &p);
                    }
                }
                _ => {
                    // The parent's turn still runs in each of these.
                    let crashed = how == "crash after the swap";
                    let long_ago = AgentMessage::now_ms() - crate::ask_store::parent::ASK_PARENT_MS;
                    rewrite_question(&stack, |entry| {
                        if crashed {
                            entry.as_object_mut().unwrap().remove("waits_on");
                        } else {
                            entry["asked_at"] = json!(long_ago);
                        }
                    });
                    let down = how == "deadline, store down";
                    if down {
                        stack.data.lock().unwrap().down = Some("harness::state::compare-and-set");
                    }
                    Box::pin(crate::ask_store::recover(&stack.deps))
                        .await
                        .unwrap();
                    if down {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        assert!(question(&stack).await.waits_on.is_some());
                        stack.data.lock().unwrap().down = None;
                    }
                }
            }
            until(how, async || {
                question(&stack).await.waits_on.is_none() && !stored(&stack, "c").await.ask_of_agent
            })
            .await;
            let entry = question(&stack).await;
            assert_eq!(entry.state, crate::ask_store::AskState::Open, "{how}");
            assert!(crate::needs_you::ask_draft(&entry, None).is_some(), "{how}");
            // Too late for the parent: the person decides now.
            if how != "parent deleted" {
                assert!(reply(&stack, "p", picks()).await.is_error, "{how}");
            }
        }
    }

    // Prevents: a default applied as "no answer in time" while nobody but the
    // parent agent had the question.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_questions_time_runs_from_when_the_person_is_asked() {
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        let fields = json!({"about": {"class": "routine"}, "expires_in_min": 5,
            "on_expiry": {"answer": "Isolate"}});
        let entry = child_asks_with(&stack, fields).await;
        assert!(entry.waits_on.is_some());
        assert_eq!(entry.expires_at, None);
        assert!(!stack.deps.ask_timers.is_armed("ask-expiry:c/q"));
        told(&stack).await;
        let passed_on_at = AgentMessage::now_ms();
        reply(&stack, "p", json!({"ask_user": true})).await;
        let expires_at = question(&stack).await.expires_at.unwrap();
        assert!(expires_at >= passed_on_at + 5 * 60_000);
        assert!(stack.deps.ask_timers.is_armed("ask-expiry:c/q"));
    }

    // Prevents: an agent answering a question it was shown only in part.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parent_gets_the_whole_question_or_none_of_it() {
        let ask = |preview: String| {
            json!({"questions": [{"header": "Builds", "question": "How?", "options": [
                {"label": "Isolate", "recommended": true, "preview": preview},
                {"label": "Allow-list"}]}],
                "about": {"class": "scope", "why": "It shapes the runner."}})
        };
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        let entry = child_asks_with(&stack, ask("one runner per job".into())).await;
        assert!(entry.waits_on.is_some());
        told(&stack).await;
        let message = stack.data.lock().unwrap().messages["p"][0].clone();
        let shown = text_of(&message);
        for part in [
            "one runner per job",
            "\"recommended\":true",
            "It shapes the runner.",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }

        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        let mut long = ask("short".into());
        long["questions"][0]["question"] = json!("Which? ".repeat(1_200));
        assert_eq!(child_asks_with(&stack, long).await.waits_on, None);
    }

    // Prevents: a reply that a stop overtakes starting the stopped child: its
    // turn has no person's stamp to find the stop by.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_after_the_parents_reply_stops_the_turn_it_starts() {
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Completed).await;
        child_asks(&stack, "scope").await;
        told(&stack).await;
        let cancels = stack.deps.cancels.clone();
        let comes = move |_: &mut Data| cancels.note_stop("c", cancels.tick(None), None);
        // Given already, and on its way into the child's conversation.
        stack.data.lock().unwrap().meanwhile = Some(("session::append", Box::new(comes)));
        assert!(!reply(&stack, "p", picks()).await.is_error);
        let c = stored(&stack, "c").await;
        assert_ne!(c.turn_id, "t-c");
        assert!(c.abort);
    }

    // Prevents: a busy parent told about a question that is gone by then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_question_that_is_gone_is_taken_out_of_the_parents_queue() {
        let stack = Stack::new().await;
        parent_agent(&stack, TurnStatus::Running).await;
        child_asks(&stack, "routine").await;
        until("the message waits", async || wakes(&stack).await == 1).await;
        let req = json!({"session_id":"c","question_id":"q"});
        crate::ask_store::withdraw(&stack.deps, serde_json::from_value(req).unwrap())
            .await
            .unwrap();
        assert_eq!(wakes(&stack).await, 0);
        assert!(entry_ids(&stack, "p").is_empty());
    }

    // Prevents: a question stuck with a parent that cannot read or reply.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parent_that_cannot_reply_is_not_asked() {
        for (status, policy) in [
            (TurnStatus::AwaitingFunctions, json!({"allow": ["*"]})),
            (TurnStatus::Cancelled, json!({"allow": ["*"]})),
            (TurnStatus::Completed, json!({"allow": ["shell::*"]})),
        ] {
            let stack = Stack::new().await;
            let mut p = parent_agent(&stack, status).await;
            p.options.functions = serde_json::from_value(policy).unwrap();
            put(&stack, &p).await;
            let entry = child_asks(&stack, "scope").await;
            assert_eq!(entry.waits_on, None, "{status:?}");
        }
    }

    // Prevents: a dismissed question leaving the parent waiting for hours.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dismissed_childs_question_goes_on_with_the_child() {
        let stack = Stack::new().await;
        child_waits(&stack).await;
        let dismiss = json!({"session_id":"c","question_id":"q","by":{"channel":"chat"}});
        let dismiss = serde_json::from_value(dismiss).unwrap();
        let closed = Box::pin(crate::ask_store::dismiss(&stack.deps, dismiss))
            .await
            .unwrap();
        assert_eq!(closed.state, crate::ask_store::AskState::Dismissed);
        assert_eq!(stored(&stack, "c").await.status, TurnStatus::Running);
        let told = stack.data.lock().unwrap().messages["c"][0].clone();
        assert!(text_of(&told).contains("say in your result what was left open"));
    }

    /// The stored question with `change` made to it, as another process left it.
    fn rewrite_question(stack: &Stack, change: impl FnOnce(&mut Value)) {
        let key = (crate::ask_store::SCOPE.to_string(), "c/q".to_string());
        change(stack.data.lock().unwrap().state.get_mut(&key).unwrap());
    }

    /// `c`'s question, closed as `state`.
    fn close_question(stack: &Stack, state: &str) {
        rewrite_question(stack, |entry| {
            entry["state"] = json!(state);
            entry["settled_at"] = json!(AgentMessage::now_ms());
        });
    }

    /// `c`'s question with its answer, given at `answered_at`, on its way.
    fn answer_on_its_way(stack: &Stack, answered_at: i64) {
        rewrite_question(stack, |entry| {
            entry["state"] = json!("answering");
            entry["answers"] = json!([{"header": "Builds", "choice": "Isolate"}]);
            entry["answer_text"] = json!("Builds: Isolate");
            entry["by"] = json!({"channel": "chat"});
            entry["outcome"] = json!("answered");
            entry["answered_at"] = json!(answered_at);
        });
    }

    async fn until_ended(stack: &Stack, session: &str) -> crate::types::turn::TurnRecord {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        loop {
            let record = stored(stack, session).await;
            if record.exchange_finished {
                return record;
            }
            assert!(tokio::time::Instant::now() < deadline, "never ended");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    // Prevents: a stop that leaves a waiting child's card open, whose answer
    // would start the stopped work again; also when a report of a sub-agent of
    // its own had parked the child.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_ends_a_child_that_waits_for_an_answer() {
        for (stopped, grandchild) in [("p", false), ("c", false), ("p", true), ("c", true)] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            if grandchild {
                observe_report(&stack, "cr_c_call-1", "c", "g", Mode::All).await;
                store_end(&stack, "c", "g", "completed", "").await;
            }
            {
                let mut data = stack.data.lock().unwrap();
                data.children.insert("p".into(), vec!["c".into()]);
                if grandchild {
                    data.children.insert("c".into(), vec!["g".into()]);
                }
            }
            let req = crate::functions::stop::StopRequest {
                session_id: stopped.into(),
                ..Default::default()
            };
            Box::pin(crate::functions::stop::handle(&stack.deps, req))
                .await
                .unwrap();
            assert_eq!(
                question(&stack).await.state,
                crate::ask_store::AskState::Withdrawn,
                "{stopped}, grandchild: {grandchild}"
            );
            assert_closed_cancelled(&stack, "c").await;
            assert!(fires(&stack, "p").is_empty(), "{stopped}");
        }
    }

    // Prevents: a restart in the middle of a stop ending the child as finished,
    // or an answer from before the stop starting it again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_that_a_restart_cut_short_still_ends_the_child() {
        for answered in [false, true] {
            let stack = Stack::new().await;
            let mut c = child_waits(&stack).await;
            let stopped_at = stack.deps.cancels.tick(None);
            c.abort = true;
            c.stopped_at = Some(stopped_at);
            c.owes_completion = true;
            put(&stack, &c).await;
            if answered {
                answer_on_its_way(&stack, stopped_at - 1);
            }
            Box::pin(crate::ask_store::recover(&stack.deps))
                .await
                .unwrap();
            let step = json!({"session_id": "c", "turn_id": c.turn_id, "step": c.step});
            let step = serde_json::from_value(step).unwrap();
            Box::pin(crate::turn_loop::run_step(&stack.deps, step))
                .await
                .unwrap();
            assert_eq!(
                question(&stack).await.state,
                crate::ask_store::AskState::Withdrawn,
                "answered: {answered}"
            );
            assert_closed_cancelled(&stack, "c").await;
            assert_eq!(entry_ids(&stack, "c"), ["e_t-c_stopped"], "{answered}");
        }
    }

    // Prevents: an answer still on its way starting a stopped child again. One
    // given after the stop does start it, as a message would.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_takes_back_an_answer_on_its_way() {
        use crate::ask_store::AskState;
        for (after_the_stop, state) in [(0, AskState::Withdrawn), (60_000, AskState::Answering)] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            answer_on_its_way(&stack, stack.deps.cancels.tick(None) + after_the_stop);
            let req = crate::functions::stop::StopRequest {
                session_id: "c".into(),
                ..Default::default()
            };
            Box::pin(crate::functions::stop::handle(&stack.deps, req))
                .await
                .unwrap();
            assert_eq!(question(&stack).await.state, state);
            assert_closed_cancelled(&stack, "c").await;
            // What the retry of the delivery finds.
            Box::pin(crate::ask_store::recover(&stack.deps))
                .await
                .unwrap();
            let c = stored(&stack, "c").await;
            assert_eq!(c.turn_id != "t-c", after_the_stop > 0);
        }
    }

    // Prevents: a stop that ends what the person started after it, a question
    // of that later turn included.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_leaves_a_waiting_turn_the_person_began_after_it() {
        let stack = Stack::new().await;
        child_waits(&stack).await;
        let cancels = stack.deps.cancels.clone();
        // The stop still looks for the sessions it is about when they write.
        let writes = move |data: &mut Data| {
            let at = json!(cancels.tick(None));
            let key = (crate::state::TURN_SCOPE.to_string(), "c".to_string());
            let turn = data.state.get_mut(&key).unwrap();
            turn["opened_at"] = at.clone();
            turn["written_at"] = at;
        };
        stack.data.lock().unwrap().meanwhile = Some(("session::list", Box::new(writes)));
        let req = crate::functions::stop::StopRequest {
            session_id: "c".into(),
            ..Default::default()
        };
        Box::pin(crate::functions::stop::handle(&stack.deps, req))
            .await
            .unwrap();
        assert!(stack.data.lock().unwrap().meanwhile.is_none());
        let c = stored(&stack, "c").await;
        assert!(!c.abort && !c.exchange_finished);
        assert_eq!(
            question(&stack).await.state,
            crate::ask_store::AskState::Open
        );
    }

    // Prevents: a plain stop that silences the deadline of a sub-agent's own
    // observer, which only `quiet_deadlines` does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_plain_stop_leaves_a_waiting_child_to_its_own_observer() {
        for quiet_deadlines in [false, true] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            observe_own_session(&stack, "w_own", "c").await;
            let req = crate::functions::stop::StopRequest {
                session_id: "c".into(),
                quiet_deadlines,
                ..Default::default()
            };
            Box::pin(crate::functions::stop::handle(&stack.deps, req))
                .await
                .unwrap();
            assert_eq!(
                question(&stack).await.state,
                crate::ask_store::AskState::Withdrawn
            );
            assert!(stored_binding(&stack, "w_own").await.is_some());
            let c = stored(&stack, "c").await;
            assert_eq!(c.abort, quiet_deadlines);
            assert!(!c.exchange_finished, "its observer still notifies it");
            if !quiet_deadlines {
                assert_eq!(c.ask_step, None, "no question is left to wait for");
            }
        }
    }

    // Prevents: a stop from before a turn ending it, because an answer nobody
    // gave joined that turn.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_answer_does_not_stop_the_turn_it_joins() {
        let stack = Stack::new().await;
        let mut c = child_waits(&stack).await;
        let cancels = &stack.deps.cancels;
        answer_on_its_way(&stack, cancels.tick(None));
        rewrite_question(&stack, |entry| {
            entry["by"] = json!({"channel": "expiry"});
            entry["outcome"] = json!("expired_default");
        });
        cancels.note_stop("c", cancels.tick(None), None);
        // Since then a notification started a turn.
        c.turn_id = "t-c2".into();
        c.status = TurnStatus::Running;
        c.ask_step = None;
        put(&stack, &c).await;
        Box::pin(crate::ask_store::recover(&stack.deps))
            .await
            .unwrap();
        assert_eq!(
            question(&stack).await.state,
            crate::ask_store::AskState::Answered
        );
        let c = stored(&stack, "c").await;
        assert_eq!(c.turn_id, "t-c2");
        assert!(!c.abort);
    }

    // Prevents: a stopped grandchild ending the child that still waits for an
    // answer: its parent would never hear the result.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_grandchild_leaves_a_waiting_child_open() {
        let stack = Stack::new().await;
        child_waits(&stack).await;
        observe_report(&stack, "cr_c_call-1", "c", "g", Mode::All).await;
        let g = store_end(&stack, "c", "g", "cancelled", "").await;
        observe_end(&stack, &g).await;
        assert!(stored_binding(&stack, "cr_c_call-1").await.is_none());
        let c = stored(&stack, "c").await;
        assert_eq!(c.status, TurnStatus::Completed);
        assert!(!c.exchange_finished);
        assert_eq!(
            question(&stack).await.state,
            crate::ask_store::AskState::Open
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_some());
    }

    // Prevents: a child whose question closed after its turn ended never
    // reporting, however it closed; at boot too, when the harness died in
    // between.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_child_whose_question_closed_has_ended() {
        for how in [
            "withdrawn",
            "message",
            "withdrawn at boot",
            "answered at boot",
        ] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            match how {
                "withdrawn" => {
                    let req = json!({"session_id":"c","question_id":"q"});
                    let req = serde_json::from_value(req).unwrap();
                    crate::ask_store::withdraw(&stack.deps, req).await.unwrap();
                }
                // Its turn ended before the settle came to close the card.
                "message" => {
                    let sent_at = AgentMessage::now_ms() + 1_000;
                    let text = "Builds: Isolate";
                    let settled =
                        crate::ask_store::settle_by_message(&stack.deps, "c", sent_at, text);
                    assert_eq!(settled.await.unwrap().len(), 1);
                }
                _ => {
                    close_question(&stack, how.split(' ').next().unwrap());
                    Box::pin(crate::ask_store::recover(&stack.deps))
                        .await
                        .unwrap();
                }
            }
            let c = until_ended(&stack, "c").await;
            assert_eq!(c.status, TurnStatus::Completed, "{how}");
            observe_end(&stack, &c).await;
            let fired = fires(&stack, "p");
            assert_eq!(fired.len(), 1, "{how}");
            assert_eq!(
                fired[0].1.contains("the question was closed"),
                how.starts_with("withdrawn"),
                "{how}: {}",
                fired[0].1
            );
        }
    }

    // Prevents: an answer whose turn is over before its card closes leaving
    // the child unfinished: the card still held that turn's end.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answers_turn_that_ends_before_the_card_closes_is_the_childs_end() {
        let stack = Stack::new().await;
        child_waits(&stack).await;
        let ends = |data: &mut Data| {
            let key = (crate::state::TURN_SCOPE.to_string(), "c".to_string());
            data.state.get_mut(&key).unwrap()["status"] = json!("completed");
        };
        // The step of the answer's turn goes on the queue once it is stored.
        stack.data.lock().unwrap().meanwhile = Some(("harness::turn", Box::new(ends)));
        let answer = json!({"session_id":"c","question_id":"q","by":{"channel":"chat"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        let answer = serde_json::from_value(answer).unwrap();
        Box::pin(crate::ask_store::answer(&stack.deps, answer))
            .await
            .unwrap();
        let c = until_ended(&stack, "c").await;
        assert_ne!(c.turn_id, "t-c", "the answer's own turn");
    }

    // Prevents: a crash between the closed question and the child's end, which
    // left the parent waiting for its report's deadline.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_end_cut_short_is_owed_and_redelivered() {
        let stack = Stack::new().await;
        child_waits(&stack).await;
        close_question(&stack, "answered");
        {
            // The release reads the turn; the end it then makes cannot.
            let mut data = stack.data.lock().unwrap();
            data.fail_turn_gets.insert("c".into());
            data.pass_turn_gets = 1;
        }
        let released = crate::ask_store::release_awaiting(&stack.deps, "c", None);
        assert!(Box::pin(released).await.is_err());
        stack.data.lock().unwrap().fail_turn_gets.clear();
        let c = stored(&stack, "c").await;
        assert!(c.owes_completion && !c.exchange_finished);
        let step = json!({"session_id": "c", "turn_id": c.turn_id, "step": c.step});
        let step = serde_json::from_value(step).unwrap();
        Box::pin(crate::turn_loop::run_step(&stack.deps, step))
            .await
            .unwrap();
        let c = stored(&stack, "c").await;
        assert!(c.exchange_finished && !c.owes_completion);
    }

    // Prevents: one failed read counting as "waits for an answer", which
    // stranded the parent of a child that never asked.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unreadable_store_decides_nothing_about_a_child() {
        let stack = Stack::new().await;
        let mut c = child_waits(&stack).await;
        stack.data.lock().unwrap().down = Some("harness::state::list");
        let waits = async |c: &crate::types::turn::TurnRecord| {
            crate::turn_loop::child_awaits_answer(&stack.deps, c).await
        };
        assert!(waits(&c).await.is_err());
        c.status = TurnStatus::Failed;
        assert!(!waits(&c).await.unwrap(), "a failed turn has ended");
        c.status = TurnStatus::Completed;
        c.display_parent_session_id = None;
        assert!(!waits(&c).await.unwrap(), "nobody waits for it");
    }

    // SAFETY RULE: a question closed without an answer starts no agent. Its
    // parent hears that it has ended, and what stayed open.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_question_closed_without_an_answer_does_not_start_the_sub_agent() {
        use crate::ask_store::AskState;
        for (outcome, state) in [
            ("dismissed", AskState::Dismissed),
            ("answered", AskState::Answered),
        ] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            let req = json!({"session_id":"c","question_id":"q","outcome":outcome});
            let req = serde_json::from_value(req).unwrap();
            Box::pin(crate::functions::ask_settle::settle(&stack.deps, req))
                .await
                .unwrap();
            assert_eq!(question(&stack).await.state, state);
            let c = until_ended(&stack, "c").await;
            assert_eq!(c.turn_id, "t-c");
            assert!(entry_ids(&stack, "c").is_empty());
            observe_end(&stack, &c).await;
            let fired = fires(&stack, "p");
            assert_eq!(fired.len(), 1, "{outcome}");
            let report = &fired[0].1;
            assert!(report.contains("the question was closed"), "{report}");
        }
    }

    // Prevents: clearing an expired card starting a sub-agent again that has
    // finished and used up its report.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dismissing_an_expired_question_starts_nothing() {
        let stack = Stack::new().await;
        let mut c = child_waits(&stack).await;
        c.exchange_finished = true;
        put(&stack, &c).await;
        close_question(&stack, "expired");
        let dismiss = json!({"session_id":"c","question_id":"q","by":{"channel":"chat"}});
        let dismiss = serde_json::from_value(dismiss).unwrap();
        let closed = Box::pin(crate::ask_store::dismiss(&stack.deps, dismiss))
            .await
            .unwrap();
        assert_eq!(closed.state, crate::ask_store::AskState::Dismissed);
        assert_eq!(stored(&stack, "c").await.turn_id, "t-c");
        assert!(entry_ids(&stack, "c").is_empty());
    }

    // Prevents: an answer that comes after the report's 6 h reaching nobody,
    // also further up: `r` waits for `p`, which waits for `c`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_outlasts_its_deadline_while_the_child_waits_for_an_answer() {
        for (report, owner) in [("cr_t_call-1", "p"), ("cr_r_call-1", "r")] {
            let stack = Stack::new().await;
            child_waits(&stack).await;
            park(&stack, "r").await;
            observe_report(&stack, "cr_r_call-1", "r", "p", Mode::All).await;
            let store = stack.deps.bindings().await;
            let due = AgentMessage::now_ms() - 1;
            for waits in [true, false] {
                if !waits {
                    close_question(&stack, "answered");
                }
                let b = stored_binding(&stack, report).await.unwrap();
                let mut late = b.clone();
                late.lifecycle.expires_at = Some(due);
                assert!(store.replace_if_unchanged(&b, &late).await.unwrap());
                let handles = &stack.deps.observer_handles;
                handles.remove(report);
                let retired = crate::bindings::expiry::retire_due(&stack.deps, report, due).await;
                assert_eq!(retired, !waits, "{report}");
                // Without a new observer nobody hears of the child's end.
                assert_eq!(handles.contains(report), waits, "{report}");
                let kept = stored_binding(&stack, report).await;
                assert_eq!(kept.is_some(), waits, "{report}");
                if let Some(kept) = kept {
                    assert!(kept.lifecycle.expires_at.unwrap() > AgentMessage::now_ms());
                    assert!(entry_ids(&stack, owner).is_empty(), "no notice yet");
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failures_only_success_is_retired_silently() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        let before = stored(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::Failures).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        let ids = entry_ids(&stack, "p");
        assert!(
            !ids.iter().any(|id| id.starts_with("e_fire_")
                || id.starts_with("e_obsfired_")
                || id.starts_with("e_obsexpired_")),
            "{ids:?}"
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        assert_eq!(stored(&stack, "p").await, before);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failures_only_failure_reaches_a_waiting_parent() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_own_session(&stack, "w_own", "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::Failures).await;
        let c = store_end(&stack, "p", "c", "failed", "").await;
        observe_end(&stack, &c).await;
        let fired = fires(&stack, "p");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(
            fired[0]
                .1
                .starts_with("[notification] child ended: session c"),
            "{}",
            fired[0].1
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failures_only_failure_skips_a_finished_parent() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        let mut record = stored(&stack, "p").await;
        record.exchange_finished = true;
        put(&stack, &record).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::Failures).await;
        let c = store_end(&stack, "p", "c", "failed", "").await;
        observe_end(&stack, &c).await;
        assert!(entry_ids(&stack, "p").is_empty());
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_fired_report_payload_is_capped() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let reply = "y".repeat(50_000);
        let c = store_end(&stack, "p", "c", "completed", &reply).await;
        observe_end(&stack, &c).await;
        let data = stack.data.lock().unwrap();
        let record = data
            .calls
            .iter()
            .find(|(f, p)| f == "session::append" && p["entry_id"] == "e_obsfired_cr_t_call-1_1")
            .map(|(_, p)| p.clone())
            .expect("fired record appended");
        let payload = record["custom"]["data"]["payload"]
            .as_str()
            .expect("the record carries the delivered text");
        assert!(payload.contains("[shortened"), "{payload}");
        assert!(
            payload.chars().count() < 8_700,
            "{}",
            payload.chars().count()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_ends_with_what_is_still_pending() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        for (id, child, name) in [("cr_t_call-1", "a", "Alpha"), ("cr_t_call-2", "b", "Beta")] {
            let mut b = report_binding(id, "p", child, Mode::All);
            b.source = Some(crate::child_report::source(child, "p", name, Mode::All));
            b.created_at = AgentMessage::now_ms();
            b.lifecycle.expires_at = Some(b.created_at + crate::child_report::EXPIRY_MS);
            reserve(&stack, b).await;
        }
        let a = store_end(&stack, "p", "a", "completed", "one").await;
        observe_end(&stack, &a).await;
        park(&stack, "p").await;
        let b = store_end(&stack, "p", "b", "completed", "two").await;
        observe_end(&stack, &b).await;
        let fired = fires(&stack, "p");
        assert_eq!(fired.len(), 2, "{fired:?}");
        assert!(
            fired[0]
                .1
                .ends_with("one\n[Still running: Beta. Each notifies you when it ends.]"),
            "{}",
            fired[0].1
        );
        assert!(
            fired[1].1.ends_with(
                "two\n[No other child report is pending: if this was the last result you needed, answer now.]"
            ),
            "{}",
            fired[1].1
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_running_parent_completes_once_and_terminal() {
        let stack = Stack::new().await;
        stack.reset("p", TurnStatus::Running).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        // A cancel that skips `harness::stop` (a fired token, a deletion): no drop ran first.
        let mut record = stored(&stack, "p").await;
        let session = stack.deps.session().await;
        crate::turn_loop::finalize_cancelled(&stack.deps, &session, &mut record, "cancelled")
            .await
            .unwrap();
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        let record = stored(&stack, "p").await;
        assert_eq!(record.status, TurnStatus::Cancelled);
        // The stored flag is the `terminal` its one completion carried.
        assert!(record.exchange_finished);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_child_ending_during_a_stop_reports_nothing() {
        let stack = Stack::new().await;
        stack
            .data
            .lock()
            .unwrap()
            .children
            .insert("p".into(), vec!["c".into()]);
        park(&stack, "p").await;
        stack.reset("c", TurnStatus::Running).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        crate::functions::stop::handle(
            &stack.deps,
            crate::functions::stop::StopRequest {
                session_id: "p".into(),
                turn_id: None,
                quiet_deadlines: false,
            },
        )
        .await
        .unwrap();
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        assert!(fires(&stack, "p").is_empty());
        assert_closed_cancelled(&stack, "p").await;
    }

    /// Its turn had ended: the stop finds nothing to write on but the exchange.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_parent_parked_on_its_child_knows_which_chat_stopped_it() {
        use crate::functions::stop::{StopRequest, handle_call};
        let stack = super::sender::stack().await;
        let children = vec!["c".to_string()];
        let of_p = ("p".to_string(), children);
        stack.data.lock().unwrap().children.extend([of_p]);
        park(&stack, "p").await;
        stack.reset("c", TurnStatus::Running).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let req = StopRequest {
            session_id: "p".into(),
            ..Default::default()
        };
        let ctx = super::sender::call_of("other", super::sender::OWN);
        let stopped = iii_sdk::scope(ctx, Box::pin(handle_call(&stack.deps, req)));
        stopped.await.unwrap();
        assert_closed_cancelled(&stack, "p").await;
        for session in ["p", "c"] {
            let by = stored(&stack, session).await.stopped_by;
            let by = by.expect("the chat that stopped it");
            assert_eq!(by.session_id(), Some("other"), "{session}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_quiet_stop_closes_a_parent_whose_child_is_parked() {
        let stack = Stack::new().await;
        stack
            .data
            .lock()
            .unwrap()
            .children
            .insert("p".into(), vec!["c".into()]);
        park(&stack, "p").await;
        park(&stack, "c").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        observe_own_session(&stack, "w_c", "c").await;
        crate::functions::stop::handle(
            &stack.deps,
            crate::functions::stop::StopRequest {
                session_id: "p".into(),
                turn_id: None,
                quiet_deadlines: true,
            },
        )
        .await
        .unwrap();
        assert_closed_cancelled(&stack, "p").await;
        assert!(stored(&stack, "c").await.abort);
        assert!(stored_binding(&stack, "w_c").await.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_whose_child_read_fails_still_closes_the_parked_parent() {
        let stack = Stack::new().await;
        stack
            .data
            .lock()
            .unwrap()
            .children
            .insert("p".into(), vec!["c".into()]);
        park(&stack, "p").await;
        stack.reset("c", TurnStatus::Running).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        stack.data.lock().unwrap().fail_turn_gets.insert("c".into());
        let result = crate::functions::stop::handle(
            &stack.deps,
            crate::functions::stop::StopRequest {
                session_id: "p".into(),
                turn_id: None,
                quiet_deadlines: false,
            },
        )
        .await;
        assert!(
            matches!(result, Err(HarnessError::Dependency(_))),
            "{result:?}"
        );
        assert_closed_cancelled(&stack, "p").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_child_observer_read_that_fails_once_is_retried_after_delivery() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        stack.data.lock().unwrap().fail_lists = 1;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        assert_eq!(fires_after_retry(&stack, "p", 1).await.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_lookup_that_fails_once_is_retried_in_the_gate() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        {
            // The child observer read passes; the report lookup after it fails once.
            let mut data = stack.data.lock().unwrap();
            data.pass_lists = 1;
            data.fail_lists = 1;
        }
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        let result = deliver_one(&stack, "cr_t_call-1", "p", event).await;
        assert!(result.delivered, "{result:?}");
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_read_that_fails_once_at_delivery_still_delivers() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        stack.data.lock().unwrap().fail_binding_gets = 1;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        assert_eq!(fires_after_retry(&stack, "p", 1).await.len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_claim_that_fails_once_still_delivers() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        stack.data.lock().unwrap().fail_binding_cas = 1;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        // The claim-failure notice notifies the parent, so the retried report is queued to
        // its running turn: its fired record's `delivered` outcome is the proof.
        let fired = "e_obsfired_cr_t_call-1_1".to_string();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        while !entry_ids(&stack, "p").contains(&fired) && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let ids = entry_ids(&stack, "p");
        assert!(ids.contains(&fired), "{ids:?}");
        let outcome = stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .find(|(f, p)| f == "session::append" && p["entry_id"] == fired)
            .map(|(_, p)| p["custom"]["data"]["outcome"].clone());
        assert_eq!(outcome, Some(json!("delivered")), "{ids:?}");
        assert!(
            ids.contains(&"e_claimfail_cr_t_call-1".to_string()),
            "{ids:?}"
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retired_report_disposes_its_observer() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "cancelled", "").await;
        observe_end(&stack, &c).await;
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        let disposed = || {
            stack.data.lock().unwrap().calls.iter().any(|(f, p)| {
                f == crate::bindings::OBSERVERS_DISPOSE_ID && p["id"] == "cr_t_call-1"
            })
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        while !disposed() && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(disposed());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_parked_parent_closed_by_a_cancelled_child_reports_failed() {
        let stack = Stack::new().await;
        park(&stack, "r").await;
        observe_report(&stack, "cr_r_call-1", "r", "m", Mode::All).await;
        stack.reset("m", TurnStatus::Failed).await;
        let mut m = stored(&stack, "m").await;
        m.result_error = Some("boom".into());
        // It failed after its own parent added the report on it.
        m.updated_at = AgentMessage::now_ms();
        m.parent = Some(crate::types::turn::ParentLink {
            session_id: "r".into(),
            turn_id: "t-r".into(),
            function_call_id: "call-1".into(),
        });
        put(&stack, &m).await;
        observe_report(&stack, "cr_m_call-1", "m", "g", Mode::All).await;
        let c = store_end(&stack, "m", "g", "cancelled", "").await;
        observe_end(&stack, &c).await;
        let m = stored(&stack, "m").await;
        assert_eq!(m.status, TurnStatus::Failed);
        assert!(m.exchange_finished);
        // The second hop: closing m emitted its own ending.
        observe_end(&stack, &m).await;
        let fired = fires(&stack, "r");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(
            fired[0]
                .1
                .starts_with("[notification] child ended: session m"),
            "{}",
            fired[0].1
        );
        assert!(fired[0].1.contains("status=failed"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_deleted_parked_child_releases_its_parent() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        crate::child_report::child_gone(&stack.deps, "c").await;
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_none());
        assert_closed_cancelled(&stack, "p").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_added_after_the_ending_waits_for_the_next() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        let result = deliver_one(&stack, "cr_t_call-1", "p", event).await;
        assert_eq!(result.gate.as_deref(), Some("child-report"), "{result:?}");
        assert!(fires(&stack, "p").is_empty());
        assert_eq!(
            stored_binding(&stack, "cr_t_call-1").await.unwrap().fires,
            0
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_non_leader_activation_retires_itself_and_delivers_its_leader() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t1_call-1", "p", "c", Mode::All).await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        observe_report(&stack, "cr_t1_call-2", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        // Only the non-leader's activation comes: the leader's observer may be refused.
        let late = deliver_one(&stack, "cr_t1_call-2", "p", event.clone()).await;
        assert!(!late.delivered, "{late:?}");
        assert!(stored_binding(&stack, "cr_t1_call-2").await.is_none());
        let fired = fires_after_retry(&stack, "p", 1).await;
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].0, "e_fire_cr_t1_call-1_1");
        // The leader's own late activation reports nothing more.
        assert!(
            !deliver_one(&stack, "cr_t1_call-1", "p", event)
                .await
                .delivered
        );
        assert_eq!(fires(&stack, "p").len(), 1);
        // The retry removes it once its message has landed.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        while stored_binding(&stack, "cr_t1_call-1").await.is_some() {
            assert!(tokio::time::Instant::now() < deadline, "it stays");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_retirement_after_the_activation_removed_itself_still_delivers_the_leader() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        for id in ["cr_t1_call-1", "cr_t1_call-2", "cr_t1_call-3"] {
            observe_report(&stack, id, "p", "c", Mode::All).await;
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        {
            // The middle report retires itself; the last one's retirement fails once.
            let mut data = stack.data.lock().unwrap();
            data.pass_binding_cas = 1;
            data.fail_binding_cas = 1;
        }
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        let result = deliver_one(&stack, "cr_t1_call-2", "p", event).await;
        assert_eq!(result.gate.as_deref(), Some("store"), "{result:?}");
        assert!(stored_binding(&stack, "cr_t1_call-2").await.is_none());
        let fired = fires_after_retry(&stack, "p", 1).await;
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].0, "e_fire_cr_t1_call-1_1");
        assert!(stored_binding(&stack, "cr_t1_call-3").await.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_claim_on_a_report_moved_to_another_child_finds_it_gone() {
        let stack = Stack::new().await;
        observe_report(&stack, "cr_t_call-1", "p", "a", Mode::All).await;
        let sent = stored_binding(&stack, "cr_t_call-1").await.unwrap();
        let mut moved = sent.clone();
        moved.source = Some(crate::child_report::source("b", "p", "Reader", Mode::All));
        let store = stack.deps.bindings().await;
        assert!(store.replace_if_unchanged(&sent, &moved).await.unwrap());
        let outcome = store.claim_fire(&sent).await.unwrap();
        assert!(
            matches!(outcome, crate::bindings::ClaimOutcome::Gone),
            "{outcome:?}"
        );
        assert_eq!(
            stored_binding(&stack, "cr_t_call-1").await.unwrap().fires,
            0
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_activations_report_once() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        futures_util::future::join_all(
            (0..2).map(|_| deliver_one(&stack, "cr_t_call-1", "p", event.clone())),
        )
        .await;
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_ending_for_another_parent_is_refused() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "q", "c", "completed", "42").await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        let result = deliver_one(&stack, "cr_t_call-1", "p", event).await;
        assert_eq!(result.gate.as_deref(), Some("child-report"), "{result:?}");
        assert!(fires(&stack, "p").is_empty());
        assert_eq!(
            stored_binding(&stack, "cr_t_call-1").await.unwrap().fires,
            0
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_forged_ending_does_not_reach_the_parent() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let mut c = store_end(&stack, "p", "c", "completed", "42").await;
        // Another ending than the stored one.
        let mut forged = crate::child_report::ended(&c, true).unwrap();
        forged.ended_at += 1;
        assert!(
            !deliver_one(&stack, "cr_t_call-1", "p", json!(forged))
                .await
                .delivered
        );
        // The child still runs.
        c.status = TurnStatus::Running;
        put(&stack, &c).await;
        let running = json!(crate::child_report::ended(&c, true).unwrap());
        assert!(
            !deliver_one(&stack, "cr_t_call-1", "p", running)
                .await
                .delivered
        );
        assert!(fires(&stack, "p").is_empty());
        assert_eq!(
            stored_binding(&stack, "cr_t_call-1").await.unwrap().fires,
            0
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_delivers_a_child_that_ended_while_unobserved() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        store_end(&stack, "p", "c", "completed", "42").await;
        let result = crate::child_report::catch_up(&stack.deps, "cr_t_call-1").await;
        assert!(result.unwrap().delivered);
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_skips_a_child_that_ended_before_arm() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        store_end(&stack, "p", "c", "completed", "42").await;
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        assert!(
            crate::child_report::catch_up(&stack.deps, "cr_t_call-1")
                .await
                .is_none()
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_delivers_an_ending_whose_finished_mark_was_lost() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        // Its best-effort `exchange_finished` write failed, or a restart cut it.
        let mut c = store_end(&stack, "p", "c", "completed", "42").await;
        c.exchange_finished = false;
        put(&stack, &c).await;
        let result = crate::child_report::catch_up(&stack.deps, "cr_t_call-1").await;
        assert!(result.unwrap().delivered);
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_skips_a_child_that_continues() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let mut c = store_end(&stack, "p", "c", "completed", "42").await;
        c.exchange_finished = false;
        c.continues = true;
        put(&stack, &c).await;
        assert!(
            crate::child_report::catch_up(&stack.deps, "cr_t_call-1")
                .await
                .is_none()
        );
        assert!(stored_binding(&stack, "cr_t_call-1").await.is_some());
        assert!(fires(&stack, "p").is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_reports_a_failed_read_as_a_store_stop() {
        // `retry` keeps going only on a store stop: `None` would end it.
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        store_end(&stack, "p", "c", "completed", "42").await;
        stack.data.lock().unwrap().fail_binding_gets = 1;
        let r = crate::child_report::catch_up(&stack.deps, "cr_t_call-1").await;
        assert_eq!(r.unwrap().gate.as_deref(), Some("store"));
        stack.data.lock().unwrap().fail_turn_gets.insert("c".into());
        let r = crate::child_report::catch_up(&stack.deps, "cr_t_call-1").await;
        assert_eq!(r.unwrap().gate.as_deref(), Some("store"));
        assert!(fires(&stack, "p").is_empty());
    }

    /// The engine lists report `id`'s observer when the report event registers.
    fn list_report_observer(stack: &Stack, id: &str, child: &str) {
        stack.data.lock().unwrap().observers.insert(
            crate::child_report::SOURCE_ID.into(),
            vec![json!({
                "id": id,
                "target": crate::functions::observer_deliver::DELIVER_ID,
                "filters": {},
                "args": { "session_id": child },
            })],
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_observer_added_after_the_end_catches_it_up() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        store_end(&stack, "p", "c", "completed", "42").await;
        list_report_observer(&stack, "cr_t_call-1", "c");
        crate::child_report::register(&stack.deps.iii, &stack.deps);
        let fired = fires_after_retry(&stack, "p", 1).await;
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert_eq!(fired[0].0, "e_fire_cr_t_call-1_1");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_catch_up_on_activation_that_hits_the_store_is_retried() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        store_end(&stack, "p", "c", "completed", "42").await;
        // Longer than the child read's own 1 s and 2 s retries.
        stack.data.lock().unwrap().fail_turn_gets.insert("c".into());
        list_report_observer(&stack, "cr_t_call-1", "c");
        crate::child_report::register(&stack.deps.iii, &stack.deps);
        tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
        assert!(fires(&stack, "p").is_empty());
        stack.data.lock().unwrap().fail_turn_gets.remove("c");
        let fired = fires_after_retry(&stack, "p", 1).await;
        assert_eq!(fired.len(), 1, "{fired:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_skips_a_parked_child() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        store_end(&stack, "p", "c", "completed", "42").await;
        observe_own_session(&stack, "w_c", "c").await;
        let result = crate::child_report::catch_up(&stack.deps, "cr_t_call-1").await;
        assert!(!result.is_some_and(|r| r.delivered));
        assert!(fires(&stack, "p").is_empty());
        assert_eq!(
            stored_binding(&stack, "cr_t_call-1").await.unwrap().fires,
            0
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn catch_up_after_a_live_fire_is_a_no_op() {
        let stack = Stack::new().await;
        park(&stack, "p").await;
        observe_report(&stack, "cr_t_call-1", "p", "c", Mode::All).await;
        let c = store_end(&stack, "p", "c", "completed", "42").await;
        observe_end(&stack, &c).await;
        assert_eq!(fires(&stack, "p").len(), 1);
        assert!(
            crate::child_report::catch_up(&stack.deps, "cr_t_call-1")
                .await
                .is_none()
        );
        assert_eq!(fires(&stack, "p").len(), 1);
    }

    /// The running parent turn "parent" (turn t_p) an in-turn spawn comes from.
    async fn spawning_parent(stack: &Stack) -> crate::types::turn::TurnRecord {
        let mut parent = crate::types::turn::tests::record();
        parent.session_id = "parent".into();
        parent.turn_id = "t_p".into();
        parent.status = TurnStatus::Running;
        parent.created_at = AgentMessage::now_ms() - 10;
        put(stack, &parent).await;
        parent
    }

    async fn spawn(
        stack: &Stack,
        parent: &crate::types::turn::TurnRecord,
        args: Value,
    ) -> Result<crate::subagent::ChildIds, crate::call::ResultData> {
        crate::subagent::spawn_from_turn(&stack.deps, parent, "call-1", &args, false).await
    }

    fn report_keys(stack: &Stack) -> Vec<String> {
        stack
            .data
            .lock()
            .unwrap()
            .state
            .iter()
            // A compare-and-delete leaves a null in this fake.
            .filter(|((s, k), v)| {
                s == crate::state::BINDING_SCOPE && k.starts_with("cr_") && !v.is_null()
            })
            .map(|((_, k), _)| k.clone())
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_in_turn_spawn_stores_its_report_before_the_child_is_seeded() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let child = spawn(
            &stack,
            &parent,
            json!({"task": "say hi", "model": "m", "display": {"name": "Reader"}}),
        )
        .await
        .unwrap();
        assert_eq!(child.report, crate::child_report::Report::On(Mode::All));
        let b = stored_binding(&stack, "cr_t_p_call-1").await.unwrap();
        assert_eq!(b.owner.session_id, "parent");
        assert_eq!(b.target.function_id, crate::functions::SEND_ID);
        assert_eq!(b.target.payload, Some(json!({"session_id": "parent"})));
        assert_eq!(
            b.dedup_key,
            Some(json!({"label": "child Reader", "action": "child Reader ends"}))
        );
        assert!(b.lifecycle.once);
        let due = AgentMessage::now_ms() + crate::child_report::EXPIRY_MS;
        assert!((b.lifecycle.expires_at.unwrap() - due).abs() < 5000);
        let source = b.source.as_ref().unwrap();
        assert_eq!(source.function_id, crate::child_report::SOURCE_ID);
        assert_eq!(
            source.args,
            Some(json!({"session_id": "created-child", "name": "Reader", "report": "all"}))
        );
        assert_eq!(
            source.filters,
            Some(json!({
                "input.session_id": {"$eq": "created-child"},
                "input.parent_session_id": {"$eq": "parent"},
            }))
        );
        assert_eq!(b.observer_id.as_deref(), Some("cr_t_p_call-1"));

        let calls = stack.data.lock().unwrap().calls.clone();
        let added = calls
            .iter()
            .position(|(f, p)| {
                f == "harness::state::compare-and-set"
                    && p["scope"] == crate::state::BINDING_SCOPE
                    && p["key"] == "cr_t_p_call-1"
            })
            .unwrap();
        let seeded = calls
            .iter()
            .position(|(f, p)| {
                (f == "state::set" || f == "harness::state::compare-and-set")
                    && p["scope"] == crate::state::TURN_SCOPE
                    && p["key"] == "created-child"
            })
            .unwrap();
        assert!(
            added < seeded,
            "report at {added}, child seeded at {seeded}"
        );

        let rows = crate::functions::observers_list::list(
            &stack.deps,
            crate::functions::observers_list::ObserversListRequest {
                session_id: Some("parent".into()),
            },
        )
        .await
        .unwrap()
        .observers;
        let row = rows
            .iter()
            .find(|r| r.observer_id == "cr_t_p_call-1")
            .unwrap();
        assert_eq!(row.label.as_deref(), Some("child Reader"));
        assert_eq!(row.action.as_deref(), Some("child Reader ends"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_self_spawn_is_refused_and_appends_nothing() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let Err(refused) = spawn(
            &stack,
            &parent,
            json!({"task": "say hi", "model": "m", "session_id": "parent"}),
        )
        .await
        else {
            panic!("a spawn into the caller's own session must be refused");
        };
        let text = refused.details["message"].as_str().unwrap_or_default();
        assert!(text.contains("your own session"), "{text}");
        assert!(text.contains("NEW id"), "{text}");
        assert!(!stack.data.lock().unwrap().messages.contains_key("parent"));
        assert!(report_keys(&stack).is_empty());
    }

    async fn direct_spawn(stack: &Stack, args: Value) -> crate::subagent::ChildIds {
        let req: crate::functions::spawn::SpawnRequest = serde_json::from_value(args).unwrap();
        crate::subagent::spawn_child(&stack.deps, &req, None)
            .await
            .unwrap()
    }

    // Prevents: an agent outside any iii turn (one another harness runs, through the
    // CLI) that names itself as the parent and is never notified when the child ends.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_naming_a_parent_notifies_it_once_with_the_reply() {
        let stack = Stack::new().await;
        park(&stack, "parent").await;
        let child = direct_spawn(
            &stack,
            json!({"task": "say hi", "model": "m", "parent_session_id": "parent",
                   "display": {"name": "Reader"}}),
        )
        .await;
        assert_eq!(child.report, crate::child_report::Report::On(Mode::All));
        let keys = report_keys(&stack);
        assert_eq!(keys.len(), 1, "{keys:?}");
        let b = stored_binding(&stack, &keys[0]).await.unwrap();
        assert_eq!(b.owner.session_id, "parent");
        assert_eq!(b.target.payload, Some(json!({"session_id": "parent"})));
        assert_eq!(
            b.source.as_ref().unwrap().args,
            Some(json!({"session_id": "created-child", "name": "Reader", "report": "all"}))
        );
        // Display and report only: the child takes no policy, depth or link from it.
        let seeded = stored(&stack, "created-child").await;
        assert!(seeded.parent.is_none());
        assert_eq!(seeded.depth, 0);
        assert_eq!(seeded.display_parent_session_id.as_deref(), Some("parent"));

        let c = store_end(&stack, "parent", "created-child", "completed", "42").await;
        let event = json!(crate::child_report::ended(&c, true).unwrap());
        assert!(
            deliver_one(&stack, &keys[0], "parent", event.clone())
                .await
                .delivered
        );
        assert!(
            !deliver_one(&stack, &keys[0], "parent", event)
                .await
                .delivered
        );
        let fired = fires(&stack, "parent");
        assert_eq!(fired.len(), 1, "{fired:?}");
        assert!(
            fired[0]
                .1
                .starts_with("[notification] child Reader finished: session created-child"),
            "{}",
            fired[0].1
        );
        assert!(report_keys(&stack).is_empty());
    }

    // A session another harness runs has no iii turn, and a notification still starts one there.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_reports_to_a_parent_another_harness_runs() {
        let stack = Stack::new().await;
        stack.data.lock().unwrap().harness = json!("acp-x");
        let child = direct_spawn(
            &stack,
            json!({"task": "say hi", "model": "m", "parent_session_id": "acp-parent"}),
        )
        .await;
        assert_eq!(child.report, crate::child_report::Report::On(Mode::All));
        let keys = report_keys(&stack);
        assert_eq!(keys.len(), 1, "{keys:?}");
        let b = stored_binding(&stack, &keys[0]).await.unwrap();
        assert_eq!(b.target.payload, Some(json!({"session_id": "acp-parent"})));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_reports_nothing_without_a_parent_that_takes_a_notification() {
        let stack = Stack::new().await;
        let child = direct_spawn(&stack, json!({"task": "say hi", "model": "m"})).await;
        assert_eq!(child.report, crate::child_report::Report::Off);
        // An iii session that never ran a turn has no model to run a notification on.
        let child = direct_spawn(
            &stack,
            json!({"task": "say hi", "model": "m", "parent_session_id": "never-ran"}),
        )
        .await;
        assert_eq!(child.report, crate::child_report::Report::Off);
        assert!(report_keys(&stack).is_empty());
    }

    // Prevents: a direct spawn that promises a report to a parent the report gate drops.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_reports_nothing_to_a_stopped_parent() {
        let stack = Stack::new().await;
        stack.reset("parent", TurnStatus::Cancelled).await;
        let child = direct_spawn(
            &stack,
            json!({"task": "say hi", "model": "m", "parent_session_id": "parent"}),
        )
        .await;
        assert_eq!(child.report, crate::child_report::Report::Off);
        assert!(report_keys(&stack).is_empty());
    }

    // Prevents: a task merged into another parent's running turn, whose end never reports
    // to the parent the spawn named, leaving a report observer active until its expiry.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_merged_into_a_running_turn_of_another_parent_reports_nothing() {
        let stack = Stack::new().await;
        park(&stack, "parent").await;
        stack.reset("busy", TurnStatus::Running).await;
        let child = direct_spawn(
            &stack,
            json!({"task": "say hi", "model": "m", "session_id": "busy",
                   "parent_session_id": "parent"}),
        )
        .await;
        assert!(child.reused);
        assert_eq!(child.report, crate::child_report::Report::Off);
        assert!(report_keys(&stack).is_empty());
    }

    // Prevents: a report kept on an unreadable running turn that may never send it,
    // parking the named parent with `observing` until the report expires.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_direct_spawn_merged_reports_off_when_the_running_turn_is_unreadable() {
        async fn merged(fail_last_read: bool) -> (Stack, crate::subagent::ChildIds) {
            let stack = Stack::new().await;
            park(&stack, "parent").await;
            stack.reset("busy", TurnStatus::Running).await;
            let mut busy = stored(&stack, "busy").await;
            busy.display_parent_session_id = Some("parent".into());
            put(&stack, &busy).await;
            stack.data.lock().unwrap().calls.clear();
            let reads = |stack: &Stack| {
                let data = stack.data.lock().unwrap();
                data.calls
                    .iter()
                    .filter(|(f, p)| {
                        f.ends_with("state::get")
                            && p["scope"] == crate::state::TURN_SCOPE
                            && p["key"] == "busy"
                    })
                    .count()
            };
            if fail_last_read {
                // The same spawn without the failure counts the reads; only the last one fails.
                let (dry, _) = Box::pin(merged(false)).await;
                let mut data = stack.data.lock().unwrap();
                data.pass_turn_gets = reads(&dry) - 1;
                data.fail_turn_gets.insert("busy".into());
            }
            let child = direct_spawn(
                &stack,
                json!({"task": "say hi", "model": "m", "session_id": "busy",
                       "parent_session_id": "parent"}),
            )
            .await;
            (stack, child)
        }
        let (_, ok) = merged(false).await;
        assert_eq!(ok.report, crate::child_report::Report::On(Mode::All));
        let (stack, child) = merged(true).await;
        assert!(child.reused);
        assert_eq!(child.report, crate::child_report::Report::Off);
        assert!(report_keys(&stack).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_spawn_whose_delivery_fails_leaves_no_report() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        stack.data.lock().unwrap().fail_appends = 1;
        assert!(
            spawn(&stack, &parent, json!({"task": "say hi", "model": "m"}))
                .await
                .is_err()
        );
        assert!(report_keys(&stack).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redriven_spawn_keeps_one_report() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let args = json!({"task": "say hi", "model": "m"});
        let first = spawn(&stack, &parent, args.clone()).await.unwrap();
        assert_eq!(first.report, crate::child_report::Report::On(Mode::All));
        let again = spawn(&stack, &parent, args).await.unwrap();
        assert!(matches!(again.report, crate::child_report::Report::On(_)));
        assert_eq!(report_keys(&stack), vec!["cr_t_p_call-1".to_string()]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redriven_spawn_reopens_an_observer_its_first_run_lost() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let args = json!({"task": "say hi", "model": "m"});
        spawn(&stack, &parent, args.clone()).await.unwrap();
        // The first run died between its reserve and its observe.
        stack.deps.observer_handles.remove("cr_t_p_call-1");
        spawn(&stack, &parent, args).await.unwrap();
        assert!(stack.deps.observer_handles.contains("cr_t_p_call-1"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_redriven_spawn_into_a_new_session_moves_its_report_there() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        // The first run created another child session, then died before seeding it.
        observe_report(&stack, "cr_t_p_call-1", "parent", "s_first", Mode::All).await;
        let child = spawn(&stack, &parent, json!({"task": "say hi", "model": "m"}))
            .await
            .unwrap();
        assert_eq!(child.session_id, "created-child");
        let b = stored_binding(&stack, "cr_t_p_call-1").await.unwrap();
        let source = b.source.unwrap();
        assert_eq!(source.args.unwrap()["session_id"], "created-child");
        assert_eq!(
            source.filters.unwrap()["input.session_id"],
            json!({"$eq": "created-child"})
        );
        // The old observer is disposed before the new one opens under the same id.
        assert!(stack.data.lock().unwrap().calls.iter().any(|(f, p)| {
            f == crate::bindings::OBSERVERS_DISPOSE_ID && p["id"] == "cr_t_p_call-1"
        }));
        assert!(stack.deps.observer_handles.contains("cr_t_p_call-1"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_spawn_after_an_own_observer_reports_failures_only() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        observe_own_session(&stack, "w_own", "parent").await;
        let child = spawn(&stack, &parent, json!({"task": "say hi", "model": "m"}))
            .await
            .unwrap();
        assert_eq!(
            child.report,
            crate::child_report::Report::On(Mode::Failures)
        );
        let b = stored_binding(&stack, "cr_t_p_call-1").await.unwrap();
        assert_eq!(b.source.unwrap().args.unwrap()["report"], "failures");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_full_parent_spawns_without_a_report() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        for i in 0..crate::bindings::MAX_BINDINGS_PER_SESSION {
            observe_own_session(&stack, &format!("w_{i}"), "parent").await;
        }
        let child = spawn(&stack, &parent, json!({"task": "say hi", "model": "m"}))
            .await
            .unwrap();
        assert_eq!(child.report, crate::child_report::Report::Capacity);
        assert!(report_keys(&stack).is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_own_observer_added_after_a_spawn_makes_its_report_failures_only() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let child = spawn(&stack, &parent, json!({"task": "say hi", "model": "m"}))
            .await
            .unwrap();
        assert_eq!(child.report, crate::child_report::Report::On(Mode::All));
        crate::child_report::report_failures_only(&stack.deps, "parent", parent.created_at).await;
        let b = stored_binding(&stack, "cr_t_p_call-1").await.unwrap();
        assert_eq!(b.source.unwrap().args.unwrap()["report"], "failures");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_older_report_is_not_switched() {
        let stack = Stack::new().await;
        let parent = spawning_parent(&stack).await;
        let mut old = report_binding("cr_t_old_call-0", "parent", "c_old", Mode::All);
        old.created_at = parent.created_at - 1;
        old.lifecycle.expires_at = Some(AgentMessage::now_ms() + crate::child_report::EXPIRY_MS);
        reserve(&stack, old).await;
        crate::child_report::report_failures_only(&stack.deps, "parent", parent.created_at).await;
        let b = stored_binding(&stack, "cr_t_old_call-0").await.unwrap();
        assert_eq!(b.source.unwrap().args.unwrap()["report"], "all");
    }
}

/// A message sent while its turn is being stopped.
mod after_a_stop {
    use super::*;
    use crate::functions::stop::{self, StopRequest};

    /// The turn `Stack::reset` leaves running.
    pub(super) const FIRST: &str = "t-s";

    pub(super) async fn running() -> Stack {
        let stack = Stack::new().await;
        stack.reset("s", TurnStatus::Running).await;
        stack
    }

    /// What a person sends: through the registered function, with a key.
    pub(super) async fn person_says(stack: &Stack, text: &str) -> SendResponse {
        let req = request("s", text, Some(text), None);
        Box::pin(handle_call(&stack.deps, req)).await.unwrap()
    }

    /// A message that came at `at` and took until now to get here.
    pub(super) async fn arrives_late(stack: &Stack, text: &str, at: i64) -> SendResponse {
        let mut req = request("s", text, Some(text), None);
        // A new chat has no turn to take it from.
        req.model = Some("m".into());
        let direct = DeliveryChannel::Direct;
        let at = Some(at);
        let send =
            handle_with_delivery_lock(&stack.deps, req, false, direct, false, at, None, None);
        Box::pin(send).await.unwrap()
    }

    pub(super) async fn stop(stack: &Stack) -> bool {
        let req = StopRequest {
            session_id: "s".into(),
            ..Default::default()
        };
        let stopped = Box::pin(stop::handle(&stack.deps, req)).await;
        stopped.unwrap().stopping
    }

    /// A stop that was asked for at `asked_at` and only now looks at the turn.
    async fn stop_from(stack: &Stack, asked_at: i64) -> bool {
        let req = StopRequest {
            session_id: "s".into(),
            ..Default::default()
        };
        let outcome = stop::stop_one_at(&stack.deps, req, asked_at, None).await;
        outcome.unwrap().stopping
    }

    /// The turn waits for a function of another worker.
    async fn waits_for_a_function(stack: &Stack) {
        let mut record = turn(stack).await;
        record.status = TurnStatus::AwaitingFunctions;
        let call = json!({"state": "pending", "function_id": "test::slow"});
        record
            .calls
            .insert("call_1".into(), serde_json::from_value(call).unwrap());
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
    }

    /// The step in which the turn finds out that it was stopped.
    pub(super) async fn step(stack: &Stack, turn_id: &str) {
        let at = turn(stack).await.step;
        let payload = json!({"session_id": "s", "turn_id": turn_id, "step": at});
        let payload = serde_json::from_value(payload).unwrap();
        let step = crate::turn_loop::run_step(&stack.deps, payload);
        Box::pin(step).await.unwrap();
    }

    pub(super) async fn turn(stack: &Stack) -> TurnRecord {
        crate::state::get_turn_unhydrated(&stack.deps.iii, "s", 1000)
            .await
            .unwrap()
            .unwrap()
    }

    /// The turns that started after the first one.
    pub(super) fn started(stack: &Stack) -> Vec<String> {
        let data = stack.data.lock().unwrap();
        let steps = data.calls.iter().filter(|(id, _)| id == "harness::turn");
        steps
            .filter_map(|(_, step)| step["turn_id"].as_str())
            .filter(|turn_id| *turn_id != FIRST)
            .map(str::to_string)
            .collect()
    }

    /// The transcript: each text, and `(stopped)`.
    pub(super) fn transcript(stack: &Stack) -> Vec<String> {
        let data = stack.data.lock().unwrap();
        let entries = data.messages.get("s").into_iter().flatten();
        entries
            .map(|entry| {
                let text = entry["message"]["content"][0]["text"].as_str();
                text.unwrap_or("(stopped)").to_string()
            })
            .collect()
    }

    /// A stop closes the card on which the turn asked for a secret, and leaves
    /// an ordinary question to its answer.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_closes_the_card_for_a_secret() {
        for clock_set_back in [false, true] {
            closes_the_card_for_a_secret(clock_set_back).await;
        }
    }

    /// With the clock set back over a restart, the turn's stamps lie ahead of
    /// the stop.
    async fn closes_the_card_for_a_secret(clock_set_back: bool) {
        let stack = running().await;
        if clock_set_back {
            let mut ahead = turn(&stack).await;
            let at = crate::types::message::AgentMessage::now_ms() + 3_600_000;
            ahead.opened_at = Some(at);
            ahead.written_at = Some(at);
            crate::state::put_turn(&stack.deps.iii, &ahead, 1000)
                .await
                .unwrap();
        }
        let ask = json!({"questions": [{"header": "Builds", "question": "How?",
            "options": [{"label": "Isolate"}, {"label": "Allow-list"}]}]});
        let ask = serde_json::from_value(ask).unwrap();
        let key = |question: &str| {
            let scope = crate::ask_store::SCOPE.to_string();
            (scope, format!("s/{question}"))
        };
        for question in ["plain", "secret"] {
            crate::ask_store::accept(&stack.deps, "s", FIRST, question, &ask)
                .await
                .unwrap();
        }
        let card = json!({"label": "npm token",
            "reason": "To publish the package.", "reader": "ide", "expires_at": 1,
            // As it is stored: the swap compares the whole row.
            "fields": [{"name": "NPM_TOKEN", "label": "npm token",
                "secret": true, "optional": false}],
            "call": {"request_id": "0".repeat(32),
                "command": {"command": "npm", "args": ["publish"], "cwd": "/w"}}});
        {
            let mut data = stack.data.lock().unwrap();
            data.state.get_mut(&key("secret")).unwrap()["secret"] = card;
        }
        assert!(stop(&stack).await);
        let state = |question: &str| {
            let data = stack.data.lock().unwrap();
            data.state[&key(question)]["state"].clone()
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
        while state("secret") != "withdrawn" {
            assert!(tokio::time::Instant::now() < deadline, "still open");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(state("plain"), "open");
    }

    /// The last turn ended as stopped before it asked the model anything.
    async fn assert_stopped(stack: &Stack, turn_id: &str) {
        step(stack, turn_id).await;
        let ended = turn(stack).await;
        assert_eq!(
            (&*ended.turn_id, ended.status),
            (turn_id, TurnStatus::Cancelled)
        );
        assert!(!ended.continues && ended.exchange_finished, "{ended:?}");
        let data = stack.data.lock().unwrap();
        assert!(!data.calls.iter().any(|(id, _)| id == "router::chat"));
    }

    /// The first turn ended by the stop, with nothing after it.
    async fn assert_silent(stack: &Stack) {
        assert_eq!(started(stack), [] as [String; 0]);
        let ended = turn(stack).await;
        assert_eq!(ended.turn_id, FIRST);
        assert_eq!(ended.status, TurnStatus::Cancelled);
        assert!(!ended.continues && ended.exchange_finished, "{ended:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_of_a_person_gets_a_turn_of_its_own() {
        let stack = running().await;
        assert!(stop(&stack).await);
        let sent = person_says(&stack, "What is left?").await;
        assert_eq!((sent.queued, sent.turn_id.as_str()), (Some(true), FIRST));
        step(&stack, FIRST).await;

        let next = turn(&stack).await;
        assert_eq!(started(&stack), [next.turn_id.as_str()]);
        assert_eq!(next.status, TurnStatus::Running);
        assert!(!next.abort);
        assert_eq!(transcript(&stack), ["(stopped)", "What is left?"]);

        // The queue delivers a step at least once.
        step(&stack, FIRST).await;
        assert_eq!(started(&stack), [next.turn_id.as_str()]);
    }

    /// While a function of another worker runs, a message joins the turn
    /// instead of waiting in the queue.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_that_joins_the_stopped_turn_gets_one_too() {
        let stack = running().await;
        waits_for_a_function(&stack).await;
        assert!(stop(&stack).await);
        let sent = person_says(&stack, "What is left?").await;
        assert_eq!((sent.merged, sent.queued), (Some(true), None));
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(turn(&stack).await.turn_id, started(&stack)[0]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_already_waited_is_dropped_with_the_turn() {
        let stack = running().await;
        let sent = person_says(&stack, "And the tests?").await;
        assert_eq!(sent.queued, Some(true));
        assert!(stop(&stack).await);
        step(&stack, FIRST).await;
        assert_silent(&stack).await;
        assert_eq!(transcript(&stack), ["And the tests?", "(stopped)"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_or_an_observer_starts_nothing() {
        let stack = running().await;
        assert!(stop(&stack).await);
        // A send no person made: `handle` is what an agent's own send runs.
        let key = Some("agent-1");
        handle(&stack.deps, request("s", "Report.", key, None))
            .await
            .unwrap();
        // A script, with no key.
        handle_call(&stack.deps, request("s", "Nightly.", None, None))
            .await
            .unwrap();
        // An observer, and the report of a sub-agent, which is one too.
        let fire = async |entry_id: &str, binding: &str| {
            let fired = AgentMessage::user_text("[notification] fired");
            let origin = json!({"notification": true, "binding": binding});
            inject(&stack.deps, "s", fired, Some(entry_id), Some(&origin))
                .await
                .unwrap();
        };
        let report = "cr_1";
        assert!(crate::child_report::is_report_id(report));
        fire("e_fire_sub_1", "sub").await;
        fire("e_fire_cr_1_1", report).await;
        step(&stack, FIRST).await;
        assert_silent(&stack).await;
        assert_eq!(transcript(&stack).len(), 5);
        // One that fires once the turn has ended starts a turn, stop or not.
        fire("e_fire_sub_2", "sub").await;
        assert_eq!(started(&stack).len(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_second_stop_ends_the_new_turn() {
        // While the first turn still ends: the message waited by then.
        let stack = running().await;
        assert!(stop(&stack).await);
        person_says(&stack, "What is left?").await;
        assert!(stop(&stack).await);
        step(&stack, FIRST).await;
        assert_silent(&stack).await;

        // And once the new one runs.
        let stack = running().await;
        assert!(stop(&stack).await);
        person_says(&stack, "What is left?").await;
        step(&stack, FIRST).await;
        assert!(stop(&stack).await);
        let next = started(&stack);
        assert!(turn(&stack).await.abort);
        step(&stack, &next[0]).await;
        assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
        assert_eq!(turn(&stack).await.turn_id, next[0]);
    }

    /// A send takes a while to start its turn. A stop that comes meanwhile is
    /// about that message, whatever the stop found.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_reaches_a_message_still_on_its_way() {
        // Nothing ran yet, in a chat that has turns and in a new one.
        for new in [false, true] {
            let stack = Stack::new().await;
            if !new {
                stack.reset("s", TurnStatus::Completed).await;
            }
            let at = stack.deps.cancels.tick(None);
            // The chat may not be there yet either.
            stack.data.lock().unwrap().gone = new;
            assert!(!stop(&stack).await);
            stack.data.lock().unwrap().gone = false;
            let sent = arrives_late(&stack, "What is left?", at).await;
            assert!(turn(&stack).await.abort);
            assert_stopped(&stack, &sent.turn_id).await;
            assert_eq!(transcript(&stack), ["What is left?", "(stopped)"]);
            // What comes after the stop runs.
            let next = person_says(&stack, "And now?").await;
            let running = turn(&stack).await;
            assert_eq!(running.turn_id, next.turn_id);
            assert!(!running.abort);
        }

        // It ended the turn that ran, before the message was here.
        let stack = running().await;
        let at = stack.deps.cancels.tick(None);
        assert!(stop(&stack).await);
        step(&stack, FIRST).await;
        let sent = arrives_late(&stack, "What is left?", at).await;
        assert_ne!(sent.turn_id, FIRST);
        assert_stopped(&stack, &sent.turn_id).await;

        // The turn still ends.
        for merges in [false, true] {
            let stack = running().await;
            if merges {
                waits_for_a_function(&stack).await;
            }
            let at = stack.deps.cancels.tick(None);
            assert!(stop(&stack).await);
            let sent = arrives_late(&stack, "What is left?", at).await;
            assert_eq!(sent.turn_id, FIRST);
            step(&stack, FIRST).await;
            assert_silent(&stack).await;
        }

        // It was not the first stop: the message came between the two.
        let stack = running().await;
        assert!(stop(&stack).await);
        let at = stack.deps.cancels.tick(None);
        stop(&stack).await;
        step(&stack, FIRST).await;
        let sent = arrives_late(&stack, "What is left?", at).await;
        assert_stopped(&stack, &sent.turn_id).await;
    }

    /// So is a message to a sub-agent, when its parent is stopped.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_reaches_a_message_on_its_way_to_a_sub_agent() {
        let stack = Stack::new().await;
        stack.reset("s", TurnStatus::Completed).await;
        let children = [("parent".into(), vec!["s".into()])];
        stack.data.lock().unwrap().children = children.into();
        let at = stack.deps.cancels.tick(None);
        let req = StopRequest {
            session_id: "parent".into(),
            ..Default::default()
        };
        stop::handle(&stack.deps, req).await.unwrap();
        arrives_late(&stack, "What is left?", at).await;
        assert!(turn(&stack).await.abort);
    }

    /// But a stop that ended the compaction after a turn ended nothing else:
    /// what waited for it gets its turn, and so does what was on its way. Any
    /// other stop is about that too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_of_the_compaction_leaves_what_waited_for_it() {
        for waits in [true, false] {
            for (compaction_stopped, again) in [(true, false), (true, true), (false, false)] {
                let stack = running().await;
                let cancels = &stack.deps.cancels;
                let at = cancels.tick(None);
                let asked_at = cancels.tick(None);
                cancels.note_stop("s", asked_at, None);
                if again {
                    cancels.note_stop("s", cancels.tick(None), None);
                }
                let mut record = turn(&stack).await;
                record.status = TurnStatus::Completed;
                record.compaction_stopped = compaction_stopped;
                let answered = match (compaction_stopped, waits) {
                    // As the end of the compaction left it.
                    (true, _) => asked_at,
                    (false, true) => at,
                    // What it answered was written after that stop.
                    (false, false) => cancels.tick(None),
                };
                record.written_at = Some(answered);
                record.continues = waits;
                crate::state::put_turn(&stack.deps.iii, &record, 1000)
                    .await
                    .unwrap();
                if waits {
                    step(&stack, FIRST).await;
                } else {
                    arrives_late(&stack, "What is left?", at).await;
                }
                let next = turn(&stack).await;
                assert_eq!(started(&stack), [next.turn_id.as_str()]);
                let stopped = again || !compaction_stopped;
                assert_eq!(next.abort, stopped, "{waits} {again}");
                assert_eq!(cancels.is_fired(&next.turn_id), stopped);
                if !stopped {
                    // The same stop, that looks again once the turn began.
                    assert!(!stop_from(&stack, asked_at).await);
                    assert!(!turn(&stack).await.abort);
                }
            }
        }
    }

    /// A message written after a second stop of the compaction is not about it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_after_the_stops_of_the_compaction_gets_its_turn() {
        let stack = running().await;
        let cancels = &stack.deps.cancels;
        let mut record = turn(&stack).await;
        record.status = TurnStatus::Completed;
        record.compaction_stopped = true;
        record.written_at = Some(cancels.tick(None));
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        cancels.note_stop("s", record.written_at.unwrap(), None);
        cancels.note_stop("s", cancels.tick(None), None);
        let at = cancels.tick(None);
        arrives_late(&stack, "What is left?", at).await;
        let next = turn(&stack).await;
        assert_eq!(started(&stack), [next.turn_id.as_str()]);
        assert!(!next.abort);
        assert_eq!(next.written_at, Some(at));
    }

    /// A stop that was refused stopped nothing: the turn goes on, and so does
    /// what came before the stop.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_stop_leaves_what_came_before_it() {
        // Its sub-agents can't be read, or they can and its turn can't.
        for down in ["session::list", "state::get"] {
            let stack = Stack::new().await;
            stack.reset("s", TurnStatus::Completed).await;
            let at = stack.deps.cancels.tick(None);
            // One before it was not refused, and still counts.
            let earlier = stack.deps.cancels.tick(None);
            stack.deps.cancels.note_stop("s", earlier, None);
            let after = stack.deps.cancels.tick(None);
            let fails = move |data: &mut Data| data.down = Some(down);
            stack.data.lock().unwrap().meanwhile = Some(("session::list", Box::new(fails)));
            let req = StopRequest {
                session_id: "s".into(),
                ..Default::default()
            };
            let refused = Box::pin(stop::handle(&stack.deps, req)).await;
            assert!(refused.is_err(), "{down}");
            stack.data.lock().unwrap().down = None;
            let counts = stack.deps.cancels.stopped_since("s", Some(at));
            assert_eq!(counts, Some(earlier), "{down}");
            arrives_late(&stack, "What is left?", after).await;
            assert!(!turn(&stack).await.abort, "{down}");
        }

        // One that reached its turn counts, whatever failed: the write after
        // that, or the first look at the turn as well.
        for looks_twice in [false, true] {
            let stack = running().await;
            let at = stack.deps.cancels.tick(None);
            let fails = move |data: &mut Data| {
                data.down = Some("state::set");
                data.fail_turn_get = looks_twice;
            };
            stack.data.lock().unwrap().meanwhile = Some(("session::list", Box::new(fails)));
            let req = StopRequest {
                session_id: "s".into(),
                ..Default::default()
            };
            assert!(Box::pin(stop::handle(&stack.deps, req)).await.is_err());
            assert!(!stack.data.lock().unwrap().fail_turn_get);
            assert!(stack.deps.cancels.is_fired(FIRST));
            assert!(stack.deps.cancels.stopped_since("s", Some(at)).is_some());
        }
    }

    /// It comes when the turn is being written, and finds the one before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_reaches_a_turn_that_is_just_starting() {
        let stack = Stack::new().await;
        stack.reset("s", TurnStatus::Completed).await;
        let cancels = stack.deps.cancels.clone();
        let comes = move |_: &mut Data| cancels.note_stop("s", cancels.tick(None), None);
        stack.data.lock().unwrap().meanwhile = Some(("state::set", Box::new(comes)));
        let sent = person_says(&stack, "What is left?").await;
        assert!(!turn(&stack).await.abort);
        assert!(stack.deps.cancels.is_fired(&sent.turn_id));
    }

    /// The turn it was asked for ends, and the next one begins, before the
    /// stop looks.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_does_not_signal_the_turn_of_a_later_message() {
        let stack = running().await;
        let mut next = turn(&stack).await;
        next.turn_id = "t-next".into();
        let cancels = stack.deps.cancels.clone();
        let begins = move |data: &mut Data| {
            next.written_at = Some(cancels.tick(None));
            next.opened_at = next.written_at;
            let key = (crate::state::TURN_SCOPE.to_string(), "s".to_string());
            data.state.insert(key, serde_json::to_value(next).unwrap());
        };
        stack.data.lock().unwrap().meanwhile = Some(("session::list", Box::new(begins)));
        assert!(!stop(&stack).await);
        assert_eq!(turn(&stack).await.turn_id, "t-next");
        assert!(!turn(&stack).await.abort);
        assert!(!stack.deps.cancels.is_fired("t-next"));
    }

    /// The message has its row in the queue once the stopped turn has read it
    /// for the last time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_queued_as_the_turn_ends_gets_one_too() {
        let stack = running().await;
        person_says(&stack, "What is left?").await;
        let row = {
            let mut data = stack.data.lock().unwrap();
            let queue = crate::state::QUEUE_SCOPE;
            let key = data.state.keys().find(|(scope, _)| scope == queue);
            let key = key.unwrap().clone();
            let row = data.state.remove(&key).unwrap();
            (key, row)
        };
        assert!(stop(&stack).await);
        let at = stack.deps.cancels.tick(None);
        let lands = move |data: &mut Data| {
            let (key, mut row) = row;
            row["written_at"] = json!(at);
            data.state.insert(key, row);
        };
        // The notice that it stopped follows the turn's last write.
        stack.data.lock().unwrap().meanwhile = Some(("session::append", Box::new(lands)));
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(turn(&stack).await.turn_id, started(&stack)[0]);
        assert_eq!(transcript(&stack), ["(stopped)", "What is left?"]);
    }

    /// Its send may wait for the turn that runs, as with another folder. The
    /// queue holds the message by then, and the person can take it back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_queued_message_counts_once_and_only_while_it_waits() {
        let elsewhere = async |stack: &Stack| {
            let mut req = request("s", "What is left?", Some("k"), None);
            let metadata = json!({"fs_scope": {"root": "/tmp/elsewhere"}});
            req.options.as_mut().unwrap().metadata = Some(metadata);
            let sent = handle_call(&stack.deps, req).await.unwrap();
            assert_eq!(sent.queued, Some(true));
            let refreshed = turn(stack).await;
            let root = refreshed.options.filesystem_root();
            assert_eq!(root, Some("/tmp/elsewhere"));
            assert_eq!(refreshed.written_at, None);
        };
        // Taken back.
        let stack = running().await;
        assert!(stop(&stack).await);
        elsewhere(&stack).await;
        let queue = crate::state::QUEUE_SCOPE;
        let waits = |(scope, _): &(String, String), _: &mut Value| scope != queue;
        stack.data.lock().unwrap().state.retain(waits);
        step(&stack, FIRST).await;
        assert_silent(&stack).await;

        // Left there.
        let stack = running().await;
        assert!(stop(&stack).await);
        elsewhere(&stack).await;
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
    }

    /// The turn may end by itself, and the next one begin, while a stop is on
    /// its way: the stop came for the one before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_leaves_the_turn_of_a_later_message_alone() {
        let stack = Stack::new().await;
        stack.reset("s", TurnStatus::Completed).await;
        let before = stack.deps.cancels.tick(None);
        let sent = person_says(&stack, "What is left?").await;
        assert!(!stop_from(&stack, before).await);
        assert!(!turn(&stack).await.abort);
        // What nobody typed is what the stop came for.
        let mut record = turn(&stack).await;
        assert_eq!(record.turn_id, sent.turn_id);
        record.opened_at = None;
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        assert!(stop_from(&stack, before).await);
        assert!(turn(&stack).await.abort);

        // The same when a stopped turn gave the message its own.
        let stack = running().await;
        assert!(stop(&stack).await);
        let before = stack.deps.cancels.tick(None);
        person_says(&stack, "What is left?").await;
        step(&stack, FIRST).await;
        assert!(!stop_from(&stack, before).await);
        assert!(!turn(&stack).await.abort);

        // The same for a turn that ended and still promises the next one.
        for (written_at, kept) in [(before + 1, true), (before - 1, false)] {
            let stack = running().await;
            let mut record = turn(&stack).await;
            record.status = TurnStatus::Completed;
            record.continues = true;
            record.written_at = Some(written_at);
            crate::state::put_turn(&stack.deps.iii, &record, 1000)
                .await
                .unwrap();
            assert!(stop_from(&stack, before).await);
            assert_eq!(turn(&stack).await.continues, kept);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_harness_that_dies_in_between_runs_it_once() {
        // Right after the stop: only the record knows of it.
        let stack = running().await;
        stop(&stack).await;
        person_says(&stack, "What is left?").await;
        stack.deps.cancels.clear(FIRST);
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(transcript(&stack), ["(stopped)", "What is left?"]);
        // The message left the queue only once the record knew of it.
        {
            let data = stack.data.lock().unwrap();
            let first = |found: &dyn Fn(&str, &Value) -> bool| {
                let mut calls = data.calls.iter();
                calls.position(|(id, p)| found(id, p)).unwrap()
            };
            let noted = first(&|id, p| {
                id == "state::set"
                    && p["value"]["turn_id"] == FIRST
                    && p["value"]["written_at"] != Value::Null
            });
            let shown = first(&|id, p| {
                id == "session::append" && p["message"]["content"][0]["text"] == "What is left?"
            });
            assert!(noted < shown, "{noted} {shown}");
        }

        // Once the message was out of the queue, before the turn's last write.
        let stack = running().await;
        stop(&stack).await;
        person_says(&stack, "What is left?").await;
        let mut record = turn(&stack).await;
        record.written_at = Some(AgentMessage::now_ms());
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        assert_eq!(stack.drain("s").await, 1);
        stack.deps.cancels.clear(FIRST);
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);

        // After that write, before the next turn's.
        let stack = running().await;
        let mut record = turn(&stack).await;
        record.status = TurnStatus::Cancelled;
        record.abort = true;
        record.continues = true;
        record.stopped_at = Some(1);
        record.written_at = Some(2);
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        step(&stack, FIRST).await;
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(turn(&stack).await.turn_id, started(&stack)[0]);
    }

    /// The harness died with the message in the queue and before the send noted
    /// its key: the client heard nothing and sends it again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_sent_again_after_that_is_known() {
        // Typed, and said aloud to a side chat, that waits or is at rest: that
        // one gets its turn too, but answers no card.
        for (voice, waits) in [(false, true), (true, true), (true, false)] {
            let voice = voice.then(|| json!({}));
            let stack = running().await;
            if voice.is_some() {
                let of = crate::side_chat::SIDE_CHAT_OF;
                let side_chat = json!({of: "main", "title_manual": true});
                stack.data.lock().unwrap().metadata = side_chat;
            }
            if waits {
                stop(&stack).await;
            } else {
                stack.reset("s", TurnStatus::Completed).await;
            }
            let says = async || {
                let text = "What is left?";
                let mut req = request("s", text, Some(text), None);
                let spoken = voice.clone().map(|v| serde_json::from_value(v).unwrap());
                req.options.get_or_insert_default().voice = spoken;
                Box::pin(handle_call(&stack.deps, req)).await.unwrap()
            };
            let first = says().await;
            let key = (crate::state::IDEM_SCOPE.to_string(), "What is left?".into());
            let noted = stack.data.lock().unwrap().state.remove(&key).unwrap();
            if waits {
                step(&stack, FIRST).await;
            }
            let again = says().await;
            assert_eq!(again.deduplicated, Some(true));
            assert_eq!(again.turn_id, first.turn_id);
            assert_eq!(started(&stack).len(), 1);
            let said = transcript(&stack);
            assert_eq!(said.last().unwrap(), "What is left?");
            assert_eq!(said.len(), 1 + usize::from(waits));
            // As the send itself would have noted it.
            let kept = stack.data.lock().unwrap().state[&key].clone();
            for field in ["session_id", "turn_id", "entry_id", "person"] {
                assert_eq!(kept[field], noted[field], "{field}");
            }
            assert_eq!(kept["person"].as_bool(), voice.is_none().then_some(true));
        }
    }

    /// The harness started again, and the system's clock is an hour behind what
    /// it had written.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_clock_set_back_loses_no_stop_and_no_message() {
        let ahead = AgentMessage::now_ms() + 3_600_000;
        // The turn's own message was not sent after the stop.
        let stack = running().await;
        let mut record = turn(&stack).await;
        (record.written_at, record.opened_at) = (Some(ahead), Some(ahead));
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        assert!(stop(&stack).await);
        assert!(turn(&stack).await.abort);
        step(&stack, FIRST).await;
        assert_silent(&stack).await;

        // One sent after a stop that only the record knows of.
        let stack = running().await;
        assert!(stop(&stack).await);
        let mut record = turn(&stack).await;
        record.stopped_at = Some(ahead);
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        stack.deps.cancels.clear(FIRST);
        person_says(&stack, "What is left?").await;
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        // The new turn can be stopped.
        assert!(stop(&stack).await);
        let next = turn(&stack).await;
        assert!(next.abort && next.turn_id == started(&stack)[0]);
        step(&stack, &next.turn_id).await;
        let ended = turn(&stack).await;
        assert_eq!(ended.turn_id, next.turn_id);
        assert_eq!(ended.status, TurnStatus::Cancelled);
        assert!(!ended.continues);
    }

    /// The harness died with a stop and a message on their way: neither the
    /// stop's stamp nor the send's key was noted, and the client sends again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_nobody_confirmed_is_never_lost() {
        let forget_key = |stack: &Stack| {
            let key = (crate::state::IDEM_SCOPE.to_string(), "What is left?".into());
            stack.data.lock().unwrap().state.remove(&key).unwrap();
        };
        // It waited when the stop came, so it was dropped with the turn.
        let stack = running().await;
        person_says(&stack, "What is left?").await;
        assert!(stop(&stack).await);
        forget_key(&stack);
        step(&stack, FIRST).await;
        assert_silent(&stack).await;
        let again = person_says(&stack, "What is left?").await;
        assert_eq!(again.deduplicated, None);
        assert_eq!(started(&stack), [again.turn_id.as_str()]);
        assert_eq!(transcript(&stack), ["What is left?", "(stopped)"]);

        // Only the provider heard of the stop: the turn ends as cancelled, and
        // nothing says when that was asked for.
        let stack = running().await;
        person_says(&stack, "What is left?").await;
        forget_key(&stack);
        let mut record = turn(&stack).await;
        record.abort = true;
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        step(&stack, FIRST).await;
        assert_eq!(started(&stack).len(), 1);
        let again = person_says(&stack, "What is left?").await;
        assert_eq!(again.deduplicated, Some(true));
        assert_eq!(started(&stack).len(), 1);

        // The same, but the turn had taken it in long before.
        let stack = running().await;
        let mut record = turn(&stack).await;
        record.abort = true;
        (record.opened_at, record.written_at) = (Some(1), Some(2));
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
        step(&stack, FIRST).await;
        assert_silent(&stack).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_session_being_deleted_starts_nothing() {
        let stack = running().await;
        stop(&stack).await;
        person_says(&stack, "What is left?").await;
        let guard = crate::functions::delete_session_tree::GUARDS;
        let key = (guard.to_string(), "s".to_string());
        stack.data.lock().unwrap().state.insert(key, json!("s"));
        stack.deps.liveness.invalidate();
        step(&stack, FIRST).await;
        assert_silent(&stack).await;
    }
}

/// The harness dies after it started the turn of a message and before it noted
/// the send's key. The client heard nothing and sends the message again.
mod sent_again_after_a_crash {
    use super::after_a_stop::{FIRST, person_says, running, started, step, stop, transcript, turn};
    use super::*;

    const TEXT: &str = "What is left?";

    /// A chat whose last turn is over.
    async fn idle() -> Stack {
        let stack = Stack::new().await;
        stack.reset("s", TurnStatus::Completed).await;
        stack
    }

    /// A turn that waits for a function: a message joins it.
    async fn in_a_function() -> Stack {
        let stack = running().await;
        set(&stack, |record| {
            let call = json!({"state": "pending", "function_id": "test::slow"});
            let call = serde_json::from_value(call).unwrap();
            record.status = TurnStatus::AwaitingFunctions;
            record.calls.insert("call_1".into(), call);
        })
        .await;
        stack
    }

    /// What the crash leaves: the turn, without the send's own note.
    fn forget_key(stack: &Stack) -> Value {
        let key = (crate::state::IDEM_SCOPE.to_string(), TEXT.to_string());
        stack.data.lock().unwrap().state.remove(&key).unwrap()
    }

    async fn set(stack: &Stack, change: impl FnOnce(&mut TurnRecord)) {
        let mut record = turn(stack).await;
        change(&mut record);
        crate::state::put_turn(&stack.deps.iii, &record, 1000)
            .await
            .unwrap();
    }

    /// The second send is answered as the first one was, and runs nothing.
    async fn assert_known(stack: &Stack, first: &SendResponse, turns: usize) {
        let again = person_says(stack, TEXT).await;
        assert_eq!(again.deduplicated, Some(true));
        assert_eq!(again.turn_id, first.turn_id);
        assert_eq!(again.session_id, first.session_id);
        assert_eq!((again.queued, again.merged), (None, None));
        assert_eq!(started(stack).len(), turns);
        let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000);
        assert!(rows.await.unwrap().is_empty());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_turn_it_started_knows_it() {
        // While that turn runs, and once it answered.
        for status in [TurnStatus::Running, TurnStatus::Completed] {
            let stack = idle().await;
            let first = person_says(&stack, TEXT).await;
            let noted = forget_key(&stack);
            set(&stack, |record| record.status = status).await;
            assert_known(&stack, &first, 1).await;
            assert_eq!(transcript(&stack), [TEXT]);
            // From here on as the send itself would have noted it.
            let kept = forget_key(&stack);
            for field in ["session_id", "turn_id", "entry_id", "person"] {
                assert_eq!(kept[field], noted[field], "{field}");
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_turn_it_joined_knows_it() {
        let stack = in_a_function().await;
        let first = person_says(&stack, TEXT).await;
        assert_eq!(first.merged, Some(true));
        forget_key(&stack);
        set(&stack, |record| record.status = TurnStatus::Completed).await;
        assert_known(&stack, &first, 0).await;
    }

    /// It joined a turn that was stopped by then: the next one answers it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stopped_turn_with_one_after_it_knows_it() {
        let stack = in_a_function().await;
        assert!(stop(&stack).await);
        let first = person_says(&stack, TEXT).await;
        assert_eq!(first.merged, Some(true));
        // While it ends, and once the next one took the record.
        forget_key(&stack);
        assert_known(&stack, &first, 0).await;
        forget_key(&stack);
        step(&stack, FIRST).await;
        assert_ne!(turn(&stack).await.turn_id, FIRST);
        assert_known(&stack, &first, 1).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn it_is_still_known_after_the_next_turn_took_the_record() {
        let stack = idle().await;
        let first = person_says(&stack, TEXT).await;
        forget_key(&stack);
        set(&stack, |record| record.status = TurnStatus::Completed).await;
        person_says(&stack, "And the tests?").await;
        set(&stack, |record| record.status = TurnStatus::Completed).await;
        assert_ne!(turn(&stack).await.turn_id, first.turn_id);
        assert_known(&stack, &first, 2).await;
    }

    /// Two copies on their way at once: both looked before either was taken in.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_second_of_two_copies_starts_nothing() {
        for status in [TurnStatus::Running, TurnStatus::Completed] {
            let stack = idle().await;
            let first = person_says(&stack, TEXT).await;
            set(&stack, |record| record.status = status).await;
            let message = normalize_message(MessageInput::Text(TEXT.into())).unwrap();
            let entry_id = ids::idem_user_entry_id(TEXT);
            let options = turn(&stack).await.options;
            let cfg = stack.deps.cfg().await;
            let copy = Delivery {
                channel: DeliveryChannel::Direct,
                continuation_entry_id: None,
                message: &message,
                entry_id: Some(&entry_id),
                origin: None,
                sender: None,
                lineage: &TurnLineage::default(),
                caller_holds_session_lock: false,
                skills_explicit: false,
                written_at: Some(1),
                keyed: true,
                inherits_prompt: true,
                budget_ledger: None,
                voice: None,
            };
            let (outcome, _) = deliver(&stack.deps, &cfg, "s", options, copy)
                .await
                .unwrap();
            assert!(outcome.deduplicated);
            assert_eq!(outcome.turn_id, first.turn_id);
            assert_eq!(started(&stack).len(), 1);
            assert_eq!(transcript(&stack), [TEXT]);
        }
    }

    /// The other way around: a turn that gave the message no answer, and never
    /// will, does not know it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_without_an_answer_gets_one() {
        // Its turn was stopped.
        let stack = idle().await;
        let first = person_says(&stack, TEXT).await;
        forget_key(&stack);
        assert!(stop(&stack).await);
        step(&stack, &first.turn_id).await;
        assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
        let again = person_says(&stack, TEXT).await;
        assert_eq!(again.deduplicated, None);
        assert_ne!(again.turn_id, first.turn_id);
        assert_eq!(turn(&stack).await.turn_id, again.turn_id);

        // It joined a turn that was stopped, and then another turn started.
        let stack = in_a_function().await;
        assert_eq!(person_says(&stack, TEXT).await.merged, Some(true));
        forget_key(&stack);
        assert!(stop(&stack).await);
        step(&stack, FIRST).await;
        assert_eq!(turn(&stack).await.status, TurnStatus::Cancelled);
        person_says(&stack, "And the tests?").await;
        set(&stack, |record| record.status = TurnStatus::Completed).await;
        assert_eq!(person_says(&stack, TEXT).await.deduplicated, None);
        assert_eq!(started(&stack).len(), 2);

        // Its turn could not start: the send failed, and so may be repeated.
        let stack = idle().await;
        stack.data.lock().unwrap().fail_enqueues = 5;
        let refused = handle_call(&stack.deps, request("s", TEXT, Some(TEXT), None)).await;
        assert!(refused.is_err());
        assert_eq!(turn(&stack).await.status, TurnStatus::Failed);
        assert_eq!(stack.data.lock().unwrap().fail_enqueues, 0);
        let again = person_says(&stack, TEXT).await;
        assert_eq!(again.deduplicated, None);
        assert_eq!(turn(&stack).await.turn_id, again.turn_id);
        assert_eq!(turn(&stack).await.status, TurnStatus::Running);
        assert_eq!(transcript(&stack)[0], TEXT);
    }
}

/// The answer to a question its agent kept working beside.
mod keep_working_answers {
    use super::after_a_stop::{started, transcript, turn};
    use super::*;

    const ANSWER: &str = "Builds: Isolate";

    async fn asked(status: TurnStatus) -> Stack {
        let stack = Stack::new().await;
        stack.reset("s", status).await;
        let ask = json!({"questions":[{"header":"Builds","question":"How?",
            "options":[{"label":"Isolate"},{"label":"Allow-list"}]}], "keep_working": true});
        let ask = serde_json::from_value(ask).unwrap();
        crate::ask_store::accept(&stack.deps, "s", "t-s", "q", &ask)
            .await
            .unwrap();
        stack
    }

    async fn answer(stack: &Stack) {
        let req = json!({"session_id":"s","question_id":"q","by":{"channel":"chat"},
            "answers":[{"header":"Builds","choice":"Isolate"}]});
        let answer = crate::ask_store::answer(&stack.deps, serde_json::from_value(req).unwrap());
        let closed = Box::pin(answer).await.unwrap();
        assert_eq!(closed.outcome, Some(crate::ask_store::Outcome::Answered));
    }

    async fn queued(stack: &Stack) -> usize {
        let rows = crate::state::list_queued(&stack.deps.iii, "s", 1000);
        rows.await.unwrap().len()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn it_joins_the_running_turn() {
        let stack = asked(TurnStatus::Running).await;
        answer(&stack).await;
        assert!(started(&stack).is_empty(), "no second turn beside this one");
        assert_eq!(queued(&stack).await, 1);
        // What the running turn's next step reads.
        assert_eq!(stack.drain("s").await, 1);
        assert_eq!(transcript(&stack), [ANSWER]);
    }

    /// The files are blocks of the message the answer becomes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn its_files_are_blocks_of_the_message() {
        let stack = asked(TurnStatus::Completed).await;
        let file = json!({"type":"file","attachment_id":"a_1","name":"plan.pdf",
            "mime":"application/pdf","size":12});
        let picture = json!({"type":"image","mime":"image/png","data":"aGk="});
        let req = json!({"session_id":"s","question_id":"q","by":{"channel":"chat"},
            "answers":[{"header":"Builds","attachments":[file, picture]}]});
        let answer = crate::ask_store::answer(&stack.deps, serde_json::from_value(req).unwrap());
        Box::pin(answer).await.unwrap();
        let sent = stack.data.lock().unwrap().messages["s"][0]["message"].clone();
        assert_eq!(sent["role"], "user");
        assert_eq!(
            sent["content"],
            json!([{"type":"text","text":"Builds: (attached: plan.pdf, image)"}, file, picture])
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn it_starts_a_turn_when_the_agent_has_finished() {
        let stack = asked(TurnStatus::Completed).await;
        answer(&stack).await;
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(turn(&stack).await.turn_id, started(&stack)[0]);
        assert_eq!(transcript(&stack), [ANSWER]);
        assert_eq!(queued(&stack).await, 0);
    }

    /// Its first delivery fails and is tried again: a stop is about it only
    /// when it came after the answer was given, as for a message.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_late_delivery_keeps_the_time_it_was_given() {
        for stopped_after in [true, false] {
            let stack = asked(TurnStatus::Completed).await;
            let cancels = stack.deps.cancels.clone();
            let stop = || cancels.note_stop("s", cancels.tick(None), None);
            if !stopped_after {
                stop();
            }
            stack.data.lock().unwrap().fail_appends = 1;
            let req = json!({"session_id":"s","question_id":"q","by":{"channel":"chat"},
                "answers":[{"header":"Builds","choice":"Isolate"}]});
            let req = serde_json::from_value(req).unwrap();
            let given = crate::ask_store::answer(&stack.deps, req);
            assert!(Box::pin(given).await.is_err());
            if stopped_after {
                stop();
            }
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
            while transcript(&stack).is_empty() || turn(&stack).await.turn_id == "t-s" {
                assert!(tokio::time::Instant::now() < deadline, "never tried again");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            assert_eq!(turn(&stack).await.abort, stopped_after);
        }
    }

    /// The turn reads its queue for the last time and ends while the answer,
    /// meant for it, is being queued.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn it_starts_one_turn_when_it_arrives_as_the_turn_ends() {
        let stack = asked(TurnStatus::Running).await;
        let ends = |data: &mut Data| {
            let key = (crate::state::TURN_SCOPE.to_string(), "s".to_string());
            data.state.get_mut(&key).unwrap()["status"] = json!("completed");
        };
        // The first write of the answer's delivery is its row in the queue.
        stack.data.lock().unwrap().meanwhile = Some(("state::set", Box::new(ends)));
        answer(&stack).await;
        let was_queued = |(function, data): &(String, Value)| {
            function == "state::set" && data["scope"] == crate::state::QUEUE_SCOPE
        };
        assert!(stack.data.lock().unwrap().calls.iter().any(was_queued));
        assert_eq!(started(&stack).len(), 1);
        assert_eq!(turn(&stack).await.turn_id, started(&stack)[0]);
        // What the new turn's first step reads.
        assert_eq!(stack.drain("s").await, 1);
        assert_eq!(transcript(&stack), [ANSWER], "told once");
        assert_eq!(queued(&stack).await, 0);
    }
}

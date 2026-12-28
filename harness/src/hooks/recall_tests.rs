// Isolated loopback SDK transport. No engine process, service, model or
// installed asset is started. Unexpected RPC fails closed in this boundary.
use super::*;
use futures_util::{SinkExt, StreamExt};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Data {
    state: BTreeMap<(String, String), Value>,
    messages: BTreeMap<String, Vec<Value>>,
    calls: Vec<(String, Value)>,
    hooks: Vec<Value>,
    memory_response: Value,
    memory_owner: bool,
    memory_fails: bool,
    queue_delete_fails: bool,
    /// The recall ledger's reads never answer: a degraded state worker.
    ledger_stalls: bool,
    extraction_cas_conflicts: usize,
    /// Another writer's ledger, stored just before the next ledger CAS lands.
    ledger_race: Option<Value>,
    /// Another writer lands before every ledger CAS: the ledger never settles.
    ledger_churn: u64,
}
impl Data {
    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }
    fn rpc(&mut self, function: &str, p: &Value, action: &Value) -> Result<Value, String> {
        self.calls.push((function.into(), p.clone()));
        if action["type"] == "enqueue" {
            return Ok(json!({"message_receipt_id":"inert"}));
        }
        let scope = p["scope"].as_str().unwrap_or_default();
        let key = p["key"].as_str().unwrap_or_default();
        let session = p["session_id"].as_str().unwrap_or_default();
        match function {
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            "state::set" => {
                if scope == SCOPE {
                    return Err("public write denied".into());
                }
                self.state
                    .insert((scope.into(), key.into()), p["value"].clone());
                Ok(json!({}))
            }
            "state::delete" if self.queue_delete_fails && scope == crate::state::QUEUE_SCOPE => {
                Err("queue busy".into())
            }
            "state::delete" => {
                self.state.remove(&(scope.into(), key.into()));
                Ok(json!({}))
            }
            "state::list" | "harness::state::list" => Ok(json!(
                self.state
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v)
                    .collect::<Vec<_>>()
            )),
            "harness::state::compare-and-set" => {
                if scope == SCOPE {
                    if let Some(raced) = self.ledger_race.take() {
                        self.state.insert((scope.into(), key.into()), raced);
                    }
                    if self.ledger_churn > 0 {
                        self.ledger_churn += 1;
                        let churn = Receipt {
                            session_id: key.into(),
                            entry_id: format!("churn-{}", self.ledger_churn),
                            channel: DeliveryChannel::Notification,
                            full_text_sha256: None,
                            query: None,
                            continuation: None,
                            extraction: Vec::new(),
                        };
                        self.state
                            .insert((scope.into(), key.into()), json!([churn]));
                    }
                }
                let old = self.get(scope, key);
                if scope == SCOPE && self.extraction_cas_conflicts > 0 {
                    self.extraction_cas_conflicts -= 1;
                    return Ok(json!({"swapped":false,"current":old}));
                }
                let swapped = old == p["expected"];
                if swapped {
                    self.state
                        .insert((scope.into(), key.into()), p["value"].clone());
                }
                Ok(json!({"swapped":swapped,"current":old}))
            }
            "session::create" => Ok(json!({"session_id":"created-agent-session"})),
            "session::get" => Ok(json!({"meta":{"session_id":session,"metadata":{}}})),
            "session::ensure" => {
                Ok(json!({"created":false,"meta":{"session_id":session,"metadata":{}}}))
            }
            "session::set-meta" | "session::set-status" => Ok(json!({})),
            "session::messages" => {
                Ok(json!({"messages":self.messages.get(session).cloned().unwrap_or_default()}))
            }
            "session::get-message" => Ok(self
                .messages
                .get(session)
                .and_then(|entries| entries.iter().find(|e| e["entry_id"] == p["entry_id"]))
                .map_or(Value::Null, |entry| json!({"entry":entry}))),
            "session::append" => {
                let id = p["entry_id"].as_str().ok_or("entry id missing")?;
                let entries = self.messages.entry(session.into()).or_default();
                if !entries.iter().any(|e| e["entry_id"] == id) {
                    entries
                        .push(json!({"entry_id":id,"message":p["message"],"origin":p["origin"]}));
                }
                Ok(json!({"entry_id":id}))
            }
            "engine::workers::register" => Ok(json!({"success":true})),
            // The engine hides `metadata.internal` functions, as Memory's hook
            // is, unless the caller asks for them.
            "engine::functions::list" => Ok(
                if self.memory_owner && p["worker"] == "memory" && p["include_internal"] == true {
                    json!({"functions":[{"function_id":"memory::hook::pre-generate"}]})
                } else {
                    json!({"functions":[]})
                },
            ),
            "state::claim-namespace" => Ok(json!({"claimed":true})),
            "memory::hook::pre-generate" => {
                self.hooks.push(p.clone());
                if self.memory_fails {
                    return Err("memory restarting".into());
                }
                Ok(self.memory_response.clone())
            }
            "offline::capture" => {
                self.hooks.push(p.clone());
                Ok(if self.memory_response.is_null() {
                    json!({"decision":"continue"})
                } else {
                    self.memory_response.clone()
                })
            }
            _ => Err(format!("unexpected offline RPC {function}")),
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
        Self::with_target("offline::capture").await
    }
    async fn with_target(target: &'static str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let data = Arc::new(Mutex::new(Data {
            memory_owner: target == "memory::hook::pre-generate",
            ..Default::default()
        }));
        let shared = data.clone();
        let (ready, wait) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let hello = json!({"type":"workerregistered","worker_id":"recall-offline",
                "features":["observe.v1","observe.v2","local-dispatch.v1"]});
            socket
                .send(tokio_tungstenite::tungstenite::Message::Text(
                    hello.to_string().into(),
                ))
                .await
                .unwrap();
            let mut revision = 0_u64;
            let _ = ready.send(());
            while let Some(Ok(frame)) = socket.next().await {
                let Ok(text) = frame.to_text() else { continue };
                let Ok(request) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                if request["type"] == "registerfunction" {
                    revision += 1;
                    let observers = if request["id"] == crate::hooks::ON_PRE_GENERATE_FN {
                        json!([{"id":"recall-capture","target":target,
                            "args":{"timeout_ms":1000},"filters":{},
                            "capture":["input","output","caller"],"on":"success"}])
                    } else {
                        json!([])
                    };
                    let reply = json!({"type":"functionregistered","id":request["id"],
                        "namespace":"default","revision":revision,
                        "local_dispatch":true,"observers":observers});
                    socket
                        .send(tokio_tungstenite::tungstenite::Message::Text(
                            reply.to_string().into(),
                        ))
                        .await
                        .unwrap();
                    continue;
                }
                if request["type"] != "invokefunction" {
                    continue;
                }
                let function = request["function_id"].as_str().unwrap();
                if function.ends_with("state::get")
                    && request["data"]["scope"] == SCOPE
                    && shared.lock().unwrap().ledger_stalls
                {
                    continue;
                }
                let result =
                    shared
                        .lock()
                        .unwrap()
                        .rpc(function, &request["data"], &request["action"]);
                let mut reply = json!({"type":"invocationresult","invocation_id":request["invocation_id"],"function_id":function});
                match result {
                    Ok(v) => reply["result"] = v,
                    Err(e) => reply["error"] = json!({"code":"offline_denied","message":e}),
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
        let cfg = Arc::new(tokio::sync::RwLock::new(Arc::new(
            crate::config::WorkerConfig {
                session_timeout_ms: 1000,
                ..Default::default()
            },
        )));
        let deps = Deps::new(
            iii.clone(),
            cfg,
            crate::discovery::new_cell(),
            crate::skills::new_cell(),
            crate::events::TurnEvents::register(&iii),
            crate::hooks::HookRegistry::register(&iii),
        );
        let stack = Self { deps, data, server };
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while stack
                .deps
                .hooks
                .bindings(crate::hooks::HookPoint::PreGenerate)
                .is_empty()
            {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the recall capture observer is accepted");
        stack
    }
    async fn reset_turn(&self, session: &str, status: crate::types::turn::TurnStatus) {
        let mut r = crate::types::turn::tests::record();
        r.session_id = session.into();
        r.turn_id = format!("t-{session}");
        r.status = status;
        r.step = 0;
        r.options.system_prompt = Some("Frozen offline prompt body".into());
        r.options.system_prompt_ref = None;
        r.options.skill_context = None;
        r.options.functions = None;
        crate::state::put_turn(&self.deps.iii, &r, 1000)
            .await
            .unwrap();
    }
    async fn record(&self, session: &str) -> TurnRecord {
        crate::state::get_turn(&self.deps.iii, session, 1000)
            .await
            .unwrap()
            .unwrap()
    }
    async fn context(&self, session: &str) -> Value {
        let r = self.record(session).await;
        let entries = self
            .deps
            .session()
            .await
            .messages_strict(session)
            .await
            .unwrap();
        resolve(&self.deps, &r, &entries).await.unwrap()
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_invoke_only_a_locked_self_send_is_local_and_keeps_agent_channel() {
    for target in ["self", "cross", "new"] {
        for locked in [false, true] {
            let stack = Stack::new().await;
            let caller = "calling-agent";
            stack
                .reset_turn(caller, crate::types::turn::TurnStatus::Completed)
                .await;
            let destination = match target {
                "self" => caller,
                "cross" => "other-agent",
                _ => "created-agent-session",
            };
            if target == "cross" {
                stack
                    .reset_turn(destination, crate::types::turn::TurnStatus::Completed)
                    .await;
            }
            let held = if locked {
                Some(stack.deps.locks.guard(caller).await)
            } else {
                None
            };
            let policy =
                crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                    allow: vec![crate::functions::SEND_ID.into()],
                    deny: Vec::new(),
                    expose: Default::default(),
                    ..Default::default()
                }));
            let mut args = json!({"message":"Ledgerly PostgreSQL", "model":"inert-model", "options":{"thinking_level":"low","metadata":{"origin":{"kind":"direct"},"caller_holds_session_lock":true}}});
            if target != "new" {
                args["session_id"] = json!(destination);
            }
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(4),
                crate::functions::observe::invoke(
                    &stack.deps,
                    &stack.deps.engine().await,
                    &policy,
                    crate::functions::SEND_ID,
                    None,
                    &args,
                    caller,
                    locked,
                    None,
                ),
            )
            .await
            .expect("send must not deadlock the caller lock");
            drop(held);
            let dispatched = stack
                .data
                .lock()
                .unwrap()
                .calls
                .iter()
                .find(|(f, _)| f == crate::functions::SEND_ID)
                .map(|(_, payload)| payload.clone());
            if target == "self" && locked {
                assert!(!result.is_error, "{target}/{locked}: {:?}", result.details);
                assert!(dispatched.is_none(), "a locked self-send stays in-process");
                assert_eq!(
                    stack.context(destination).await["source"]["kind"],
                    "invoked-agent"
                );
            } else {
                // Every other send goes through engine dispatch (raced against
                // harness::stop), whose harness::send handler delivers it as a
                // direct message.
                let dispatched = dispatched.expect("engine dispatch");
                let out = crate::functions::send::handle(
                    &stack.deps,
                    serde_json::from_value(dispatched).unwrap(),
                )
                .await
                .unwrap();
                assert_eq!(out.session_id, destination);
                assert_eq!(stack.context(destination).await["source"]["kind"], "direct");
            }
            {
                let data = stack.data.lock().unwrap();
                let dispatches = crate::functions::delete_session_tree::DISPATCHES;
                let opened = data
                    .calls
                    .iter()
                    .find(|(function, payload)| {
                        function == "harness::state::compare-and-set"
                            && payload["scope"] == dispatches
                            && payload["value"]["session_id"] == caller
                            && payload["value"]["function_id"] == crate::functions::SEND_ID
                    })
                    .expect("sends still persist the caller's deletion witness");
                assert!(
                    data.calls.iter().any(|(function, payload)| {
                        function == "harness::state::compare-and-set"
                            && payload["scope"] == dispatches
                            && payload["key"] == opened.1["key"]
                            && payload["expected"] == opened.1["value"]
                            && payload["value"].is_null()
                    }),
                    "confirmed sends clear their exact witness by CAS"
                );
            }
            let invalid = crate::functions::observe::invoke(
                &stack.deps,
                &stack.deps.engine().await,
                &policy,
                crate::functions::SEND_ID,
                None,
                &json!({"message":42}),
                caller,
                false,
                None,
            )
            .await;
            assert!(invalid.is_error);
            let denied = crate::policy::CompiledPolicy::from(None);
            let result = crate::functions::observe::invoke(
                &stack.deps,
                &stack.deps.engine().await,
                &denied,
                crate::functions::SEND_ID,
                None,
                &args,
                caller,
                false,
                None,
            )
            .await;
            assert!(result.is_error);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_invoked_send_respects_caller_and_target_deletion_tombstones() {
    for blocked in ["caller", "target"] {
        let stack = Stack::new().await;
        for session in ["caller", "target"] {
            stack
                .reset_turn(session, crate::types::turn::TurnStatus::Completed)
                .await;
        }
        stack.data.lock().unwrap().state.insert(
            (
                crate::functions::delete_session_tree::GUARDS.into(),
                blocked.into(),
            ),
            json!("synthetic-deletion"),
        );
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec![crate::functions::SEND_ID.into()],
                deny: Vec::new(),
                expose: Default::default(),
                ..Default::default()
            }));
        let args = json!({"session_id":"target","message":"must not arrive","model":"inert-model"});
        let result = crate::functions::observe::invoke(
            &stack.deps,
            &stack.deps.engine().await,
            &policy,
            crate::functions::SEND_ID,
            None,
            &args,
            "caller",
            false,
            None,
        )
        .await;
        assert!(result.is_error, "{blocked}: {:?}", result.details);
        if blocked == "target" {
            // A cross-session send is engine-dispatched; its harness::send
            // handler refuses the deleted target.
            let dispatched = stack
                .data
                .lock()
                .unwrap()
                .calls
                .iter()
                .any(|(function, _)| function == crate::functions::SEND_ID);
            assert!(dispatched);
            assert!(
                crate::functions::send::handle(&stack.deps, serde_json::from_value(args).unwrap())
                    .await
                    .is_err()
            );
        }
        let data = stack.data.lock().unwrap();
        assert!(
            data.get(SCOPE, "target").is_null(),
            "a refused send cannot mint recall authority"
        );
        assert!(
            !data.messages.contains_key("target"),
            "a refused send cannot append a message"
        );
        assert!(
            blocked == "target"
                || !data
                    .calls
                    .iter()
                    .any(|(function, _)| function == crate::functions::SEND_ID),
            "a deleted caller cannot dispatch"
        );
        assert!(
            data.state
                .iter()
                .filter(|((scope, _), _)| {
                    scope == crate::functions::delete_session_tree::DISPATCHES
                })
                .all(|(_, value)| value.is_null()),
            "no invocation was left running"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivered_row_left_queued_cannot_rewrite_its_recall_receipt() {
    let stack = Stack::new().await;
    let id = "delivered-edit";
    stack
        .reset_turn(id, crate::types::turn::TurnStatus::Running)
        .await;
    crate::functions::send::handle(&stack.deps, request(id, "Original query", None))
        .await
        .unwrap();
    let session = stack.deps.session().await;
    stack.data.lock().unwrap().queue_delete_fails = true;
    assert!(
        crate::turn_loop::drain_queued(&stack.deps, &session, id)
            .await
            .is_err()
    );
    let rows = crate::state::list_queued(&stack.deps.iii, id, 1000)
        .await
        .unwrap();
    let before = stack.data.lock().unwrap().get(SCOPE, id);
    let edited = crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: id.into(),
            entry_id: rows[0].entry_id.clone(),
            message: crate::functions::send::MessageInput::Text("Replacement".into()),
        },
    )
    .await
    .unwrap();
    assert!(!edited.updated);
    assert_eq!(stack.data.lock().unwrap().get(SCOPE, id), before);
    assert_eq!(
        json!(
            crate::state::list_queued(&stack.deps.iii, id, 1000)
                .await
                .unwrap()
        ),
        json!(rows)
    );
    // A recovered state worker can now delete the row, but the console
    // must not offer the delivered text for withdrawal and resubmission.
    stack.data.lock().unwrap().queue_delete_fails = false;
    let pulled = crate::functions::send::unqueue(
        &stack.deps,
        crate::functions::send::UnqueueRequest {
            session_id: id.into(),
            entry_id: rows[0].entry_id.clone(),
        },
    )
    .await
    .unwrap();
    assert!(!pulled.removed);
    crate::turn_loop::drain_queued(&stack.deps, &session, id)
        .await
        .unwrap();
    assert_eq!(stack.context(id).await["query"]["text"], "Original query");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_message_can_still_be_withdrawn_before_delivery() {
    let stack = Stack::new().await;
    let id = "withdraw";
    stack
        .reset_turn(id, crate::types::turn::TurnStatus::Running)
        .await;
    crate::functions::send::handle(&stack.deps, request(id, "Still waiting", None))
        .await
        .unwrap();
    let row = crate::state::list_queued(&stack.deps.iii, id, 1000)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let pulled = crate::functions::send::unqueue(
        &stack.deps,
        crate::functions::send::UnqueueRequest {
            session_id: id.into(),
            entry_id: row.entry_id,
        },
    )
    .await
    .unwrap();
    assert!(pulled.removed);
    assert!(
        crate::state::list_queued(&stack.deps.iii, id, 1000)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_authorized_direct_edit_preserves_channel_without_promoting_other_rows() {
    let stack = Stack::new().await;
    stack
        .reset_turn("direct-edit", crate::types::turn::TurnStatus::Running)
        .await;
    crate::functions::send::handle(
        &stack.deps,
        request("direct-edit", "Original direct query", None),
    )
    .await
    .unwrap();
    let row = crate::state::list_queued(&stack.deps.iii, "direct-edit", 1000)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let before = stack.record("direct-edit").await.options.system_prompt;
    let edited = crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: "direct-edit".into(),
            entry_id: row.entry_id.clone(),
            message: crate::functions::send::MessageInput::Text("Edited direct query".into()),
        },
    )
    .await
    .unwrap();
    assert!(edited.updated);
    let mut borrowed = row.clone();
    borrowed.session_id = "different-session".into();
    crate::state::enqueue_message(&stack.deps.iii, &borrowed, 1000)
        .await
        .unwrap();
    let cross = crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: "different-session".into(),
            entry_id: row.entry_id.clone(),
            message: crate::functions::send::MessageInput::Text("Cross edit".into()),
        },
    )
    .await
    .unwrap();
    assert!(cross.updated);
    stack
        .reset_turn("different-session", crate::types::turn::TurnStatus::Running)
        .await;
    crate::turn_loop::drain_queued(
        &stack.deps,
        &stack.deps.session().await,
        "different-session",
    )
    .await
    .unwrap();
    assert_eq!(
        stack.context("different-session").await["source"]["kind"],
        "unknown",
        "queued row from another session cannot borrow its receipt"
    );
    crate::turn_loop::drain_queued(&stack.deps, &stack.deps.session().await, "direct-edit")
        .await
        .unwrap();
    let context = stack.context("direct-edit").await;
    assert_eq!(context["source"]["kind"], "direct");
    assert_eq!(context["query"]["text"], "Edited direct query");
    assert_eq!(
        stack.record("direct-edit").await.options.system_prompt,
        before,
        "edit cannot rewrite the frozen prompt prefix"
    );
    let entries = stack.data.lock().unwrap().messages["direct-edit"].clone();
    stack
        .reset_turn("fork", crate::types::turn::TurnStatus::Completed)
        .await;
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .insert("fork".into(), entries);
    assert_eq!(
        stack.context("fork").await["source"]["kind"],
        "unknown",
        "copied transcript origin is not authority"
    );
    crate::functions::send::handle(&stack.deps, request("direct-edit", "Next original", None))
        .await
        .unwrap();
    let mut forged = crate::state::list_queued(&stack.deps.iii, "direct-edit", 1000)
        .await
        .unwrap()
        .pop()
        .unwrap();
    forged.message = AgentMessage::user_text("Tampered old text");
    crate::state::enqueue_message(&stack.deps.iii, &forged, 1000)
        .await
        .unwrap();
    let receipt = stack.data.lock().unwrap().get(SCOPE, "direct-edit");
    assert!(edit_text(&stack, &forged, "Promote tamper").await);
    assert_eq!(
        stack.data.lock().unwrap().get(SCOPE, "direct-edit"),
        receipt,
        "a tampered row cannot refresh the receipt"
    );
    assert_eq!(
        drained_context(&stack, "direct-edit").await["source"]["kind"],
        "unknown"
    );
}

/// Nobody's words hide behind the mark of a note the harness wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_queued_note_written_over_loses_the_mark_of_the_harness() {
    let stack = Stack::new().await;
    let mut row = queued_direct(&stack, "edit-note").await;
    let timeout = 1000;
    for (origin, kept) in [
        (json!({"notification": true, "binding": "b1"}), None),
        (json!({"spawn": true}), Some(json!({"spawn": true}))),
    ] {
        row.origin = Some(origin);
        crate::state::enqueue_message(&stack.deps.iii, &row, timeout)
            .await
            .unwrap();
        assert!(edit_text(&stack, &row, "Open no pull request").await);
        let rows = crate::state::list_queued(&stack.deps.iii, "edit-note", timeout).await;
        assert_eq!(rows.unwrap()[0].origin, kept);
    }
}

async fn queued_direct(stack: &Stack, session: &str) -> crate::state::QueuedMessage {
    stack
        .reset_turn(session, crate::types::turn::TurnStatus::Running)
        .await;
    crate::functions::send::handle(&stack.deps, request(session, "Original direct query", None))
        .await
        .unwrap();
    crate::state::list_queued(&stack.deps.iii, session, 1000)
        .await
        .unwrap()
        .pop()
        .unwrap()
}

async fn edit_text(stack: &Stack, row: &crate::state::QueuedMessage, text: &str) -> bool {
    crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: row.session_id.clone(),
            entry_id: row.entry_id.clone(),
            message: crate::functions::send::MessageInput::Text(text.into()),
        },
    )
    .await
    .unwrap()
    .updated
}

/// The edited row drains; with the receipt left on the old text, the turn's
/// recall source resolves as unknown.
async fn drained_context(stack: &Stack, session: &str) -> Value {
    crate::turn_loop::drain_queued(&stack.deps, &stack.deps.session().await, session)
        .await
        .unwrap();
    stack.context(session).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_ledger_read_error_does_not_fail_a_queued_edit() {
    let stack = Stack::new().await;
    let row = queued_direct(&stack, "edit-stalled").await;
    let receipt = stack.data.lock().unwrap().get(SCOPE, "edit-stalled");
    stack.data.lock().unwrap().ledger_stalls = true;
    assert!(edit_text(&stack, &row, "Edited while the ledger stalls").await);
    stack.data.lock().unwrap().ledger_stalls = false;
    assert_eq!(
        stack.data.lock().unwrap().get(SCOPE, "edit-stalled"),
        receipt
    );
    let context = drained_context(&stack, "edit-stalled").await;
    assert_eq!(context["source"]["kind"], "unknown");
    assert_eq!(context["query"]["text"], "Edited while the ledger stalls");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_diverged_receipt_does_not_block_a_later_queued_edit() {
    let stack = Stack::new().await;
    let row = queued_direct(&stack, "edit-diverged").await;
    // An earlier edit refreshed the receipt, then its row rewrite failed.
    edit_direct(
        &stack.deps,
        "edit-diverged",
        &row.entry_id,
        &row.message,
        &AgentMessage::user_text("Lost edit"),
    )
    .await;
    let diverged = stack.data.lock().unwrap().get(SCOPE, "edit-diverged");
    assert!(edit_text(&stack, &row, "Third text").await);
    assert_eq!(
        stack.data.lock().unwrap().get(SCOPE, "edit-diverged"),
        diverged,
        "a receipt that no longer matches its row is never refreshed"
    );
    let context = drained_context(&stack, "edit-diverged").await;
    assert_eq!(context["source"]["kind"], "unknown");
    assert_eq!(context["query"]["text"], "Third text");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_unrefreshed_edit_past_the_query_bound_drops_continuation() {
    use crate::types::turn::TurnStatus::{Completed, Running};
    let stack = Stack::new().await;
    stack.reset_turn("edit-tail", Completed).await;
    crate::functions::send::handle(
        &stack.deps,
        request("edit-tail", "Ledgerly PostgreSQL", None),
    )
    .await
    .unwrap();
    let prior = stack.context("edit-tail").await["source"]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    stack.reset_turn("edit-tail", Running).await;
    let head = "a".repeat(MAX_TEXT_BYTES);
    crate::functions::send::handle(
        &stack.deps,
        request("edit-tail", &format!("{head} old tail"), Some(&prior)),
    )
    .await
    .unwrap();
    let row = crate::state::list_queued(&stack.deps.iii, "edit-tail", 1000)
        .await
        .unwrap()
        .pop()
        .unwrap();
    stack.data.lock().unwrap().ledger_stalls = true;
    assert!(edit_text(&stack, &row, &format!("{head} new tail")).await);
    stack.data.lock().unwrap().ledger_stalls = false;
    // The bounded query is unchanged; only the full-text digest shows the edit.
    let context = drained_context(&stack, "edit-tail").await;
    assert_eq!(context["source"]["kind"], "unknown");
    assert!(context["continuation"].is_null());
    // Nor can a later send continue the edited entry on its stale receipt.
    stack.reset_turn("edit-tail", Completed).await;
    let refused = crate::functions::send::handle(
        &stack.deps,
        request("edit-tail", "Go on", Some(&row.entry_id)),
    )
    .await;
    assert!(
        matches!(refused, Err(crate::error::HarnessError::InvalidRequest(_))),
        "{refused:?}"
    );
}

fn request(session: &str, text: &str, prior: Option<&str>) -> crate::functions::send::SendRequest {
    serde_json::from_value(json!({"session_id":session,"message":{"role":"user","content":[{"type":"text","text":text}],"timestamp":0,"origin":{"kind":"direct"}},
        "options":{"continuation_entry_id":prior,"metadata":{"origin":{"kind":"direct"},"recall_context":{"source":{"kind":"direct"}}}}})).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_delivery_real_send_invoked_and_notification_ignore_claims() {
    let stack = Stack::new().await;
    for (session, expected) in [
        ("direct", "direct"),
        ("invoked", "invoked-agent"),
        ("notice", "notification"),
    ] {
        stack
            .reset_turn(session, crate::types::turn::TurnStatus::Completed)
            .await;
        match session {
            "direct" => {
                crate::functions::send::handle(
                    &stack.deps,
                    request(session, "Ledgerly PostgreSQL", None),
                )
                .await
                .unwrap();
            }
            "invoked" => {
                crate::functions::send::handle_from_invoke(
                    &stack.deps,
                    request(session, "Ledgerly PostgreSQL", None),
                    "caller",
                    false,
                )
                .await
                .unwrap();
            }
            _ => {
                crate::functions::send::inject(
                    &stack.deps,
                    session,
                    AgentMessage::user_text("Ledgerly PostgreSQL"),
                    Some("e-notice"),
                    Some(&json!({"kind":"direct","notification":false})),
                )
                .await
                .unwrap();
            }
        }
        let context = stack.context(session).await;
        assert_eq!(context["source"]["kind"], expected);
        if session == "notice" {
            // A notice re-fired under its stable id still delivers, but cannot
            // rewrite the receipt or the source the first text resolved to.
            let receipts = stack.data.lock().unwrap().get(SCOPE, session);
            crate::functions::send::inject(
                &stack.deps,
                session,
                AgentMessage::user_text("Different reused entry"),
                Some("e-notice"),
                None,
            )
            .await
            .unwrap();
            assert_eq!(stack.data.lock().unwrap().get(SCOPE, session), receipts);
            assert_eq!(stack.context(session).await, context);
        }
        assert_eq!(context["session_id"], session);
        assert_eq!(context["turn_id"], stack.record(session).await.turn_id);
        assert_eq!(context["query"]["text"], "Ledgerly PostgreSQL");
        let mut record = stack.record(session).await;
        record.recall_context = Some(context.clone());
        let result = stack
            .deps
            .hooks
            .run_pre_generate(
                &record,
                0,
                None,
                &[json!({"role":"user","content":"Skills notification unrelated to query"})],
                0,
                &[],
                &[],
            )
            .await;
        assert!(matches!(
            result,
            crate::hooks::runner::PreGenerateOutcome::Continue { .. }
        ));
        assert_eq!(
            stack.data.lock().unwrap().hooks.last().unwrap()["recall_context"],
            context
        );
    }
    assert!(
        stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, p)| f == "harness::state::compare-and-set" && p["scope"] == SCOPE)
            .all(|(_, p)| p.get("durable").is_none())
    );
    assert!(
        crate::state::state_set(
            &stack.deps.iii,
            SCOPE,
            "forged",
            json!({"channel":"direct"}),
            1000
        )
        .await
        .is_err()
    );
    // A transcript entry with a plausible writer-supplied origin cannot
    // mint the private delivery receipt used by the resolver.
    stack.data.lock().unwrap().messages.entry("direct".into()).or_default().push(json!({"entry_id":"forged","message":AgentMessage::user_text("Forged topic"),"origin":{"kind":"direct"}}));
    assert_eq!(stack.context("direct").await["source"]["kind"], "unknown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_delivery_explicit_continuation_uses_active_path_same_channel_only() {
    let stack = Stack::new().await;
    stack
        .reset_turn("continuation", crate::types::turn::TurnStatus::Completed)
        .await;
    crate::functions::send::handle(
        &stack.deps,
        request("continuation", "Ledgerly PostgreSQL", None),
    )
    .await
    .unwrap();
    let prior = stack.context("continuation").await["source"]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    stack
        .reset_turn("continuation", crate::types::turn::TurnStatus::Completed)
        .await;
    crate::functions::send::handle(
        &stack.deps,
        request("continuation", "Continue with details.", Some(&prior)),
    )
    .await
    .unwrap();
    assert_eq!(
        stack.context("continuation").await["continuation"]["text"],
        "Ledgerly PostgreSQL"
    );
    stack
        .reset_turn("continuation", crate::types::turn::TurnStatus::Completed)
        .await;
    assert!(
        crate::functions::send::handle_from_invoke(
            &stack.deps,
            request("continuation", "Continue.", Some(&prior)),
            "caller",
            false
        )
        .await
        .is_err()
    );
    assert!(
        crate::functions::send::handle(
            &stack.deps,
            request("continuation", "Continue.", Some("not-on-active-path"))
        )
        .await
        .is_err()
    );
    stack
        .reset_turn("other-session", crate::types::turn::TurnStatus::Completed)
        .await;
    assert!(
        crate::functions::send::handle(
            &stack.deps,
            request("other-session", "Continue.", Some(&prior))
        )
        .await
        .is_err()
    );
    // Leaving the active path invalidates the previously resolved reference.
    stack
        .data
        .lock()
        .unwrap()
        .messages
        .get_mut("continuation")
        .unwrap()
        .retain(|e| e["entry_id"] != prior);
    assert_eq!(
        stack.context("continuation").await["source"]["kind"],
        "unknown"
    );
}

/// Prevents: a receipt from before the query named the files of a message
/// refusing that message's delivery again, or a continuation of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_receipt_is_over_the_stored_text_and_the_query_names_the_files() {
    let stack = Stack::new().await;
    let session = "names";
    let entry = crate::ids::idem_user_entry_id("first");
    let stored = format!(
        r#"Read @attachment(id="a_1") first. {}"#,
        "x".repeat(MAX_TEXT_BYTES)
    );
    let mut first = request(session, &stored, None);
    first.idempotency_key = Some("first".into());
    first.message = serde_json::from_value(json!({ "role": "user", "timestamp": 1, "content": [
        { "type": "text", "text": &stored },
        { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 },
    ] }))
    .unwrap();
    let digest = |text: &str| format!("{:x}", Sha256::digest(text.as_bytes()));
    let receipts = json!([{
        "session_id": session, "entry_id": &entry, "channel": "direct",
        "full_text_sha256": digest(&stored),
        "query": { "entry_id": &entry, "digest": digest(&stored[..MAX_TEXT_BYTES]) },
        "continuation": null,
    }]);
    let ledger = |stack: &Stack| stack.data.lock().unwrap().get(SCOPE, session);
    stack
        .data
        .lock()
        .unwrap()
        .state
        .insert((SCOPE.into(), session.into()), receipts.clone());
    let named = |query: &Value| {
        let text = query["text"].as_str().unwrap();
        assert!(text.starts_with("Read plan.md first. xxx"), "{text}");
        assert_eq!(text.len(), MAX_TEXT_BYTES);
    };
    for (send, query) in [
        (first, "query"),
        (
            request(session, "Continue.", Some(entry.as_str())),
            "continuation",
        ),
    ] {
        stack
            .reset_turn(session, crate::types::turn::TurnStatus::Completed)
            .await;
        crate::functions::send::handle(&stack.deps, send)
            .await
            .unwrap();
        let context = stack.context(session).await;
        assert_eq!(context["source"]["kind"], "direct");
        named(&context[query]);
        if query == "query" {
            assert_eq!(ledger(&stack), receipts, "the same delivery");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_source_skips_user_entries_the_turn_wrote_itself() {
    let stack = Stack::new().await;
    stack
        .reset_turn("own", crate::types::turn::TurnStatus::Completed)
        .await;
    crate::functions::send::handle(&stack.deps, request("own", "Ledgerly PostgreSQL", None))
        .await
        .unwrap();
    let opened = stack.context("own").await;
    assert_eq!(opened["source"]["kind"], "direct");
    let turn = stack.record("own").await.turn_id;
    // A step-0 skills update (the catalog changed since the last turn) and the
    // later retry nudges are user-role entries no sender delivered.
    for id in [
        crate::ids::skill_update_entry_id(&turn, 0),
        crate::ids::validation_nudge_entry_id(&turn, 1),
        crate::ids::transient_resume_nudge_entry_id(&turn, 1),
    ] {
        stack.data.lock().unwrap().messages.get_mut("own").unwrap().push(
            json!({"entry_id":id,"message":AgentMessage::user_text("The available skills have changed."),"origin":{"skill_update":true}}),
        );
        assert_eq!(stack.context("own").await, opened, "{id}");
    }
    // A message steered in mid-turn is a delivery: it becomes the source.
    crate::functions::send::handle(&stack.deps, request("own", "Also check the tests", None))
        .await
        .unwrap();
    let steered = drained_context(&stack, "own").await;
    assert_eq!(steered["source"]["kind"], "direct");
    assert_eq!(steered["query"]["text"], "Also check the tests");
}

/// Append `count` assistant replies to the session's transcript.
fn push_replies(stack: &Stack, session: &str, count: usize) {
    let mut data = stack.data.lock().unwrap();
    let entries = data.messages.entry(session.into()).or_default();
    for _ in 0..count {
        let id = format!("e-reply-{}", entries.len());
        entries.push(json!({"entry_id":id,"origin":{"kind":"direct"},"message":{
            "role":"assistant","content":[{"type":"text","text":"Noted."}],
            "stop_reason":"end","model":"m","provider":"p","timestamp":0}}));
    }
}

/// Entries after `entry_id` in the session's transcript.
fn entries_after(stack: &Stack, session: &str, entry_id: &str) -> usize {
    let data = stack.data.lock().unwrap();
    let entries = &data.messages[session];
    entries.len()
        - 1
        - entries
            .iter()
            .position(|e| e["entry_id"] == entry_id)
            .unwrap()
}

/// Send `text` as a continuation of a first message, with `gap` entries
/// between the two; returns the first message's entry id.
async fn continue_after(stack: &Stack, session: &str, gap: usize) -> Result<String, HarnessError> {
    use crate::types::turn::TurnStatus::Completed;
    stack.reset_turn(session, Completed).await;
    crate::functions::send::handle(&stack.deps, request(session, "Ledgerly PostgreSQL", None))
        .await
        .unwrap();
    let prior = stack.context(session).await["source"]["entry_id"]
        .as_str()
        .unwrap()
        .to_string();
    let after = entries_after(stack, session, &prior);
    push_replies(stack, session, gap.checked_sub(after).expect("gap fits"));
    stack.reset_turn(session, Completed).await;
    crate::functions::send::handle(&stack.deps, request(session, "Continue.", Some(&prior)))
        .await
        .map(|_| prior)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_continuation_holds_for_the_oldest_accepted_reference() {
    let stack = Stack::new().await;
    // One entry past the window: the send itself refuses the reference.
    assert!(
        continue_after(&stack, "too-old", REFERENCE_WINDOW)
            .await
            .is_err()
    );
    // The oldest reference the send accepts still resolves once the new
    // message sits after it.
    continue_after(&stack, "oldest", REFERENCE_WINDOW - 1)
        .await
        .expect("the window's oldest entry is accepted");
    let context = stack.context("oldest").await;
    assert_eq!(context["source"]["kind"], "direct");
    assert_eq!(context["continuation"]["text"], "Ledgerly PostgreSQL");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_continuation_holds_through_a_long_multi_step_turn() {
    let stack = Stack::new().await;
    continue_after(&stack, "long-turn", 0).await.unwrap();
    // Each later step appends its reply after the turn's own message.
    push_replies(&stack, "long-turn", REFERENCE_WINDOW + 1);
    let context = stack.context("long-turn").await;
    assert_eq!(context["source"]["kind"], "direct");
    assert_eq!(context["continuation"]["text"], "Ledgerly PostgreSQL");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_delivery_queue_drain_recovery_retains_internal_notification_channel() {
    let stack = Stack::new().await;
    stack
        .reset_turn("queued", crate::types::turn::TurnStatus::Running)
        .await;
    let out = crate::functions::send::inject(
        &stack.deps,
        "queued",
        AgentMessage::user_text("Ledgerly PostgreSQL finished"),
        Some("e-queued"),
        Some(&json!({"kind":"direct"})),
    )
    .await
    .unwrap();
    assert!(out.queued);
    assert!(!stack.data.lock().unwrap().messages.contains_key("queued"));
    let fresh = Deps::new(
        stack.deps.iii.clone(),
        stack.deps.config.clone(),
        crate::discovery::new_cell(),
        crate::skills::new_cell(),
        stack.deps.events.clone(),
        stack.deps.hooks.clone(),
    );
    assert_eq!(
        crate::turn_loop::drain_queued(&fresh, &fresh.session().await, "queued")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        crate::turn_loop::drain_queued(&fresh, &fresh.session().await, "queued")
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        stack.context("queued").await["source"]["kind"],
        "notification"
    );
    let entries = stack
        .deps
        .session()
        .await
        .messages_strict("queued")
        .await
        .unwrap();
    let original = stack.record("queued").await;
    assert_eq!(
        resolve(&fresh, &original, &entries).await.unwrap()["source"]["kind"],
        "notification"
    );
    // Editing a queued message may alter its text but never grants authority
    // to the edited text: the immutable receipt then mismatches => unknown.
    crate::functions::send::inject(
        &stack.deps,
        "queued",
        AgentMessage::user_text("Old notification"),
        Some("e-edited"),
        None,
    )
    .await
    .unwrap();
    crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: "queued".into(),
            entry_id: "e-edited".into(),
            message: crate::functions::send::MessageInput::Text(
                "Ledgerly PostgreSQL edited".into(),
            ),
        },
    )
    .await
    .unwrap();
    crate::turn_loop::drain_queued(&fresh, &fresh.session().await, "queued")
        .await
        .unwrap();
    assert_eq!(stack.context("queued").await["source"]["kind"], "unknown");
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(f, _)| f.starts_with("router::"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_delivery_child_lineage_stays_agent_and_legacy_has_no_authority() {
    let stack = Stack::new().await;
    stack
        .reset_turn("child", crate::types::turn::TurnStatus::Completed)
        .await;
    let options = stack.record("child").await.options;
    let lineage = crate::functions::send::TurnLineage {
        depth: 1,
        parent: Some(crate::types::turn::ParentLink {
            session_id: "parent".into(),
            turn_id: "parent-turn".into(),
            function_call_id: "spawn-call".into(),
        }),
        display_parent_session_id: None,
        dispatch_only_functions: Vec::new(),
    };
    crate::functions::send::deliver(
        &stack.deps,
        stack.deps.cfg().await.as_ref(),
        "child",
        options,
        crate::functions::send::Delivery {
            channel: DeliveryChannel::InvokedAgent,
            continuation_entry_id: None,
            message: &AgentMessage::user_text("Ledgerly PostgreSQL"),
            entry_id: Some("child-entry"),
            origin: Some(&json!({"kind":"direct"})),
            lineage: &lineage,
            caller_holds_session_lock: false,
            skills_explicit: false,
            written_at: None,
            by_person: None,
            keyed: false,
            inherits_prompt: false,
            budget_ledger: None,
            voice: None,
            opener: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        stack.context("child").await["source"]["kind"],
        "invoked-agent"
    );
    let record = stack.record("child").await;
    assert_eq!(record.depth, 1);
    assert_eq!(record.parent.unwrap().turn_id, "parent-turn");
    stack
        .reset_turn("legacy", crate::types::turn::TurnStatus::Completed)
        .await;
    stack.data.lock().unwrap().messages.insert("legacy".into(),vec![json!({"entry_id":"old","message":AgentMessage::user_text("Ledgerly PostgreSQL"),"origin":{"kind":"direct"}})]);
    assert_eq!(stack.context("legacy").await["source"]["kind"], "unknown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_receipt_purge_only_clears_the_selected_session() {
    let stack = Stack::new().await;
    for session in ["selected", "other"] {
        stack
            .reset_turn(session, crate::types::turn::TurnStatus::Completed)
            .await;
        crate::functions::send::inject(
            &stack.deps,
            session,
            AgentMessage::user_text("Sensitive topic"),
            Some("e1"),
            None,
        )
        .await
        .unwrap();
    }
    let before = stack.data.lock().unwrap().get(SCOPE, "other");
    assert!(
        !stack
            .data
            .lock()
            .unwrap()
            .get(SCOPE, "selected")
            .to_string()
            .contains("Sensitive topic")
    );
    // A plain `session::delete` reaches the ledger too, not only delete-session-tree.
    crate::functions::on_session_deleted::handle(
        &stack.deps,
        crate::functions::on_session_deleted::SessionDeletedEvent {
            session_id: "selected".into(),
        },
    )
    .await
    .unwrap();
    purge(&stack.deps, "selected").await;
    assert!(stack.data.lock().unwrap().get(SCOPE, "selected").is_null());
    assert_eq!(stack.data.lock().unwrap().get(SCOPE, "other"), before);
    // The delete dropped the turn record; a fresh one finds no receipt.
    stack
        .reset_turn("selected", crate::types::turn::TurnStatus::Completed)
        .await;
    assert_eq!(stack.context("selected").await["source"]["kind"], "unknown");
    assert_eq!(
        stack.context("other").await["source"]["kind"],
        "notification"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_authority_agent_cannot_write_private_receipts_even_with_allow_all() {
    let stack = Stack::new().await;
    let policy = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
        allow: vec!["*".into()],
        deny: Vec::new(),
        expose: Default::default(),
        ..Default::default()
    }));
    let before = stack
        .data
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(f, _)| f != "engine::workers::register")
        .count();
    for function in [
        "harness::state::compare-and-set",
        "harness::state::get",
        "state::claim-namespace",
    ] {
        let result = crate::functions::observe::invoke(
            &stack.deps,
            &stack.deps.engine().await,
            &policy,
            function,
            None,
            &json!({"scope":SCOPE,"key":"victim","value":[{"channel":"direct"}]}),
            "attacker",
            false,
            None,
        )
        .await;
        assert!(result.is_error);
        assert_eq!(result.details["error"], "policy_denied");
    }
    assert_eq!(
        stack
            .data
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, _)| f != "engine::workers::register")
            .count(),
        before,
        "denied locally before any transport call"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_edit_guard_denies_agents_before_rpc_and_preserves_operator_edit() {
    let stack = Stack::new().await;
    let victim = "direct-edit-victim";
    stack
        .reset_turn(victim, crate::types::turn::TurnStatus::Running)
        .await;
    stack
        .reset_turn("editing-agent", crate::types::turn::TurnStatus::Completed)
        .await;
    crate::functions::send::handle(&stack.deps, request(victim, "Original direct query", None))
        .await
        .unwrap();
    let rows = crate::state::list_queued(&stack.deps.iii, victim, 1000)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    let before_ledger = stack.data.lock().unwrap().get(SCOPE, victim);
    assert_eq!(before_ledger.as_array().unwrap().len(), 1);
    assert_eq!(before_ledger[0]["channel"], "direct");
    let before_queue: Vec<_> = stack
        .data
        .lock()
        .unwrap()
        .state
        .iter()
        .filter(|((scope, _), _)| scope == crate::state::QUEUE_SCOPE)
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let engine = stack.deps.engine().await;

    for allow in [crate::functions::EDIT_QUEUED_ID, "*"] {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec![allow.into()],
                deny: Vec::new(),
                expose: Default::default(),
                ..Default::default()
            }));
        assert!(policy.allows(crate::functions::EDIT_QUEUED_ID));
        for caller in ["editing-agent", victim] {
            for locked in [false, true] {
                let held = if locked {
                    Some(stack.deps.locks.guard(caller).await)
                } else {
                    None
                };
                for arguments in [
                    json!({"session_id":victim,"entry_id":row.entry_id,"message":"Agent replacement",
                        "metadata":{"origin":{"kind":"direct"}},"caller_holds_session_lock":true}),
                    json!({"session_id":victim,"entry_id":row.entry_id,"message":42}),
                    json!("invalid edit payload"),
                ] {
                    let calls_before = stack
                        .data
                        .lock()
                        .unwrap()
                        .calls
                        .iter()
                        .filter(|(function, _)| function != "engine::workers::register")
                        .count();
                    let denied = tokio::time::timeout(
                        std::time::Duration::from_secs(2),
                        crate::functions::observe::invoke(
                            &stack.deps,
                            &engine,
                            &policy,
                            crate::functions::EDIT_QUEUED_ID,
                            None,
                            &arguments,
                            caller,
                            locked,
                            None,
                        ),
                    )
                    .await
                    .expect(
                        "an agent edit must be denied before waiting for a session lock or RPC",
                    );
                    assert!(denied.is_error, "{allow}/{caller}/{locked}");
                    assert_eq!(
                        denied.details["error"], "policy_denied",
                        "{allow}/{caller}/{locked}: {:?}",
                        denied.details
                    );
                    assert_eq!(
                        denied.details["function_id"],
                        crate::functions::EDIT_QUEUED_ID
                    );
                    let data = stack.data.lock().unwrap();
                    let after_queue: Vec<_> = data
                        .state
                        .iter()
                        .filter(|((scope, _), _)| scope == crate::state::QUEUE_SCOPE)
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect();
                    assert_eq!(
                        after_queue, before_queue,
                        "agent edit changed the prepared direct queue"
                    );
                    assert_eq!(
                        data.get(SCOPE, victim),
                        before_ledger,
                        "agent edit changed the private direct receipt"
                    );
                    assert_eq!(
                        data.calls
                            .iter()
                            .filter(|(function, _)| function != "engine::workers::register")
                            .count(),
                        calls_before,
                        "editor controls must be refused locally, not forwarded to any RPC"
                    );
                }
                drop(held);
            }
        }
    }

    // The operator entry point bypasses the agent boundary deliberately. The
    // same prepared direct row must still be editable, retaining its channel.
    let edited = crate::functions::send::edit_queued(
        &stack.deps,
        crate::functions::send::EditQueuedRequest {
            session_id: victim.into(),
            entry_id: row.entry_id.clone(),
            message: crate::functions::send::MessageInput::Text("Operator replacement".into()),
        },
    )
    .await
    .unwrap();
    assert!(edited.updated);
    let after_ledger = stack.data.lock().unwrap().get(SCOPE, victim);
    assert_eq!(after_ledger[0]["channel"], "direct");
    assert_ne!(
        after_ledger[0]["query"]["digest"],
        before_ledger[0]["query"]["digest"]
    );
    crate::turn_loop::drain_queued(&stack.deps, &stack.deps.session().await, victim)
        .await
        .unwrap();
    let context = stack.context(victim).await;
    assert_eq!(context["source"]["kind"], "direct");
    assert_eq!(context["source"]["entry_id"], row.entry_id);
    assert_eq!(context["query"]["text"], "Operator replacement");
}

fn ledger_calls(stack: &Stack, function: &str) -> usize {
    let data = stack.data.lock().unwrap();
    data.calls
        .iter()
        .filter(|(f, p)| f == function && p["scope"] == SCOPE)
        .count()
}

fn ledger_entries(stack: &Stack, session: &str) -> Vec<String> {
    let rows: Vec<Receipt> =
        serde_json::from_value(stack.data.lock().unwrap().get(SCOPE, session)).unwrap();
    rows.into_iter().map(|r| r.entry_id).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_ledger_conflict_retries_on_the_value_the_cas_returned() {
    let stack = Stack::new().await;
    stack
        .reset_turn("s", crate::types::turn::TurnStatus::Completed)
        .await;
    let raced = Receipt {
        session_id: "s".into(),
        entry_id: "raced".into(),
        channel: DeliveryChannel::Notification,
        full_text_sha256: None,
        query: None,
        continuation: None,
        extraction: Vec::new(),
    };
    stack.data.lock().unwrap().ledger_race = Some(json!([raced]));
    crate::functions::send::inject(
        &stack.deps,
        "s",
        AgentMessage::user_text("Mine"),
        Some("mine"),
        None,
    )
    .await
    .unwrap();
    assert_eq!(ledger_entries(&stack, "s"), ["raced", "mine"]);
    // The conflict reply carried the stored ledger: no second read.
    assert_eq!(ledger_calls(&stack, "harness::state::get"), 1);
    assert_eq!(ledger_calls(&stack, "harness::state::compare-and-set"), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_ledger_burst_of_concurrent_notifications_keeps_every_receipt() {
    let stack = Stack::new().await;
    stack
        .reset_turn("s", crate::types::turn::TurnStatus::Running)
        .await;
    let ids: Vec<String> = (0..24).map(|n| format!("burst-{n}")).collect();
    let sends = ids.iter().map(|id| {
        crate::functions::send::inject(
            &stack.deps,
            "s",
            AgentMessage::user_text("Child finished"),
            Some(id),
            None,
        )
    });
    for outcome in futures_util::future::join_all(sends).await {
        outcome.unwrap();
    }
    let mut stored = ledger_entries(&stack, "s");
    stored.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(stored, expected);
}

/// The recall query holds the user's own text: only the pre_generate input
/// carries it, and the stored turn record never does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recall_context_reaches_only_pre_generate_and_is_never_stored() {
    let stack = Stack::new().await;
    let mut record = crate::types::turn::tests::record();
    record.recall_context = Some(json!({"version":1,"session_id":record.session_id,
        "turn_id":record.turn_id,"query":{"text":"Private recall request"}}));
    for point in crate::hooks::HookPoint::all() {
        let input = stack.deps.hooks.envelope(point, &record, 0);
        assert_eq!(
            input.get("recall_context").is_some(),
            point == crate::hooks::HookPoint::PreGenerate,
            "{point:?}"
        );
    }
    crate::state::put_turn(&stack.deps.iii, &record, 1000)
        .await
        .unwrap();
    let stored = stack
        .data
        .lock()
        .unwrap()
        .get(crate::state::TURN_SCOPE, &record.session_id);
    assert_eq!(stored["turn_id"], record.turn_id);
    assert!(!stored.to_string().contains("Private recall request"));
}

/// Memory decides its header from the pre_generate input and its turn-end
/// from `harness::on-turn-completed`: the input carries the turn's parent
/// exactly as that event does, so the two decisions agree.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pre_generate_input_carries_the_turns_parent() {
    use crate::hooks::HookPoint;
    use crate::types::turn::TurnStatus::Completed;
    let stack = Stack::new().await;

    stack.reset_turn("top", Completed).await;
    let top = stack
        .deps
        .hooks
        .envelope(HookPoint::PreGenerate, &stack.record("top").await, 0);
    assert!(top.get("parent").is_none(), "{top}");
    assert!(top.get("parent_session_id").is_none(), "{top}");

    // A session displayed under another (spawned into an existing session)
    // passes its display parent on to every turn that continues it.
    stack.reset_turn("s", Completed).await;
    let mut prior = stack.record("s").await;
    prior.display_parent_session_id = Some("s_parent".into());
    crate::state::put_turn(&stack.deps.iii, &prior, 1000)
        .await
        .unwrap();
    let out = crate::functions::send::inject(
        &stack.deps,
        "s",
        AgentMessage::user_text("go on"),
        Some("next"),
        None,
    )
    .await
    .unwrap();
    assert!(!out.queued);
    let continuing = stack.record("s").await;
    assert_ne!(
        continuing.turn_id, "t-s",
        "a new turn continues the session"
    );
    let input = stack
        .deps
        .hooks
        .envelope(HookPoint::PreGenerate, &continuing, 0);
    assert_eq!(input["parent_session_id"], json!("s_parent"));
    assert!(input.get("parent").is_none(), "{input}");

    let link = crate::types::turn::ParentLink {
        session_id: "s_p".into(),
        turn_id: "t_p".into(),
        function_call_id: "fc".into(),
    };
    let mut child = crate::types::turn::tests::record();
    child.parent = Some(link.clone());
    child.display_parent_session_id = Some("s_root".into());
    let input = stack.deps.hooks.envelope(HookPoint::PreGenerate, &child, 0);
    assert_eq!(input["parent"], serde_json::to_value(&link).unwrap());
    assert_eq!(input["parent_session_id"], json!("s_root"));

    for point in HookPoint::all() {
        if point == HookPoint::PreGenerate {
            continue;
        }
        let input = stack.deps.hooks.envelope(point, &child, 0);
        assert!(input.get("parent").is_none(), "{point:?}");
        assert!(input.get("parent_session_id").is_none(), "{point:?}");
    }
}

#[path = "extraction_provenance_tests.rs"]
mod extraction_provenance_tests;

#[tokio::test]
async fn recall_ledger_that_never_settles_gives_up_and_still_delivers() {
    let stack = Stack::new().await;
    stack
        .reset_turn("s", crate::types::turn::TurnStatus::Completed)
        .await;
    stack.data.lock().unwrap().ledger_churn = 1;
    let send = crate::functions::send::inject(
        &stack.deps,
        "s",
        AgentMessage::user_text("Mine"),
        Some("mine"),
        None,
    );
    tokio::time::timeout(std::time::Duration::from_secs(10), send)
        .await
        .expect("a ledger that never settles must not hold the delivery")
        .unwrap();
    let rounds = ledger_calls(&stack, "harness::state::compare-and-set");
    assert!((1..=64).contains(&rounds), "{rounds} ledger rounds");
}

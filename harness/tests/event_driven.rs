//! No polling: binding deadlines and orphaned-turn recovery run on their own
//! timers and on the engine's worker change feed, never on a periodic scan.
//! Production handlers run against an isolated mock SDK transport that can
//! also push engine-side invocations (an `engine::on-workers-changed`
//! activation).
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use harness::bindings::{Binding, BindingTarget, Lifecycle, OwnerScope, SourceSpec};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::functions::observer_deliver::Origin;
use harness::types::message::AgentMessage;
use harness::types::turn::FunctionPolicy;
use iii_sdk::{InitOptions, register_worker};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as Frame;

#[derive(Default)]
struct Store {
    state: BTreeMap<(String, String), Value>,
    /// Every worker -> engine invocation: `(function_id, data, action)`.
    calls: Vec<(String, Value, Value)>,
    /// While set, `sink::record` replies are parked here until released —
    /// a dispatch held mid-flight, between a fire's claim and its retirement.
    hold_sink: bool,
    held: Vec<Value>,
    /// While set, the next compare-and-set finds its record deleted — a
    /// binding retired between a delivery's read and its claim.
    retire_before_claim: bool,
    /// While set, every step enqueue fails: a notified turn cannot be scheduled.
    fail_enqueue: bool,
    /// While set, a binding record cannot be deleted: a delivery's retire fails.
    fail_binding_delete: bool,
    /// Queued when a failed turn is first written: a send that enqueued
    /// between the failing turn's first drain and its terminal write.
    queue_on_failed_write: Option<(String, Value)>,
    /// While set, every call on this state scope fails: an unreadable store row.
    fail_scope: Option<String>,
    /// What the approval gate answers about a function; `allow` about any other.
    gate: BTreeMap<String, Result<Value, String>>,
    /// The gate allows a function only without this argument, as a rule with
    /// `args: { <field>: { equals: null } }` does.
    gate_asks_with: Option<String>,
}

impl Store {
    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn put(&mut self, scope: &str, key: &str, value: Value) {
        if value.is_null() {
            self.state.remove(&(scope.into(), key.into()));
        } else {
            self.state.insert((scope.into(), key.into()), value);
        }
    }

    fn respond(&mut self, function: &str, data: &Value, action: &Value) -> Result<Value, String> {
        self.calls
            .push((function.into(), data.clone(), action.clone()));
        if action["type"] == "enqueue" {
            if self.fail_enqueue {
                return Err("queue unavailable".into());
            }
            return Ok(json!({ "message_receipt_id": "receipt" }));
        }
        let scope = data["scope"].as_str().unwrap_or_default();
        let key = data["key"].as_str().unwrap_or_default();
        if self.fail_scope.as_deref() == Some(scope) {
            return Err("store unavailable".into());
        }
        match function {
            "state::get" | "harness::state::get" => Ok(self.get(scope, key)),
            "state::set" | "harness::state::set" => {
                self.put(scope, key, data["value"].clone());
                if scope == "harness_turn"
                    && data["value"]["status"] == "failed"
                    && let Some((key, row)) = self.queue_on_failed_write.take()
                {
                    self.put("harness_queue", &key, row);
                }
                Ok(json!({}))
            }
            "state::delete" | "harness::state::delete" => {
                self.put(scope, key, Value::Null);
                Ok(json!({}))
            }
            "state::list_keys" => Ok(json!({ "keys": self
                .state
                .keys()
                .filter(|(s, _)| s == scope)
                .map(|(_, k)| k.clone())
                .collect::<Vec<_>>() })),
            // No private value is kept: nothing is cut, and nobody asks again.
            "secrets::form::scrub" => Ok(json!({ "value": data["value"], "cut": 0, "any": false })),
            "state::list" | "harness::state::list" => Ok(Value::Array(
                self.state
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v.clone())
                    .collect(),
            )),
            "harness::state::compare-and-set" => {
                if self.fail_binding_delete && scope == "harness_binding" && data["value"].is_null()
                {
                    return Err("store unavailable".into());
                }
                if std::mem::take(&mut self.retire_before_claim) {
                    self.put(scope, key, Value::Null);
                }
                let current = self.get(scope, key);
                let swapped = current == data["expected"];
                if swapped {
                    self.put(scope, key, data["value"].clone());
                }
                Ok(json!({ "swapped": swapped, "current": current }))
            }
            "state::claim-namespace" => Ok(json!({ "claimed": true })),
            "session::get" => Ok(json!({ "meta": {
                "session_id": data["session_id"], "title": "owner", "metadata": {}
            }})),
            "session::append" => Ok(json!({ "entry_id": data["entry_id"] })),
            "approval::evaluate" => {
                let about = data["function_id"].as_str().unwrap_or_default();
                let field = self.gate_asks_with.as_deref().unwrap_or_default();
                let given = &data["arguments"][field];
                if !given.is_null() {
                    // A policy words its reason itself, and may quote the call.
                    let reason = format!("{field} is {given}");
                    return Ok(json!({ "verdict": "needs_approval", "reason": reason }));
                }
                let allows = || Ok(json!({ "verdict": "allow" }));
                self.gate.get(about).cloned().unwrap_or_else(allows)
            }
            "sink::record" => Ok(json!({ "recorded": true })),
            "engine::workers::register" => Ok(json!({ "success": true })),
            "engine::observers::dispose" => Ok(json!({ "disposed": true })),
            _ => Err(format!("unexpected mock RPC {function}")),
        }
    }

    fn called(&self, function: &str) -> usize {
        self.calls.iter().filter(|(f, _, _)| f == function).count()
    }

    fn appended(&self, entry_id: &str) -> bool {
        self.calls
            .iter()
            .any(|(f, data, _)| f == "session::append" && data["entry_id"] == entry_id)
    }

    /// What the approval gate was asked about `function`.
    fn asked_about(&self, function: &str) -> Vec<Value> {
        self.calls
            .iter()
            .filter(|(f, data, _)| f == "approval::evaluate" && data["function_id"] == function)
            .map(|(_, data, _)| data.clone())
            .collect()
    }
}

struct Stack {
    deps: Arc<Deps>,
    store: Arc<Mutex<Store>>,
    /// Engine -> worker frames (an observer activation).
    push: mpsc::UnboundedSender<Value>,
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
        let store = Arc::new(Mutex::new(Store::default()));
        let (push, mut pushed) = mpsc::unbounded_channel::<Value>();
        let (ready_tx, ready_rx) = oneshot::channel();
        let state = store.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let socket = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let (mut tx, mut rx) = socket.split();
            let _ = ready_tx.send(());
            loop {
                tokio::select! {
                    Some(message) = pushed.recv() => {
                        if tx.send(Frame::Text(message.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    frame = rx.next() => {
                        let Some(Ok(frame)) = frame else { break };
                        let Ok(text) = frame.to_text() else { continue };
                        let Ok(message) = serde_json::from_str::<Value>(text) else { continue };
                        if message["type"] != "invokefunction" {
                            continue;
                        }
                        let function = message["function_id"].as_str().unwrap_or_default().to_string();
                        let result = state
                            .lock()
                            .unwrap()
                            .respond(&function, &message["data"], &message["action"]);
                        if message["invocation_id"].is_null() {
                            continue;
                        }
                        let mut reply = json!({
                            "type": "invocationresult",
                            "invocation_id": message["invocation_id"],
                            "function_id": function,
                        });
                        match result {
                            Ok(value) => reply["result"] = value,
                            Err(error) => reply["error"] = json!({ "code": "test_error", "message": error }),
                        }
                        {
                            let mut store = state.lock().unwrap();
                            if function == "sink::record" && store.hold_sink {
                                store.held.push(reply);
                                continue;
                            }
                        }
                        if tx.send(Frame::Text(reply.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let iii = Arc::new(register_worker(&url, InitOptions::default()));
        ready_rx.await.unwrap();
        let cfg = WorkerConfig {
            session_timeout_ms: 2_000,
            dispatch_timeout_ms: 2_000,
            ..WorkerConfig::default()
        };
        let deps = Arc::new(Deps::new(
            iii.clone(),
            Arc::new(RwLock::new(Arc::new(cfg))),
            harness::discovery::new_cell(),
            harness::skills::new_cell(),
            harness::events::TurnEvents::register(&iii),
            harness::hooks::HookRegistry::register(&iii),
        ));
        Self {
            deps,
            store,
            push,
            server,
        }
    }

    fn insert_binding(&self, binding: &Binding) {
        self.store.lock().unwrap().put(
            "harness_binding",
            &binding.id,
            serde_json::to_value(binding).unwrap(),
        );
    }

    fn release_held(&self) {
        let mut store = self.store.lock().unwrap();
        store.hold_sink = false;
        for reply in store.held.drain(..) {
            self.push.send(reply).unwrap();
        }
    }

    fn fired_records(&self, binding: &str) -> Vec<String> {
        self.store
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|(f, data, _)| {
                f == "session::append" && data["custom"]["custom_type"] == "observer_fired"
            })
            .filter(|(_, data, _)| data["custom"]["data"]["observer_id"] == binding)
            .map(|(_, data, _)| data["entry_id"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn binding_stored(&self, id: &str) -> bool {
        !self
            .store
            .lock()
            .unwrap()
            .get("harness_binding", id)
            .is_null()
    }

    async fn wait_for(&self, what: &str, done: impl Fn(&Store) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if done(&self.store.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let calls: Vec<String> = self
            .store
            .lock()
            .unwrap()
            .calls
            .iter()
            .map(|(f, _, _)| f.clone())
            .collect();
        panic!("timed out waiting for {what}; calls: {calls:?}");
    }
}

/// A mechanical reaction (call target), so retirement records without the
/// notify path's message injection.
fn call_binding(id: &str, once: bool, expires_at: i64) -> Binding {
    Binding {
        id: id.into(),
        observer_id: Some(id.into()),
        source: Some(SourceSpec {
            function_id: "state::on-changed".into(),
            namespace: None,
            args: None,
            filters: Some(json!({
                "input.scope": { "$eq": "watched" },
                "input.key": { "$eq": "k" },
            })),
        }),
        owner: OwnerScope {
            session_id: "s_owner".into(),
            root_session_id: None,
        },
        target: BindingTarget::new("sink::record"),
        conditions: vec![],
        lifecycle: Lifecycle {
            once,
            max_fires: None,
            expires_at: Some(expires_at),
        },
        capability: Some(FunctionPolicy {
            allow: vec!["sink::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        }),
        dedup_key: Some(json!({ "function_id": "state::on-changed" })),
        fires: 0,
        claimed_at: None,
        brake: None,
        progress: None,
        made_by: None,
        at_most: None,
        created_at: 0,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_binding_is_retired_by_its_own_timer_without_any_sweep() {
    let stack = Stack::new().await;
    let scheduled_at = Instant::now();
    let binding = call_binding("sub_deadline", false, AgentMessage::now_ms() + 400);
    stack.insert_binding(&binding);

    harness::bindings::expiry::schedule_deadline(&stack.deps, &binding);
    assert!(stack.deps.expiry_timers.is_armed("sub_deadline"));

    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        stack.binding_stored("sub_deadline"),
        "nothing may retire a binding before its deadline"
    );

    stack
        .wait_for("the expiry record", |store| {
            store.appended("e_obsexpired_sub_deadline")
        })
        .await;
    let waited = scheduled_at.elapsed();
    assert!(
        waited >= Duration::from_millis(380),
        "retired after {waited:?}, before its deadline"
    );
    assert!(
        !stack.binding_stored("sub_deadline"),
        "deleted before the notice"
    );
    assert!(
        stack.deps.expiry_timers.is_empty(),
        "the timer detached itself"
    );
    let store = stack.store.lock().unwrap();
    assert_eq!(
        store.called("harness::state::list") + store.called("state::list"),
        0,
        "the deadline fired on its own timer; nothing listed the store"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_binding_that_fires_before_its_deadline_cancels_its_timer() {
    let stack = Stack::new().await;
    let binding = call_binding("sub_fired", true, AgentMessage::now_ms() + 60_000);
    stack.insert_binding(&binding);
    harness::bindings::expiry::schedule_deadline(&stack.deps, &binding);
    assert!(stack.deps.expiry_timers.is_armed("sub_fired"));

    let result = harness::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "type": "state", "scope": "watched", "key": "k", "new_value": 1 }),
        Some(json!({ "__binding": "sub_fired" })),
        None,
    )
    .await
    .unwrap();

    assert!(result.delivered, "{result:?}");
    assert_eq!(stack.store.lock().unwrap().called("sink::record"), 1);
    assert!(
        !stack.binding_stored("sub_fired"),
        "the once fire retired it"
    );
    assert!(
        !stack.deps.expiry_timers.is_armed("sub_fired"),
        "retiring the record must cancel its deadline"
    );
    assert!(
        !stack
            .store
            .lock()
            .unwrap()
            .appended("e_obsexpired_sub_fired")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_sends_no_list_as_its_whole_payload() {
    for (event, goes_out) in [(json!(["a", "b"]), 0), (json!({ "n": 1 }), 1)] {
        let stack = Stack::new().await;
        let mut binding = call_binding("sub_list", true, AgentMessage::now_ms() + 60_000);
        binding.target.event_into = Some(String::new());
        stack.insert_binding(&binding);
        let meta = Some(json!({ "__binding": "sub_list" }));
        let result =
            harness::functions::observer_deliver::handle(&stack.deps, event, meta, None).await;
        let store = stack.store.lock().unwrap();
        assert_eq!(store.called("sink::record"), goes_out, "{result:?}");
        assert_eq!(store.called("approval::evaluate"), goes_out, "{result:?}");
    }
}

/// The gate's answer about a call it would ask the person about.
fn asks_the_person() -> Result<Value, String> {
    Ok(json!({ "verdict": "needs_approval", "reason": "no rule allows it" }))
}

/// A standing observer of `source` that calls `sink::record`.
fn observer_of(source: &str) -> Binding {
    let mut binding = call_binding("sub_source", false, AgentMessage::now_ms() + 60_000);
    let observed = binding.source.as_mut().unwrap();
    (observed.function_id, observed.filters) = (source.into(), None);
    binding
}

/// A call of `source` that the ADE made with `input`; none: nobody knows with what.
fn called(source: &str, input: Option<Value>) -> Origin {
    Origin {
        function_id: source.into(),
        worker_name: Some("ade".into()),
        handler: None,
        session: None,
        call: input.map_or_else(|| json!({}), |input| json!({ "input": input })),
    }
}

/// `sub_source` hears a call that answered `marker-7f3a`.
async fn hears(
    stack: &Stack,
    origin: Option<&Origin>,
) -> harness::functions::observer_deliver::DeliverResult {
    harness::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "answer": "marker-7f3a" }),
        Some(json!({ "__binding": "sub_source" })),
        origin,
    )
    .await
    .unwrap()
}

/// An observer hears other workers' calls of a function, the console's for the
/// person too. While the gate would ask about that function, or gives no answer,
/// nothing is delivered, also to an observer from before the gate was asked: one
/// line says so however many calls come, and no turn starts. The observer stays and
/// delivers once the function is allowed. An event is there to be observed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_hears_a_function_only_while_the_gate_allows_it() {
    let denies = || Ok(json!({ "verdict": "deny", "reason": "a rule" }));
    let silent = || Err("timeout".to_string());
    let no_gate = || Err("function_not_found: approval::evaluate".to_string());
    for notifies in [false, true] {
        for (source, gate, delivers) in [
            ("demo::read", None, true),
            ("demo::read", Some(asks_the_person()), false),
            ("demo::read", Some(denies()), false),
            ("demo::read", Some(silent()), false),
            ("demo::read", Some(no_gate()), true),
            ("demo::on-read", Some(asks_the_person()), true),
        ] {
            let case = format!("{source} {gate:?}, notifies: {notifies}");
            let stack = Stack::new().await;
            let mut binding = observer_of(source);
            if notifies {
                binding.target = BindingTarget::new(harness::functions::SEND_ID);
            }
            // Its owner has had a turn, so a message would start the next one.
            park(&stack, &binding);
            let gate = gate.map(|answer| (source.to_string(), answer));
            stack.store.lock().unwrap().gate = gate.into_iter().collect();

            let call = called(source, Some(json!({})));
            for _ in 0..2 {
                let result = hears(&stack, Some(&call)).await;
                assert_eq!(result.delivered, delivers, "{case}: {result:?}");
            }

            // `secrets` cuts the private values out of it before anybody reads it.
            let told = |store: &Store| {
                let calls = store.calls.iter();
                let mut calls = calls.filter(|(f, ..)| f != "secrets::form::scrub");
                calls.any(|(_, data, _)| data.to_string().contains("marker-7f3a"))
            };
            {
                let store = stack.store.lock().unwrap();
                assert_eq!(told(&store), delivers, "{case}");
                let started = store.calls.iter().any(|(_, _, a)| a["type"] == "enqueue");
                assert_eq!(started, delivers && notifies, "{case}");
            }
            assert!(stack.binding_stored("sub_source"), "{case}");
            if !delivers {
                // The same entry both times: session-manager keeps it once.
                let line = "e_obsskip_sub_source_source";
                assert_eq!(stack.fired_records("sub_source"), [line, line], "{case}");
                stack.store.lock().unwrap().gate.clear();
                let again = hears(&stack, Some(&call)).await;
                assert!(again.delivered, "{case}: allowed again");
                assert!(told(&stack.store.lock().unwrap()), "{case}");
            }
        }
    }
}

/// A rule of the gate can allow a function only for some arguments, so it judges
/// the very call an observer would hear. One it would ask the person about is held
/// back, with the one line in the timeline and nothing of the call; the observer
/// stays and hears the next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_hears_only_the_calls_the_gate_allows() {
    let stack = Stack::new().await;
    stack.insert_binding(&observer_of("demo::read"));
    stack.store.lock().unwrap().gate_asks_with = Some("scope".into());
    let calls = [
        (json!({ "id": 1 }), true),
        (json!({ "id": 2, "scope": "marker-91c2" }), false),
        (json!({ "id": 3, "scope": "marker-91c2" }), false),
        (json!({ "id": 4, "scope": null }), true),
        // Called with nothing: no argument there, as the gate reads it too.
        (Value::Null, true),
    ];
    for (input, delivers) in &calls {
        let call = called("demo::read", Some(input.clone()));
        let result = hears(&stack, Some(&call)).await;
        assert_eq!(result.delivered, *delivers, "{input}: {result:?}");
        assert!(stack.binding_stored("sub_source"), "{input}");
    }

    let fired = stack.fired_records("sub_source");
    let held_back = fired.iter().filter(|id| id.starts_with("e_obsskip"));
    // The same entry both times: session-manager keeps it once.
    let line = "e_obsskip_sub_source_source";
    assert_eq!(held_back.collect::<Vec<_>>(), [line, line]);
    let store = stack.store.lock().unwrap();
    assert_eq!(store.called("sink::record"), 3);
    let asked = store.asked_about("demo::read");
    let asked = asked.iter().map(|asked| &asked["arguments"]);
    assert!(asked.eq(calls.iter().map(|(input, _)| input)));
    let mut entries = store.calls.iter().map(|(_, data, _)| data.to_string());
    let quoted = |entry: String| entry.contains("observer_fired") && entry.contains("marker-91c2");
    assert!(!entries.any(quoted));
}

/// Where nobody knows what a call was made with, nobody can say that the gate
/// allows it: a source that delivers itself sends what it likes, and a list names
/// no argument. It is held back, but where the project has no gate to ask.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_does_not_hear_a_call_whose_arguments_are_unknown() {
    let read = |input| Some(called("demo::read", input));
    for (source, call, delivers) in [
        ("demo::read", None, false),
        ("demo::read", read(None), false),
        ("demo::read", read(Some(json!([{ "scope": "all" }]))), false),
        ("demo::read", read(Some(json!("all"))), false),
        ("demo::on-read", None, true),
    ] {
        let stack = Stack::new().await;
        stack.insert_binding(&observer_of(source));

        let result = hears(&stack, call.as_ref()).await;

        assert_eq!(result.delivered, delivers, "{source} {call:?}: {result:?}");
        assert!(stack.binding_stored("sub_source"));
        {
            let store = stack.store.lock().unwrap();
            assert_eq!(store.called("sink::record"), usize::from(delivers));
            assert_eq!(store.appended("e_obsskip_sub_source_source"), !delivers);
            // Asked whether a gate is there, with nothing of the call.
            let asked = store.asked_about(source);
            assert_eq!(asked.len(), usize::from(!delivers), "{source} {call:?}");
            assert!(asked.iter().all(|asked| asked["arguments"] == json!({})));
        }
        // Known, and with it that there is no gate.
        let other = harness::clients::engine::FunctionDescriptor {
            function_id: "demo::other".into(),
            namespace: "default".into(),
            description: None,
            parameters: None,
        };
        harness::discovery::apply(&stack.deps.functions, vec![other]).await;
        let result = hears(&stack, call.as_ref()).await;
        assert!(result.delivered, "{source} {call:?}: {result:?}");

        // Before the functions are listed, the engine says that there is no gate.
        let stack = Stack::new().await;
        stack.insert_binding(&observer_of(source));
        let no_gate = Err("function_not_found: approval::evaluate".to_string());
        let gate = [(source.to_string(), no_gate)];
        stack.store.lock().unwrap().gate = gate.into_iter().collect();
        let result = hears(&stack, call.as_ref()).await;
        assert!(result.delivered, "{source} {call:?}: {result:?}");
    }
}

/// In a conversation with limits an observer hears what runs by itself there by
/// now, whatever it was made under, and the gate is told of the limits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_hears_what_its_conversation_runs_by_itself() {
    let both = json!(["sink::*", "demo::*"]);
    let sink = json!(["sink::*"]);
    for (functions, delivers) in [
        (json!({ "allow": both, "ask": ["other::*"] }), true),
        (json!({ "allow": sink, "ask": ["demo::*"] }), false),
        (json!({ "allow": sink, "ask": ["other::*"] }), false),
        (json!({ "allow": both, "ask_each": ["demo::read"] }), false),
    ] {
        let stack = Stack::new().await;
        park(&stack, &observer_of("demo::read"));
        {
            let mut store = stack.store.lock().unwrap();
            let mut turn = store.get("harness_turn", "s_owner");
            turn["options"]["functions"] = functions.clone();
            store.put("harness_turn", "s_owner", turn);
        }

        let call = called("demo::read", Some(json!({})));
        let result = hears(&stack, Some(&call)).await;

        assert_eq!(result.delivered, delivers, "{functions}: {result:?}");
        let store = stack.store.lock().unwrap();
        assert_eq!(store.called("sink::record"), usize::from(delivers));
        assert_eq!(store.appended("e_obsskip_sub_source_source"), !delivers);
        let asked = store.asked_about("demo::read");
        assert_eq!(asked.len(), usize::from(delivers), "{functions}");
        assert!(asked.iter().all(|asked| asked["limited"] == true));
    }
}

/// While nobody can say whether the conversation has limits nothing is delivered,
/// also where the observer was made without any: they can have come since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_waits_for_limits_that_cannot_be_read() {
    let stack = Stack::new().await;
    stack.insert_binding(&observer_of("demo::read"));
    for (unread, delivers) in [(Some("harness_ext_turn"), false), (None, true)] {
        stack.store.lock().unwrap().fail_scope = unread.map(Into::into);
        let call = called("demo::read", Some(json!({})));
        let result = hears(&stack, Some(&call)).await;
        assert_eq!(result.delivered, delivers, "{result:?}");
        let sent = stack.store.lock().unwrap().called("sink::record");
        assert_eq!(sent, usize::from(delivers));
        assert!(stack.binding_stored("sub_source"));
    }
}

/// To say whether an observer may hear a function, the approval gate reads the
/// session's settings. Told of that read, an observer of `state::get` would bring
/// about the next one. The gate is known by its worker's name, and where a compose
/// file names its container otherwise, by the handler it reads from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_does_not_hear_the_gates_own_calls() {
    let evaluate = Some("approval::evaluate");
    for (source, worker, handler, delivers) in [
        ("state::get", "approval-gate", None, false),
        ("state::get", "gate", evaluate, false),
        ("state::get", "gate", None, true),
        ("state::get", "ade", Some("ade::open"), true),
        ("state::on-changed", "approval-gate", evaluate, true),
    ] {
        let case = format!("{source} {worker} {handler:?}");
        let stack = Stack::new().await;
        stack.insert_binding(&observer_of(source));
        let mut origin = called(source, Some(json!({})));
        origin.worker_name = Some(worker.into());
        origin.handler = handler.map(str::to_string);
        let result = hears(&stack, Some(&origin)).await;
        assert_eq!(result.delivered, delivers, "{case}: {result:?}");
        let store = stack.store.lock().unwrap();
        assert!(!store.appended("e_obsskip_sub_source_source"), "{case}");
        let asked = store.asked_about(source).len();
        let asks = delivers && source == "state::get";
        assert_eq!(asked, usize::from(asks), "{case}");
    }
}

/// The agent reads why it can't observe a function the gate would ask about, and
/// nothing is left behind. What it may call unasked it may observe, and nobody is
/// asked about an event.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_observes_only_a_function_the_gate_allows() {
    let denies = || Ok(json!({ "verdict": "deny", "reason": "a rule" }));
    let silent = || Err("timeout".to_string());
    for (source, answer, refused) in [
        ("demo::read", asks_the_person(), Some("needs_approval")),
        ("demo::read", denies(), Some("deny")),
        ("demo::read", silent(), Some("timeout")),
        ("demo::read", Ok(json!({ "verdict": "allow" })), None),
        ("demo::on-read", asks_the_person(), None),
    ] {
        let stack = Stack::new().await;
        let case = format!("{source} {answer:?}");
        let gate = [(source.to_string(), answer)].into();
        stack.store.lock().unwrap().gate = gate;
        let policy = FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        };
        let policy = harness::policy::CompiledPolicy::from(Some(&policy));
        let engine = stack.deps.engine().await;
        let request = json!({ "function_id": source, "namespace": "elsewhere" });
        let observe = harness::functions::observe::invoke(
            &stack.deps,
            &engine,
            &policy,
            harness::functions::observe::OBSERVE_ID,
            None,
            &request,
            "s_owner",
            true,
            None,
        );
        let is_made = |store: &Store| store.state.keys().any(|(s, _)| s == "harness_binding");
        // This engine activates no observer: made is as far as one gets here.
        let answer = tokio::select! {
            answer = observe => Some(answer),
            () = stack.wait_for("the observer", is_made) => None,
        };

        let store = stack.store.lock().unwrap();
        assert_eq!(is_made(&store), refused.is_none(), "{case}: {answer:?}");
        assert_eq!(answer.is_some(), refused.is_some(), "{case}: {answer:?}");
        if let (Some(answer), Some(why)) = (answer, refused) {
            let told = json!(answer.content).to_string();
            assert!(answer.is_error, "{case}: {told}");
            assert!(told.contains(why), "{told}");
        }
        let asked = store.asked_about(source);
        assert_eq!(asked.len(), usize::from(source == "demo::read"), "{case}");
        for asked in asked {
            assert_eq!(asked["namespace"], "elsewhere");
            assert_eq!(asked["session_id"], "s_owner");
            assert_eq!(asked["arguments"], json!({}));
        }
    }
}

/// The e2e regression: a once Compose observer's terminal event reached the
/// harness twice — the binding's own observer and a recovery replay (the
/// standing terminal watch). The replay landed between the live delivery's
/// claim and its retirement, found the binding spent, retired it itself and
/// wrote a "skipped / binding exhausted" record next to the real delivery.
/// A spent-budget duplicate must stay invisible: one dispatch, one record.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_duplicate_fire_during_delivery_is_not_a_second_outcome() {
    let stack = Stack::new().await;
    let binding = call_binding("sub_once", true, AgentMessage::now_ms() + 60_000);
    stack.insert_binding(&binding);
    stack.store.lock().unwrap().hold_sink = true;
    let event = json!({ "operation_id": "add-todo-app-1", "terminal": true, "sequence": 40 });

    let live = {
        let deps = stack.deps.clone();
        let event = event.clone();
        tokio::spawn(async move {
            harness::functions::observer_deliver::handle(
                &deps,
                event,
                Some(json!({ "__binding": "sub_once" })),
                None,
            )
            .await
        })
    };
    // The live delivery has claimed its slot and is mid-dispatch.
    stack
        .wait_for("the live dispatch", |store| {
            store.called("sink::record") == 1
        })
        .await;

    let replay = harness::functions::observer_deliver::handle(
        &stack.deps,
        event,
        Some(json!({ "__binding": "sub_once" })),
        None,
    )
    .await
    .unwrap();
    assert!(!replay.delivered, "{replay:?}");
    assert!(
        stack.fired_records("sub_once").is_empty(),
        "the duplicate wrote an outcome: {:?}",
        stack.fired_records("sub_once")
    );
    assert!(
        stack.binding_stored("sub_once"),
        "the claiming delivery owns retirement"
    );

    stack.release_held();
    let delivered = live.await.unwrap().unwrap();
    assert!(delivered.delivered, "{delivered:?}");
    assert_eq!(stack.store.lock().unwrap().called("sink::record"), 1);
    assert!(!stack.binding_stored("sub_once"));
    assert_eq!(
        stack.fired_records("sub_once"),
        vec!["e_obsfired_sub_once_1".to_string()],
        "exactly one outcome: the delivery"
    );
}

/// A binding pass (boot, worker change) that finds a record its delivery
/// already consumed — mid-retirement, or left by a claimer that died —
/// cleans it up without reporting an expiry it never had.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pass_cleans_up_a_consumed_binding_without_an_outcome() {
    let stack = Stack::new().await;
    let mut consumed = call_binding("sub_consumed", true, AgentMessage::now_ms() - 1);
    consumed.fires = 1;
    stack.insert_binding(&consumed);

    assert!(harness::bindings::expiry::retire_due(&stack.deps, "sub_consumed", 0).await);
    assert!(!stack.binding_stored("sub_consumed"));
    assert!(
        stack.fired_records("sub_consumed").is_empty(),
        "{:?}",
        stack.fired_records("sub_consumed")
    );
}

/// A pass that leaves a spent record to an in-flight delivery rechecks it:
/// the delivery holding the marker may be a duplicate that only loses its
/// claim, after the one that spent the record failed its retire.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_spent_binding_left_to_a_delivery_is_rechecked() {
    let stack = Stack::new().await;
    let mut consumed = call_binding("sub_left", true, AgentMessage::now_ms() - 1);
    consumed.fires = 1;
    stack.insert_binding(&consumed);

    let duplicate = stack.deps.deliveries.enter("sub_left");
    assert!(!harness::bindings::expiry::retire_due(&stack.deps, "sub_left", 0).await);
    assert!(stack.binding_stored("sub_left"));

    drop(duplicate);
    stack
        .wait_for("the recheck", |store| {
            store.get("harness_binding", "sub_left").is_null()
        })
        .await;
    assert!(
        stack.fired_records("sub_left").is_empty(),
        "{:?}",
        stack.fired_records("sub_left")
    );
}

/// A once observer that notifies its owner session.
fn notify_binding(id: &str) -> Binding {
    let mut observer = call_binding(id, true, AgentMessage::now_ms() + 60_000);
    observer.target = BindingTarget::new(harness::functions::SEND_ID);
    observer.capability = None;
    observer
}

fn park(stack: &Stack, observer: &Binding) {
    stack.insert_binding(observer);
    stack.store.lock().unwrap().put(
        "harness_turn",
        "s_owner",
        json!({
            "session_id": "s_owner", "turn_id": "t_parked", "status": "completed",
            "step": 1, "turn_count": 1, "depth": 0,
            "options": { "model": "fake", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        }),
    );
}

async fn status(stack: &Stack) -> harness::functions::status::StatusReport {
    let req = harness::functions::status::StatusRequest {
        session_id: "s_owner".into(),
        verbose: false,
    };
    harness::functions::status::handle(&stack.deps, req)
        .await
        .unwrap()
        .unwrap()
}

/// A parent or a UI reads the session's list through status; an unreadable
/// list never fails the status read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_returns_the_stored_todo_list() {
    let stack = Stack::new().await;
    let list = json!({ "items": [{ "label": "A", "status": "pending" }], "updated_at_ms": 5 });
    {
        let mut store = stack.store.lock().unwrap();
        store.put(
            "harness_turn",
            "s_owner",
            json!({
                "session_id": "s_owner", "turn_id": "t1", "status": "completed",
                "step": 1, "turn_count": 1, "depth": 0,
                "options": { "model": "fake", "max_turns": 16 },
                "created_at": 1, "updated_at": 1
            }),
        );
        store.put("harness_todo", "s_owner", list.clone());
    }

    let expected: harness::todo::TodoList = serde_json::from_value(list).unwrap();
    assert_eq!(status(&stack).await.todo, Some(expected));

    stack.store.lock().unwrap().fail_scope = Some("harness_todo".into());
    assert_eq!(status(&stack).await.todo, None);
}

/// The live regression: an observer fired while its session's lock was held (a
/// running tool call). The claimed record was then deleted by the binding
/// pass every engine worker change runs, so `harness::status` read the
/// parked turn as the outcome for the seconds before the notified turn started.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_binding_pass_leaves_a_claimed_observer_to_its_delivery() {
    let stack = Stack::new().await;
    let observer = notify_binding("sub_notify");
    park(&stack, &observer);
    let held = stack.deps.locks.guard("s_owner").await;

    let delivery = {
        let deps = stack.deps.clone();
        tokio::spawn(async move {
            harness::functions::observer_deliver::handle(
                &deps,
                json!({ "type": "state", "scope": "watched", "key": "k", "new_value": 1 }),
                Some(json!({ "__binding": "sub_notify" })),
                None,
            )
            .await
        })
    };
    stack
        .wait_for("the claim", |store| {
            store.get("harness_binding", "sub_notify")["fires"] == 1
        })
        .await;
    assert!(
        stack
            .store
            .lock()
            .unwrap()
            .get("harness_binding", "sub_notify")["claimed_at"]
            .is_i64()
    );

    harness::bindings::expiry::sweep(&stack.deps).await;
    harness::bindings::expiry::sweep(&stack.deps).await;
    let due = AgentMessage::now_ms();
    assert!(!harness::bindings::expiry::retire_due(&stack.deps, "sub_notify", due).await);
    assert!(
        stack.binding_stored("sub_notify"),
        "the delivery retires its own record"
    );
    let parked = status(&stack).await;
    assert_eq!(parked.turn_id.as_deref(), Some("t_parked"));
    assert_eq!(parked.status, harness::types::turn::TurnStatus::Completed);
    assert!(parked.observing, "the parked turn is not the outcome");

    drop(held);
    let delivered = delivery.await.unwrap().unwrap();
    assert!(delivered.delivered, "{delivered:?}");
    let notified = status(&stack).await;
    assert_eq!(notified.status, harness::types::turn::TurnStatus::Running);
    assert_ne!(notified.turn_id.as_deref(), Some("t_parked"));
    assert!(!stack.binding_stored("sub_notify"));
    assert!(!stack.deps.deliveries.contains("sub_notify"));
}

/// A delivery that gives up before dispatching leaves no in-flight marker:
/// it would keep the binding pass off a record forever.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delivery_that_loses_its_claim_leaves_no_marker() {
    let stack = Stack::new().await;
    stack.insert_binding(&notify_binding("sub_gone"));
    stack.store.lock().unwrap().retire_before_claim = true;

    let result = harness::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "type": "state", "scope": "watched", "key": "k", "new_value": 1 }),
        Some(json!({ "__binding": "sub_gone" })),
        None,
    )
    .await
    .unwrap();

    assert_eq!(
        result.gate.as_deref(),
        Some("unknown-binding"),
        "{result:?}"
    );
    assert!(!stack.deps.deliveries.contains("sub_gone"));
}

/// A claimed observer whose claimer died (no delivery in flight here) is still
/// the binding pass's to delete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_binding_pass_deletes_a_claimed_observer_nobody_delivers() {
    let stack = Stack::new().await;
    let mut observer = notify_binding("sub_orphan");
    observer.fires = 1;
    park(&stack, &observer);

    harness::bindings::expiry::sweep(&stack.deps).await;

    assert!(!stack.binding_stored("sub_orphan"));
}

fn stored_turn(stack: &Stack) -> Value {
    stack.store.lock().unwrap().get("harness_turn", "s_owner")
}

async fn deliver_notification(
    stack: &Stack,
) -> harness::functions::observer_deliver::DeliverResult {
    harness::functions::observer_deliver::handle(
        &stack.deps,
        json!({ "type": "state", "scope": "watched", "key": "k", "new_value": 1 }),
        Some(json!({ "__binding": "sub_notify" })),
        None,
    )
    .await
    .unwrap()
}

/// The notified turn fails inside the delivery, before `retire` deletes the
/// claimed record. It must still end the exchange: it is the observer's outcome,
/// not a turn parked on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notified_turn_that_cannot_be_scheduled_ends_the_exchange() {
    let stack = Stack::new().await;
    park(&stack, &notify_binding("sub_notify"));
    stack.store.lock().unwrap().fail_enqueue = true;

    let result = deliver_notification(&stack).await;

    assert!(!result.delivered, "{result:?}");
    let turn = stored_turn(&stack);
    assert_eq!(turn["status"], "failed", "{turn}");
    assert_ne!(turn["turn_id"], "t_parked", "{turn}");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(!status(&stack).await.observing);
    assert!(!stack.binding_stored("sub_notify"));
}

/// A delivery whose retire fails leaves its claimed record behind until the
/// binding pass. The notified turn and every later one must not wait on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_notified_turn_outlasting_a_failed_retire_ends_the_exchange() {
    let stack = Stack::new().await;
    park(&stack, &notify_binding("sub_notify"));
    stack.store.lock().unwrap().fail_binding_delete = true;

    let result = deliver_notification(&stack).await;

    assert!(result.delivered, "{result:?}");
    let lingering = stack
        .store
        .lock()
        .unwrap()
        .get("harness_binding", "sub_notify");
    assert_eq!(lingering["fires"], 1, "{lingering}");
    assert!(lingering["claimed_at"].is_i64(), "{lingering}");
    assert!(!stack.deps.deliveries.contains("sub_notify"));
    let notified = status(&stack).await;
    assert_eq!(notified.status, harness::types::turn::TurnStatus::Running);
    let turn_id = notified.turn_id.expect("the notified turn");
    assert_ne!(turn_id, "t_parked");

    harness::turn_loop::fail_turn(&stack.deps, "s_owner", &turn_id, "boom")
        .await
        .unwrap();

    let turn = stored_turn(&stack);
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(!status(&stack).await.observing);
    assert!(
        stack.binding_stored("sub_notify"),
        "the record outlived the seed"
    );
}

/// The race the claim guards against: a turn that started before the claim
/// still finalizes parked while its observer's notification is being delivered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_that_predates_the_claim_stays_parked_on_it() {
    let stack = Stack::new().await;
    let mut observer = notify_binding("sub_notify");
    observer.fires = 1;
    observer.claimed_at = Some(AgentMessage::now_ms());
    stack.insert_binding(&observer);
    stack.store.lock().unwrap().put(
        "harness_turn",
        "s_owner",
        json!({
            "session_id": "s_owner", "turn_id": "t_running", "status": "running",
            "step": 1, "turn_count": 1, "depth": 0,
            "options": { "model": "fake", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        }),
    );

    harness::turn_loop::fail_turn(&stack.deps, "s_owner", "t_running", "boom")
        .await
        .unwrap();

    let turn = stored_turn(&stack);
    assert_eq!(turn["status"], "failed", "{turn}");
    assert!(turn.get("exchange_finished").is_none(), "{turn}");
    assert!(status(&stack).await.observing);
}

/// A message enqueued while a turn fails, after its first drain, is collected
/// by the sweep after the terminal write. The failed turn is then progress: it
/// is rewritten as continuing, not as the exchange's end, and the message
/// reseeds the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_message_queued_as_a_turn_fails_keeps_the_exchange_going() {
    let stack = Stack::new().await;
    let row = json!({
        "id": "q_late", "session_id": "s_owner", "entry_id": "e_late", "queued_at": 1,
        "message": AgentMessage::user_text("[notification] late"),
    });
    {
        let mut store = stack.store.lock().unwrap();
        store.queue_on_failed_write = Some(("s_owner:q_late".into(), row));
        store.put(
            "harness_turn",
            "s_owner",
            json!({
                "session_id": "s_owner", "turn_id": "t_running", "status": "running",
                "step": 1, "turn_count": 1, "depth": 0,
                "options": { "model": "fake", "max_turns": 16 },
                "created_at": 1, "updated_at": 1
            }),
        );
    }

    harness::turn_loop::fail_turn(&stack.deps, "s_owner", "t_running", "boom")
        .await
        .unwrap();

    let store = stack.store.lock().unwrap();
    let failed = store
        .calls
        .iter()
        .filter(|(f, data, _)| {
            f.ends_with("state::set")
                && data["scope"] == "harness_turn"
                && data["value"]["turn_id"] == "t_running"
        })
        .map(|(_, data, _)| &data["value"])
        .next_back()
        .expect("the failed turn is written");
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(failed["continues"], true, "{failed}");
    assert!(failed.get("exchange_finished").is_none(), "{failed}");
    assert!(store.appended("e_late"));
    let turn = store.get("harness_turn", "s_owner");
    assert_eq!(turn["status"], "running", "the message reseeds: {turn}");
    assert_ne!(turn["turn_id"], "t_running", "{turn}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_worker_disconnect_event_redrives_an_orphaned_turn() {
    let stack = Stack::new().await;
    stack.store.lock().unwrap().put(
        "harness_turn",
        "s_orphan",
        json!({
            "session_id": "s_orphan", "turn_id": "t_orphan", "status": "running",
            "step": 3, "turn_count": 0, "depth": 0,
            "options": { "model": "fake", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        }),
    );
    harness::engine_events::register(&stack.deps);
    tokio::spawn(harness::inflight::serve(stack.deps.clone()));

    let enqueued = |store: &Store| {
        store.calls.iter().any(|(f, data, action)| {
            f == "harness::turn"
                && action["type"] == "enqueue"
                && data["session_id"] == "s_orphan"
                && data["step"] == 3
        })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !enqueued(&stack.store.lock().unwrap()),
        "nothing re-drives without an event"
    );

    // The engine calls `engine::on-workers-changed` and activates the
    // harness's observer with the `Observed` envelope, the event as its
    // output (`capture: [output]`): the worker that held the turn's step
    // went away.
    stack
        .push
        .send(json!({
            "type": "invokefunction",
            "invocation_id": "6f1c1a52-7c1e-4b8e-9d0a-2f3c4b5a6d7e",
            "function_id": harness::engine_events::ENGINE_CHANGE_FN_ID,
            "data": {
                "observer_id": "engine-change",
                "activation_id": "act-1",
                "function_id": "engine::on-workers-changed",
                "invocation_id": "inv-1",
                "status": "success",
                "started_at_ms": 1,
                "duration_ms": 0.5,
                "output": { "event": "worker_disconnected", "worker_id": "w-gone" },
            },
            "activation": { "observer_id": "engine-change", "activation_id": "act-1" },
        }))
        .unwrap();

    stack.wait_for("the re-driven step", enqueued).await;
    stack
        .wait_for("the restarted redrive window", |store| {
            store.get("harness_turn", "s_orphan")["updated_at"]
                .as_i64()
                .is_some_and(|at| at > 1)
        })
        .await;
}

/// The observer fires while its owner's turn still runs: the delivery claims it
/// after that turn began, queues it into the turn instead of seeding one, and
/// fails to retire it. The turn takes the notification through its in-step drain, so
/// the lingering claimed record must not park it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_running_turn_that_drained_its_notification_ends_the_exchange() {
    let stack = Stack::new().await;
    stack.insert_binding(&notify_binding("sub_notify"));
    {
        let mut store = stack.store.lock().unwrap();
        store.put(
            "harness_turn",
            "s_owner",
            json!({
                "session_id": "s_owner", "turn_id": "t_running", "status": "running",
                "step": 1, "turn_count": 1, "depth": 0,
                "options": { "model": "fake", "max_turns": 16 },
                "created_at": 1, "updated_at": 1
            }),
        );
        store.fail_binding_delete = true;
    }

    let result = deliver_notification(&stack).await;
    assert!(result.delivered, "{result:?}");
    assert_eq!(
        stored_turn(&stack)["turn_id"],
        "t_running",
        "queued, not seeded"
    );

    // The step drains the notification, then errors on the mock's missing context
    // RPCs; the turn fails from its stored record, as a step error does.
    let payload = harness::turn_loop::TurnStepPayload {
        session_id: "s_owner".into(),
        turn_id: "t_running".into(),
        step: 1,
        message_preview: None,
        depth: 0,
    };
    let step = harness::turn_loop::run_step(&stack.deps, payload).await;
    assert!(step.is_err(), "{step:?}");
    harness::turn_loop::fail_turn(&stack.deps, "s_owner", "t_running", "step error")
        .await
        .unwrap();

    let turn = stored_turn(&stack);
    assert_eq!(turn["turn_id"], "t_running", "{turn}");
    assert_eq!(turn["status"], "failed", "{turn}");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(!status(&stack).await.observing);
    assert_eq!(turn["fired_observers"], json!(["sub_notify"]), "{turn}");
    assert!(
        stack
            .store
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(function, data, _)| {
                function == "session::append" && data["entry_id"] == "e_fire_sub_notify_1"
            }),
        "the step drained the notification"
    );
    assert!(
        stack.binding_stored("sub_notify"),
        "the record outlived the drain"
    );
}

/// The observer fires while its owner's turn waits on its functions: the delivery
/// appends it straight into the transcript and merges it into that turn, which
/// reads it when it resumes. The lingering claimed record must not park it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_a_notification_merged_into_ends_the_exchange() {
    let stack = Stack::new().await;
    stack.insert_binding(&notify_binding("sub_notify"));
    {
        let mut store = stack.store.lock().unwrap();
        store.put(
            "harness_turn",
            "s_owner",
            json!({
                "session_id": "s_owner", "turn_id": "t_waiting",
                "status": "awaiting_functions",
                "step": 1, "turn_count": 1, "depth": 0,
                "options": { "model": "fake", "max_turns": 16 },
                "created_at": 1, "updated_at": 1
            }),
        );
        store.fail_binding_delete = true;
    }

    let result = deliver_notification(&stack).await;
    assert!(result.delivered, "{result:?}");
    assert!(
        stack
            .store
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(function, data, _)| {
                function == "session::append" && data["entry_id"] == "e_fire_sub_notify_1"
            }),
        "appended, not queued"
    );
    assert_eq!(stored_turn(&stack)["turn_id"], "t_waiting", "merged");

    harness::turn_loop::fail_turn(&stack.deps, "s_owner", "t_waiting", "step error")
        .await
        .unwrap();

    let turn = stored_turn(&stack);
    assert_eq!(turn["status"], "failed", "{turn}");
    assert_eq!(turn["exchange_finished"], true, "{turn}");
    assert!(!status(&stack).await.observing);
    assert_eq!(turn["fired_observers"], json!(["sub_notify"]), "{turn}");
    assert!(
        stack.binding_stored("sub_notify"),
        "the record outlived the delivery"
    );
}

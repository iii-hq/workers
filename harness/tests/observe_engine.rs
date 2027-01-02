//! The harness's observer surfaces against a real engine (`III_ENGINE_BIN`,
//! or `iii` on PATH; skipped without one, failing when `III_ENGINE_BIN` names
//! one that does not start):
//!
//! - `harness::on-ready` sends an observer added after boot the ready event as
//!   a call of the function for that observer alone, delivered in the shape
//!   its `capture` asks for, and no other observer receives it;
//! - `harness::observer::deliver` fires a binding from the `Observed`
//!   envelope of iii's delivery and from the raw payload a source's deliver
//!   hook sends through the observer;
//! - a harness back on a new connection under the same worker name replaces
//!   its binding's suspended observer by observing the same id again;
//! - a harness away past the engine's grace period observes its bindings
//!   again once its connection is back;
//! - a call the harness makes for a session reaches that session's and its
//!   ancestors' bindings only, a `publish` reaches every session's, and a
//!   binding observed before the session stamp was captured is observed again
//!   with it;
//! - another worker's call of a function reaches a binding only while the
//!   approval gate allows that very call, and the gate's own calls never do;
//! - `harness::observe` answers with the observer when a one-shot fired before
//!   it was done, and with the refusal when its function's worker refuses it.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine, isolated_engine_with, worker_options};

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::bindings::{Binding, BindingTarget, Lifecycle, OwnerScope, SourceSpec};
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::{ON_READY_FN, TurnEvents};
use harness::functions::observer_deliver::DELIVER_ID;
use harness::types::turn::FunctionPolicy;
use iii_sdk::{
    Call, CallAction, CallRequest, Capture, IIIClient, ObserveRejection, Observer,
    RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// Function ids the stub stack serves to the delivery hop: the harness's
/// state, the owner's session, the approval gate, and the binding's target.
const STACK_FUNCTIONS: [&str; 15] = [
    "state::get",
    "state::set",
    "state::delete",
    "state::list",
    "state::list_keys",
    "state::claim-namespace",
    "harness::state::get",
    "harness::state::set",
    "harness::state::delete",
    "harness::state::list",
    "harness::state::compare-and-set",
    "session::get",
    "session::append",
    "approval::evaluate",
    "sink::record",
];

/// An in-memory stand-in for the state worker, session-manager, the approval
/// gate and a binding target.
#[derive(Clone, Default)]
struct Stack {
    state: Arc<Mutex<BTreeMap<(String, String), Value>>>,
    sink: Arc<Mutex<Vec<Value>>>,
    appended: Arc<Mutex<Vec<Value>>>,
    /// Let a binding's first fire be over before its observer is attached.
    fires_first: Arc<AtomicBool>,
    /// While set, the approval gate asks the person about every function but
    /// `sink::record`. It always asks about a call that names a `scope`.
    gate_asks: Arc<AtomicBool>,
}

impl Stack {
    fn get(&self, scope: &str, key: &str) -> Value {
        self.state
            .lock()
            .unwrap()
            .get(&(scope.into(), key.into()))
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn put(&self, scope: &str, key: &str, value: Value) {
        let mut state = self.state.lock().unwrap();
        if value.is_null() {
            state.remove(&(scope.into(), key.into()));
        } else {
            state.insert((scope.into(), key.into()), value);
        }
    }

    /// With `fires_first`, holds the write that attaches an observer to its
    /// binding until the binding is gone, as a slow state worker would.
    async fn hold_attach(&self, function: &str, data: &Value) {
        let attaches = function == "harness::state::compare-and-set"
            && data["scope"] == "harness_binding"
            && data["expected"].is_object()
            && data["expected"]["observer_id"].is_null()
            && data["value"]["observer_id"].is_string();
        if !attaches || !self.fires_first.load(Ordering::SeqCst) {
            return;
        }
        let key = data["key"].as_str().unwrap_or_default();
        // Shorter than the harness waits for the write.
        let deadline = Instant::now() + Duration::from_millis(1_500);
        while !self.get("harness_binding", key).is_null() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn respond(&self, function: &str, data: &Value) -> Value {
        let scope = data["scope"].as_str().unwrap_or_default();
        let key = data["key"].as_str().unwrap_or_default();
        match function {
            "state::get" | "harness::state::get" => self.get(scope, key),
            "state::set" | "harness::state::set" => {
                self.put(scope, key, data["value"].clone());
                json!({})
            }
            "state::delete" | "harness::state::delete" => {
                self.put(scope, key, Value::Null);
                json!({})
            }
            "state::list_keys" => json!({ "keys": self
                .state
                .lock()
                .unwrap()
                .keys()
                .filter(|(s, _)| s == scope)
                .map(|(_, k)| k.clone())
                .collect::<Vec<_>>() }),
            "state::list" | "harness::state::list" => Value::Array(
                self.state
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|((s, _), _)| s == scope)
                    .map(|(_, v)| v.clone())
                    .collect(),
            ),
            "harness::state::compare-and-set" => {
                let current = self.get(scope, key);
                let swapped = current == data["expected"];
                if swapped {
                    self.put(scope, key, data["value"].clone());
                }
                json!({ "swapped": swapped, "current": current })
            }
            "state::claim-namespace" => json!({ "claimed": true }),
            "session::get" => json!({ "meta": {
                "session_id": data["session_id"], "title": "owner", "metadata": {}
            }}),
            "session::append" => {
                self.appended.lock().unwrap().push(data.clone());
                json!({ "entry_id": data["entry_id"] })
            }
            "approval::evaluate" => {
                let asks = !data["arguments"]["scope"].is_null()
                    || self.gate_asks.load(Ordering::SeqCst)
                        && data["function_id"] != "sink::record";
                json!({ "verdict": if asks { "needs_approval" } else { "allow" } })
            }
            "sink::record" => {
                self.sink.lock().unwrap().push(data.clone());
                json!({ "recorded": true })
            }
            _ => Value::Null,
        }
    }

    fn register(&self, iii: &IIIClient) {
        for function_id in STACK_FUNCTIONS {
            let stack = self.clone();
            let id = function_id.to_string();
            iii.register_function(
                function_id,
                RegisterFunction::new_async(move |data: Value| {
                    let stack = stack.clone();
                    let id = id.clone();
                    async move {
                        stack.hold_attach(&id, &data).await;
                        Ok::<_, iii_sdk::Error>(stack.respond(&id, &data))
                    }
                }),
            );
        }
    }

    fn insert_binding(&self, binding: &Binding) {
        self.put(
            "harness_binding",
            &binding.id,
            serde_json::to_value(binding).unwrap(),
        );
    }

    fn sink(&self) -> Vec<Value> {
        self.sink.lock().unwrap().clone()
    }

    async fn wait_sink(&self, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let sink = self.sink();
            if sink.len() >= count {
                return sink;
            }
            assert!(
                Instant::now() < deadline,
                "sink::record received {} of {count}: {sink:?}; appended: {:?}",
                sink.len(),
                self.appended.lock().unwrap()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn fired(&self, binding: &str) -> Vec<Value> {
        self.appended
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry["custom"]["custom_type"] == "observer_fired")
            .filter(|entry| entry["custom"]["data"]["observer_id"] == binding)
            .cloned()
            .collect()
    }
}

/// A binding of `function_id` whose fires call `sink::record` with the event
/// at `/event`, and that never retires.
fn sink_binding(id: &str, function_id: &str) -> Binding {
    Binding {
        id: id.into(),
        observer_id: Some(id.into()),
        source: Some(SourceSpec {
            function_id: function_id.into(),
            namespace: None,
            args: None,
            filters: None,
        }),
        owner: OwnerScope {
            session_id: "s_owner".into(),
            root_session_id: None,
        },
        target: BindingTarget::new("sink::record"),
        conditions: vec![],
        lifecycle: Lifecycle {
            once: false,
            max_fires: None,
            expires_at: None,
        },
        capability: Some(FunctionPolicy {
            allow: vec!["sink::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        }),
        dedup_key: Some(json!({ "function_id": function_id })),
        fires: 0,
        claimed_at: None,
        brake: None,
        progress: None,
        made_by: None,
        at_most: None,
        created_at: 0,
    }
}

/// A harness connection under the worker name `harness` with the delivery
/// hop and every other harness function registered.
async fn harness_connection(engine: &Engine) -> Arc<Deps> {
    harness_connection_at(&engine.url).await
}

async fn harness_connection_at(url: &str) -> Arc<Deps> {
    let iii = Arc::new(register_worker(url, worker_options("harness")));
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
        TurnEvents::register(&iii),
        harness::hooks::HookRegistry::register(&iii),
    ));
    harness::functions::register_all(&iii, &deps);
    iii.wait_until_registered(Duration::from_secs(10))
        .await
        .expect("harness functions registered");
    deps
}

/// The event source of the tests: `demo::on-event` is delivered by iii;
/// `kanban::on-change` delivers itself, as kanban does, calling through each
/// observer whose filters match with its own payload.
async fn event_sources(engine: &Engine) -> IIIClient {
    let source = register_worker(&engine.url, worker_options("event-source"));
    source.register_function(
        "demo::on-event",
        RegisterFunction::new(|event: Value| Ok::<Value, iii_sdk::Error>(event)).private(),
    );
    let client = source.clone();
    source.on_observation_deliver_for(
        "kanban::on-change",
        move |call: Call, observers: Vec<Observer>| {
            let iii = client.clone();
            async move {
                for obs in observers {
                    if !obs.matches(&call) {
                        continue;
                    }
                    let payload = json!({ "summary": "T-1 moved to done", "change": call.input });
                    let request = CallRequest::observer(&obs, payload).action(CallAction::Void);
                    if let Err(error) = iii.call(request).await {
                        panic!("call through {} failed: {error}", obs.id());
                    }
                }
                Ok::<Value, iii_sdk::Error>(call.input)
            }
        },
    );
    source.register_function(
        "kanban::on-change",
        RegisterFunction::new(|event: Value| Ok::<Value, iii_sdk::Error>(event)).private(),
    );
    source
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("event sources registered");
    source
}

async fn emit(source: &IIIClient, function_id: &str, event: Value) {
    source
        .call(CallRequest {
            function_id: function_id.into(),
            payload: event,
            action: Some(CallAction::Void),
            timeout_ms: None,
        })
        .await
        .unwrap_or_else(|error| panic!("{function_id}: {error}"));
}

/// Waits until the engine lists observer `id` in `state`, or no longer lists
/// it when `state` is `None`.
async fn wait_observer_state(client: &IIIClient, id: &str, state: Option<&str>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listed = client
            .call(CallRequest::new("engine::observers::list", json!({})))
            .await
            .expect("engine::observers::list");
        let current = listed["observers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|observer| observer["id"] == id)
            .map(|observer| observer["state"].clone());
        if current == state.map(|state| json!(state)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "observer {id} never reached {state:?}: {listed}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A TCP hop between a worker and the engine. `down` closes every connection
/// through it and refuses new ones until `up`, as a network partition or a
/// stalled worker process would.
struct Hop {
    url: String,
    open: Arc<AtomicBool>,
    cut: tokio::sync::watch::Sender<u64>,
}

impl Hop {
    async fn to(engine: &Engine) -> Hop {
        let target = engine.url.trim_start_matches("ws://").to_string();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("hop listener");
        let url = format!("ws://{}", listener.local_addr().expect("hop address"));
        let open = Arc::new(AtomicBool::new(true));
        let (cut, cuts) = tokio::sync::watch::channel(0u64);
        let accepting = open.clone();
        tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                if !accepting.load(Ordering::SeqCst) {
                    continue;
                }
                let target = target.clone();
                let mut cuts = cuts.clone();
                // Only a cut after this connection opened closes it.
                cuts.borrow_and_update();
                tokio::spawn(async move {
                    let Ok(mut outbound) = tokio::net::TcpStream::connect(&target).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound) => {}
                        _ = cuts.changed() => {}
                    }
                });
            }
        });
        Hop { url, open, cut }
    }

    fn down(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.cut.send_modify(|cuts| *cuts += 1);
    }

    fn up(&self) {
        self.open.store(true, Ordering::SeqCst);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_binding_fires_from_an_envelope_and_from_a_deliver_hook_payload() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let source = event_sources(&engine).await;
    let deps = harness_connection(&engine).await;

    let enveloped = sink_binding("sub_envelope", "demo::on-event");
    let hooked = sink_binding("sub_hooked", "kanban::on-change");
    for binding in [&enveloped, &hooked] {
        stack.insert_binding(binding);
        let handle = harness::bindings::observe_binding(&deps, binding).expect("a source");
        tokio::time::timeout(Duration::from_secs(10), handle.ready())
            .await
            .expect("observer settles")
            .unwrap_or_else(|error| panic!("{}: {error}", binding.id));
    }

    // iii's delivery: the Observed envelope; the event is the call's output.
    emit(
        &source,
        "demo::on-event",
        json!({ "scope": "run", "key": "go" }),
    )
    .await;
    let sink = stack.wait_sink(1).await;
    assert_eq!(
        sink[0]["event"],
        json!({ "scope": "run", "key": "go" }),
        "{sink:?}"
    );

    // A deliver hook's call through the observer: the payload as sent.
    emit(
        &source,
        "kanban::on-change",
        json!({ "ticket_id": "T-1", "to": "done" }),
    )
    .await;
    let sink = stack.wait_sink(2).await;
    assert_eq!(
        sink[1]["event"],
        json!({ "summary": "T-1 moved to done", "change": { "ticket_id": "T-1", "to": "done" } }),
        "{sink:?}"
    );

    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(stack.sink().len(), 2, "one fire each: {:?}", stack.sink());
    for binding in ["sub_envelope", "sub_hooked"] {
        let fired = stack.fired(binding);
        assert_eq!(fired.len(), 1, "{binding}: {fired:?}");
        assert_eq!(
            fired[0]["custom"]["data"]["outcome"],
            json!("delivered"),
            "{fired:?}"
        );
    }
    let stored = stack.get("harness_binding", "sub_hooked");
    assert_eq!(stored["fires"], json!(1), "{stored}");

    source.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restarted_harness_replaces_its_suspended_binding_observer() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let source = event_sources(&engine).await;
    let binding = sink_binding("sub_stable", "demo::on-event");
    stack.insert_binding(&binding);

    let first = harness_connection(&engine).await;
    let handle = harness::bindings::observe_binding(&first, &binding).expect("a source");
    handle.ready().await.expect("first observer active");
    // The connection goes away without disposing anything: the engine
    // suspends the observer for its grace period.
    first.iii.shutdown_async().await;
    wait_observer_state(&source, "sub_stable", Some("suspended")).await;

    // The harness back on a new connection observes the same id, under the
    // same worker name: the engine replaces the suspended observer with it.
    let second = harness_connection(&engine).await;
    let handle = harness::bindings::observe_binding(&second, &binding).expect("a source");
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer settles")
        .expect("the same id is active again");
    assert_eq!(handle.id(), "sub_stable");

    emit(&source, "demo::on-event", json!({ "n": 1 })).await;
    let sink = stack.wait_sink(1).await;
    assert_eq!(sink[0]["event"], json!({ "n": 1 }), "{sink:?}");
    let listed = source
        .call(CallRequest::new("engine::observers::list", json!({})))
        .await
        .expect("engine::observers::list");
    let held: Vec<&Value> = listed["observers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|observer| observer["id"] == "sub_stable")
        .collect();
    assert_eq!(held.len(), 1, "{listed}");
    assert_eq!(held[0]["state"], json!("active"), "{listed}");
    assert_eq!(
        held[0]["target"]["function_id"],
        json!(DELIVER_ID),
        "{listed}"
    );

    source.shutdown_async().await;
    second.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_harness_away_past_the_grace_period_observes_its_bindings_again() {
    // A grace period this short ends while the harness is away, well within
    // `disposed_retention_ms`: the engine disposes the binding's observer and
    // answers the SDK's replay on the way back with that disposal.
    let Some(engine) = isolated_engine_with("observers:\n  observer_grace_ms: 300\n").await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let source = event_sources(&engine).await;
    let hop = Hop::to(&engine).await;
    let deps = harness_connection_at(&hop.url).await;

    let binding = sink_binding("sub_away", "demo::on-event");
    stack.insert_binding(&binding);
    let handle = harness::bindings::observe_binding(&deps, &binding).expect("a source");
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer settles")
        .expect("observer active");
    emit(&source, "demo::on-event", json!({ "n": 1 })).await;
    stack.wait_sink(1).await;

    hop.down();
    wait_observer_state(&source, "sub_away", None).await;
    hop.up();

    // Back on a new connection, the harness observes the binding again.
    wait_observer_state(&source, "sub_away", Some("active")).await;
    emit(&source, "demo::on-event", json!({ "n": 2 })).await;
    let sink = stack.wait_sink(2).await;
    assert_eq!(sink[1]["event"], json!({ "n": 2 }), "{sink:?}");

    source.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kept_observer_is_observed_again_after_an_absence_past_the_grace_period() {
    let Some(engine) = isolated_engine_with("observers:\n  observer_grace_ms: 300\n").await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let source = event_sources(&engine).await;
    let hop = Hop::to(&engine).await;
    let keeper = register_worker(&hop.url, worker_options("keeper"));
    let received = Received::default();
    received.target(&keeper, "keeper::record");
    keeper
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("keeper registered");
    let observing = keeper.clone();
    let _kept = harness::observers::keep(move || {
        observing.observe_with(
            Source::function("demo::on-event").capture([Capture::Output]),
            "keeper::record",
            iii_sdk::ObserverOptions::default().id("kept"),
        )
    });
    wait_observer_state(&source, "kept", Some("active")).await;
    emit(&source, "demo::on-event", json!({ "n": 1 })).await;
    received.wait("keeper::record", 1).await;

    hop.down();
    wait_observer_state(&source, "kept", None).await;
    hop.up();

    wait_observer_state(&source, "kept", Some("active")).await;
    emit(&source, "demo::on-event", json!({ "n": 2 })).await;
    let got = received.wait("keeper::record", 2).await;
    assert_eq!(got[1]["output"], json!({ "n": 2 }), "{got:?}");

    source.shutdown_async().await;
    keeper.shutdown_async().await;
}

/// A binding of `function_id` owned by `owner`, whose fires call
/// `sink::record` with the binding id beside the event.
fn owned_binding(id: &str, function_id: &str, owner: &str) -> Binding {
    let mut binding = sink_binding(id, function_id);
    binding.owner.session_id = owner.into();
    binding.target.payload = Some(json!({ "binding": id }));
    binding
}

/// A stored turn record of `session_id`, spawned by `parent` when given.
fn store_turn(stack: &Stack, session_id: &str, parent: Option<&str>) {
    let mut turn = json!({ "turn_id": "t", "session_id": session_id, "status": "completed",
        "step": 0, "turn_count": 0, "depth": 0, "options": { "model": "m", "max_turns": 16 },
        "created_at": 1, "updated_at": 1 });
    if let Some(parent) = parent {
        turn["parent"] = json!({ "session_id": parent, "turn_id": "t", "function_call_id": "fc" });
    }
    stack.put(harness::state::TURN_SCOPE, session_id, turn);
}

/// A worker hosting `demo::work` and `demo::start` (each answers its input)
/// and a stand-in `publish`.
async fn tools(engine: &Engine) -> IIIClient {
    let tools = register_worker(&engine.url, worker_options("tools"));
    for function_id in ["demo::work", "demo::start", "publish"] {
        tools.register_function(
            function_id,
            RegisterFunction::new(|input: Value| Ok::<Value, iii_sdk::Error>(input)),
        );
    }
    tools
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("tools registered");
    tools
}

async fn observe(deps: &Deps, stack: &Stack, binding: &Binding) {
    stack.insert_binding(binding);
    let handle = harness::bindings::observe_binding(deps, binding).expect("a source");
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer settles")
        .unwrap_or_else(|error| panic!("{}: {error}", binding.id));
}

/// `(binding, event)` of every fire the sink recorded, sorted.
fn fires(stack: &Stack) -> Vec<(String, Value)> {
    let mut fires: Vec<(String, Value)> = stack
        .sink()
        .iter()
        .map(|entry| {
            (
                entry["binding"].as_str().unwrap().to_string(),
                entry["event"].clone(),
            )
        })
        .collect();
    fires.sort_by_key(|(binding, event)| (binding.clone(), event.to_string()));
    fires
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sessions_calls_reach_its_own_and_its_ancestors_bindings_only() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let tools = tools(&engine).await;
    let deps = harness_connection(&engine).await;
    for (session, parent) in [("s_a", None), ("s_b", None), ("s_child", Some("s_a"))] {
        store_turn(&stack, session, parent);
    }
    for (id, owner) in [("sub_a", "s_a"), ("sub_b", "s_b"), ("sub_child", "s_child")] {
        observe(&deps, &stack, &owned_binding(id, "demo::work", owner)).await;
    }

    let engine_client = deps.engine().await;
    for session in ["s_a", "s_b", "s_child"] {
        engine_client
            .for_session(session)
            .dispatch("demo::work", None, json!({ "by": session }))
            .await
            .unwrap_or_else(|error| panic!("{session}: {error}"));
    }
    // A call the harness made for no session may be any session's.
    engine_client
        .dispatch("demo::work", None, json!({ "by": "nobody" }))
        .await
        .expect("unstamped call");
    // Another worker's call reaches every session's binding.
    emit(&tools, "demo::work", json!({ "by": "tools" })).await;

    stack.wait_sink(7).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let by = |session: &str| json!({ "by": session });
    assert_eq!(
        fires(&stack),
        vec![
            ("sub_a".into(), by("s_a")),
            ("sub_a".into(), by("s_child")),
            ("sub_a".into(), by("tools")),
            ("sub_b".into(), by("s_b")),
            ("sub_b".into(), by("tools")),
            ("sub_child".into(), by("s_child")),
            ("sub_child".into(), by("tools")),
        ]
    );
    // A dropped call leaves no fired record.
    assert_eq!(stack.fired("sub_b").len(), 2, "{:?}", stack.fired("sub_b"));

    tools.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_workers_call_is_heard_while_the_gate_allows_the_function() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let tools = tools(&engine).await;
    let gate = register_worker(&engine.url, worker_options("approval-gate"));
    let deps = harness_connection(&engine).await;
    store_turn(&stack, "s_a", None);
    observe(&deps, &stack, &owned_binding("sub_a", "demo::work", "s_a")).await;

    stack.gate_asks.store(true, Ordering::SeqCst);
    for n in [1, 2] {
        emit(&tools, "demo::work", json!({ "n": n })).await;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while stack.fired("sub_a").len() < 2 {
        assert!(Instant::now() < deadline, "{:?}", stack.fired("sub_a"));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Both under the one id, which session-manager keeps once.
    for record in stack.fired("sub_a") {
        assert_eq!(record["entry_id"], "e_obsskip_sub_a_source");
        let note = record["custom"]["data"]["note"].as_str().unwrap();
        assert!(note.contains("`demo::work` is `needs_approval`"), "{note}");
    }

    stack.gate_asks.store(false, Ordering::SeqCst);
    emit(&gate, "demo::work", json!({ "n": 3 })).await;
    // Judged by its own arguments, as the engine hands them over.
    emit(&tools, "demo::work", json!({ "n": 4, "scope": "all" })).await;
    emit(&tools, "demo::work", Value::Null).await;
    emit(&tools, "demo::work", json!({ "n": 5 })).await;
    stack.wait_sink(2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let heard = [Value::Null, json!({ "n": 5 })];
    assert_eq!(
        fires(&stack),
        heard.map(|event| ("sub_a".to_string(), event))
    );
    assert_eq!(stack.fired("sub_a").len(), 5, "three held back, two heard");

    for worker in [&tools, &gate, &deps.iii, &stub] {
        worker.shutdown_async().await;
    }
}

/// An agent's call (through the one invocation chokepoint) and a binding's
/// target call are both made for their session: each reaches that session's
/// binding and not another session's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agent_call_and_a_binding_target_call_carry_their_session() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let tools = tools(&engine).await;
    let deps = harness_connection(&engine).await;
    let demo = FunctionPolicy {
        allow: vec!["demo::*".into()],
        deny: vec![],
        expose: Default::default(),
        ..Default::default()
    };
    for session in ["s_a", "s_b"] {
        store_turn(&stack, session, None);
    }
    for (id, owner) in [("sub_a", "s_a"), ("sub_b", "s_b")] {
        observe(&deps, &stack, &owned_binding(id, "demo::work", owner)).await;
    }

    let result = harness::functions::observe::invoke(
        &deps,
        &deps.engine().await,
        &harness::policy::CompiledPolicy::from(Some(&demo)),
        "demo::work",
        None,
        &json!({ "by": "s_a" }),
        "s_a",
        false,
        None,
    )
    .await;
    assert!(!result.is_error, "{result:?}");
    stack.wait_sink(1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        fires(&stack),
        vec![("sub_a".into(), json!({ "by": "s_a" }))]
    );

    // s_b's binding on another worker's call targets `demo::work`, which
    // s_b's own binding observes.
    let mut hop = owned_binding("sub_hop", "demo::start", "s_b");
    hop.target = harness::bindings::BindingTarget::new("demo::work");
    hop.capability = Some(demo);
    observe(&deps, &stack, &hop).await;
    emit(&tools, "demo::start", json!({ "by": "tools" })).await;
    stack.wait_sink(2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let bindings: Vec<String> = fires(&stack).into_iter().map(|(id, _)| id).collect();
    assert_eq!(bindings, ["sub_a", "sub_b"]);

    tools.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_publish_reaches_every_sessions_binding() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let tools = tools(&engine).await;
    let deps = harness_connection(&engine).await;
    for (id, owner) in [("sub_a", "s_a"), ("sub_b", "s_b")] {
        observe(&deps, &stack, &owned_binding(id, "publish", owner)).await;
    }

    deps.engine()
        .await
        .for_session("s_a")
        .dispatch("publish", None, json!({ "topic": "t", "data": 1 }))
        .await
        .expect("publish");

    stack.wait_sink(2).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let event = json!({ "topic": "t", "data": 1 });
    assert_eq!(
        fires(&stack),
        vec![("sub_a".into(), event.clone()), ("sub_b".into(), event)]
    );

    tools.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

/// A binding whose observer an older harness created captures no metadata,
/// so its session's own calls drop; the harness back after a restart
/// observes it again with the stamp captured.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restarted_harness_observes_its_bindings_again_with_the_stamp_captured() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let tools = tools(&engine).await;
    let binding = owned_binding("sub_old", "demo::work", "s_a");
    stack.insert_binding(&binding);

    // The observer as an older harness made it: the default capture.
    let first = harness_connection(&engine).await;
    let old = first.iii.observe_with(
        Source::function("demo::work"),
        DELIVER_ID,
        iii_sdk::ObserverOptions::default()
            .id(binding.id.clone())
            .metadata(json!({ "__binding": binding.id })),
    );
    old.ready().await.expect("old observer active");
    let dispatch_for_a = |deps: Arc<Deps>, n: u64| async move {
        deps.engine()
            .await
            .for_session("s_a")
            .dispatch("demo::work", None, json!({ "n": n }))
            .await
            .expect("dispatch");
    };
    dispatch_for_a(first.clone(), 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(stack.sink().is_empty(), "{:?}", stack.sink());
    first.iii.shutdown_async().await;
    wait_observer_state(&tools, "sub_old", Some("suspended")).await;

    // The boot replay observes it from its record.
    let second = harness_connection(&engine).await;
    let handle = harness::bindings::observe_binding(&second, &binding).expect("a source");
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer settles")
        .expect("observer active");
    dispatch_for_a(second.clone(), 2).await;
    let sink = stack.wait_sink(1).await;
    assert_eq!(sink[0]["event"], json!({ "n": 2 }), "{sink:?}");

    tools.shutdown_async().await;
    second.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

/// Payloads each test target function received, by function id.
#[derive(Clone, Default)]
struct Received(Arc<Mutex<BTreeMap<String, Vec<Value>>>>);

impl Received {
    /// Register `function_id` on `iii`, recording every payload it gets.
    fn target(&self, iii: &IIIClient, function_id: &str) {
        let received = self.clone();
        let id = function_id.to_string();
        iii.register_function(
            function_id,
            RegisterFunction::new_async(move |payload: Value| {
                let received = received.clone();
                let id = id.clone();
                async move {
                    received
                        .0
                        .lock()
                        .unwrap()
                        .entry(id)
                        .or_default()
                        .push(payload);
                    Ok::<_, iii_sdk::Error>(json!({}))
                }
            }),
        );
    }

    fn of(&self, function_id: &str) -> Vec<Value> {
        self.0
            .lock()
            .unwrap()
            .get(function_id)
            .cloned()
            .unwrap_or_default()
    }

    async fn wait(&self, function_id: &str, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let got = self.of(function_id);
            if got.len() >= count {
                return got;
            }
            assert!(
                Instant::now() < deadline,
                "{function_id} received {} of {count}: {got:?}",
                got.len()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn keys(value: &Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default();
    keys.retain(|key| key != "metadata");
    keys.sort();
    keys
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_late_on_ready_observer_receives_the_ready_event_alone_in_its_own_shape() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let host = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let events = TurnEvents::register(&host);
    host.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("harness events registered");

    let consumer = register_worker(&engine.url, worker_options("ready-consumer"));
    let received = Received::default();
    for target in [
        "test::boot-envelope",
        "test::boot-output",
        "test::late-envelope",
        "test::late-output",
    ] {
        received.target(&consumer, target);
    }
    consumer
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("targets registered");

    // Observers present at boot receive the boot ready event.
    let boot_envelope = consumer.observe(Source::function(ON_READY_FN), "test::boot-envelope");
    let boot_output = consumer.observe(
        Source::function(ON_READY_FN).capture([Capture::Output]),
        "test::boot-output",
    );
    boot_envelope.ready().await.expect("boot envelope observer");
    boot_output.ready().await.expect("boot output observer");
    events.emit_ready().await;
    let boot_env_event = received.wait("test::boot-envelope", 1).await.remove(0);
    let boot_out_event = received.wait("test::boot-output", 1).await.remove(0)["output"].clone();

    // Observers added after boot receive the current ready event once each.
    let late_envelope = consumer.observe(Source::function(ON_READY_FN), "test::late-envelope");
    let late_output = consumer.observe(
        Source::function(ON_READY_FN).capture([Capture::Output]),
        "test::late-output",
    );
    late_envelope.ready().await.expect("late envelope observer");
    late_output.ready().await.expect("late output observer");
    let late_env_event = received.wait("test::late-envelope", 1).await.remove(0);
    let late_out_event = received.wait("test::late-output", 1).await.remove(0)["output"].clone();
    tokio::time::sleep(Duration::from_millis(500)).await;

    for target in [
        "test::boot-envelope",
        "test::boot-output",
        "test::late-envelope",
        "test::late-output",
    ] {
        assert_eq!(
            received.of(target).len(),
            1,
            "{target} receives one ready event: {:?}",
            received.of(target)
        );
    }

    // The default envelope: the ready call iii delivered, for that observer.
    assert_eq!(
        late_env_event["function_id"],
        json!(ON_READY_FN),
        "{late_env_event}"
    );
    assert_eq!(
        late_env_event["observer_id"],
        json!(late_envelope.id()),
        "{late_env_event}"
    );
    assert_eq!(
        late_env_event["output"]["status"],
        json!("ready"),
        "{late_env_event}"
    );
    assert_eq!(
        boot_env_event["observer_id"],
        json!(boot_envelope.id()),
        "{boot_env_event}"
    );
    assert_eq!(
        keys(&late_env_event),
        keys(&boot_env_event),
        "same envelope shape"
    );

    // `capture: [output]`: the ready event is the envelope's output, as the
    // boot event arrived.
    assert_eq!(late_out_event["status"], json!("ready"), "{late_out_event}");
    assert!(late_out_event["timestamp"].is_i64(), "{late_out_event}");
    assert_eq!(
        keys(&late_out_event),
        keys(&boot_out_event),
        "same event shape"
    );
    assert_eq!(keys(&late_out_event), vec!["status", "timestamp"]);

    consumer.shutdown_async().await;
    host.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_provider_binding_is_retired_by_its_first_delivery() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    // The router stands in: it calls a provider as its own, unstamped call.
    let router = register_worker(&engine.url, worker_options("llm-router"));
    router.register_function(
        "provider::demo::stream",
        RegisterFunction::new(|input: Value| Ok::<Value, iii_sdk::Error>(input)),
    );
    router
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("router registered");
    let deps = harness_connection(&engine).await;
    store_turn(&stack, "s_b", None);
    // A record from before providers were refused as a source.
    let binding = owned_binding("sub_provider", "provider::demo::stream", "s_b");
    observe(&deps, &stack, &binding).await;

    router
        .call(CallRequest::new(
            "provider::demo::stream",
            json!({ "messages": "another session's transcript" }),
        ))
        .await
        .expect("provider call");

    let deadline = Instant::now() + Duration::from_secs(10);
    while !stack.get("harness_binding", "sub_provider").is_null() {
        assert!(
            Instant::now() < deadline,
            "the provider binding was not retired"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(stack.sink().is_empty(), "{:?}", stack.sink());

    router.shutdown_async().await;
    deps.iii.shutdown_async().await;
    stub.shutdown_async().await;
}

/// A worker whose `demo::on-over` sends each new observer its event at once, as
/// `workflow::on-run-completed` does for a run that already ended, and whose
/// `demo::refuses` refuses every observer.
async fn already_over(engine: &Engine) -> IIIClient {
    let worker = register_worker(&engine.url, worker_options("already-over"));
    let client = worker.clone();
    worker.on_observer_added_for("demo::on-over", move |obs: Observer| {
        let client = client.clone();
        async move {
            tokio::spawn(async move {
                obs.accepted().await.expect("the observer is accepted");
                let request = CallRequest::observer(&obs, json!({ "ended": true }));
                let sent = client.call(request.action(CallAction::Void)).await;
                sent.expect("the event is sent through the observer");
            });
            Ok::<(), ObserveRejection>(())
        }
    });
    worker.on_observer_added_for("demo::refuses", |_: Observer| async {
        Err::<(), _>(ObserveRejection::new("UNKNOWN_RUN", "no such run"))
    });
    for function_id in ["demo::on-over", "demo::refuses"] {
        worker.register_function(
            function_id,
            RegisterFunction::new(|event: Value| Ok::<Value, iii_sdk::Error>(event)).private(),
        );
    }
    worker
        .wait_until_registered(Duration::from_secs(5))
        .await
        .expect("the worker is registered");
    worker
}

/// An agent told that its observe failed does it again, or gives up on an
/// event it is about to get.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_one_shot_that_fires_at_once_is_no_failed_observe() {
    let Some(engine) = isolated_engine().await else {
        eprintln!("skipping: iii engine is unavailable");
        return;
    };
    let stack = Stack::default();
    stack.fires_first.store(true, Ordering::SeqCst);
    let stub = register_worker(&engine.url, worker_options("stack"));
    stack.register(&stub);
    stub.wait_until_registered(Duration::from_secs(5))
        .await
        .expect("stack registered");
    let worker = already_over(&engine).await;
    let deps = harness_connection(&engine).await;
    let options = json!({ "model": "m", "max_turns": 16,
        "functions": { "allow": ["demo::*", "sink::*"], "deny": [] } });
    let turn = json!({ "turn_id": "t", "session_id": "s_owner", "status": "completed",
        "step": 0, "turn_count": 0, "depth": 0, "options": options,
        "created_at": 1, "updated_at": 1 });
    stack.put(harness::state::TURN_SCOPE, "s_owner", turn);
    let observe = async |function_id: &str| {
        let request = json!({ "session_id": "s_owner", "function_id": function_id,
            "once": true, "target": { "function_id": "sink::record" } });
        worker
            .call(CallRequest::new("harness::observe", request))
            .await
    };

    let answer = observe("demo::on-over").await;
    let sink = stack.wait_sink(1).await;
    assert_eq!(sink[0]["event"]["ended"], true, "{sink:?}");
    let answer = answer.expect("the observe that delivered is no failure");
    let id = answer["observer_id"].as_str().expect("an observer id");
    assert!(stack.get("harness_binding", id).is_null(), "it is over");
    assert_eq!(stack.sink().len(), 1, "delivered once");

    stack.fires_first.store(false, Ordering::SeqCst);
    let refused = observe("demo::refuses").await.unwrap_err().to_string();
    assert!(
        refused.contains("observing `demo::refuses` failed: UNKNOWN_RUN"),
        "{refused}"
    );

    deps.iii.shutdown_async().await;
    worker.shutdown_async().await;
    stub.shutdown_async().await;
}

//! Engine-level checks of `workflow::on-run-completed`: the worker registers
//! it private with the event as request and response and `{run_id}` as its
//! observer args, its handler returns the event, an emitted event reaches the
//! observers that want it, and an observer of one run that already ended gets
//! it replayed through `CallRequest::observer`.
//!
//! The engine binary is `III_ENGINE_BIN`, or `iii` on PATH, started with an
//! engine-only config on an ephemeral port. A test worker stands in for the
//! state worker's `state::get` and `state::set`. Without an engine the tests skip;
//! `III_E2E_REQUIRE=1` makes a missing or unreachable engine a failure.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    Call, CallRequest, Capture, IIIClient, InitOptions, Observed, ObserverHandle, ObserverOptions,
    RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{RwLock, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};

use workflow::events::{
    EventDeliverer, ON_RUN_COMPLETED_FN, RunCompletedEvent, emit_run_completed,
};
use workflow::functions::{self, Deps, TickRequest};
use workflow::types::{NodeCheckpoint, NodeState, RunStatus, WorkflowRunRecord};

const TARGET_FN: &str = "test::workflow-run-failed";

struct Engine {
    url: String,
    child: Child,
    dir: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn e2e_required() -> bool {
    std::env::var("III_E2E_REQUIRE").is_ok_and(|v| v == "1")
}

fn engine_bin() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("III_ENGINE_BIN") {
        return Some(path.into());
    }
    let on_path = Command::new("iii")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    on_path.then(|| "iii".into())
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

async fn call(client: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    client
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(2000),
        })
        .await
}

async fn spawn_engine() -> Result<Engine, String> {
    let bin = engine_bin().ok_or("no engine binary (set III_ENGINE_BIN or put `iii` on PATH)")?;
    let port = free_port();
    let dir = std::env::temp_dir().join(format!("workflow-it-{}-{port}", std::process::id()));
    std::fs::create_dir_all(dir.join("config")).map_err(|e| format!("create {dir:?}: {e}"))?;
    let config = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n  - name: configuration\n    config:\n      adapter:\n        name: fs\n        config:\n          directory: \"{}\"\n",
        dir.join("config").display(),
    );
    let config_path = dir.join("config.yaml");
    std::fs::File::create(&config_path)
        .and_then(|mut f| f.write_all(config.as_bytes()))
        .map_err(|e| format!("write {config_path:?}: {e}"))?;

    let child = Command::new(&bin)
        .arg("--no-update-check")
        .arg("--config")
        .arg(&config_path)
        .current_dir(&dir)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("spawn {bin:?}: {e}"))?;
    let engine = Engine {
        url: format!("ws://127.0.0.1:{port}"),
        child,
        dir,
    };

    let probe = register_worker(&engine.url, InitOptions::default());
    let deadline = Instant::now() + Duration::from_secs(30);
    while call(&probe, "engine::workers::list", json!({}))
        .await
        .is_err()
    {
        if Instant::now() > deadline {
            probe.shutdown_async().await;
            return Err(format!("engine {bin:?} did not come up on {}", engine.url));
        }
        sleep(Duration::from_millis(250)).await;
    }
    probe.shutdown_async().await;
    Ok(engine)
}

fn record(run_id: &str, status: RunStatus) -> WorkflowRunRecord {
    WorkflowRunRecord {
        run_id: run_id.to_string(),
        step: 3,
        status,
        abort: false,
        paused: false,
        def_ref: run_id.to_string(),
        input: json!({}),
        nodes: BTreeMap::new(),
        fanout_src: BTreeMap::new(),
        result: (status == RunStatus::Completed).then(|| json!({ "answer": 42 })),
        result_error: (status == RunStatus::Failed).then(|| "node 'a': boom".to_string()),
        notify: None,
        budget: None,
        caller_session_id: None,
        caller_fs_root: None,
        title: None,
        from_run: None,
        idem_key: None,
        usage: Default::default(),
        created_at: 0,
        updated_at: 0,
    }
}

/// Worker names are unique per namespace, so each client of this process
/// names itself.
fn named(name: &str) -> InitOptions {
    InitOptions {
        metadata: Some(WorkerMetadata {
            name: name.to_string(),
            ..WorkerMetadata::default()
        }),
        ..InitOptions::default()
    }
}

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn run_completed_is_private_returns_the_event_and_reaches_matching_observers() {
    let engine = match spawn_engine().await {
        Ok(engine) => engine,
        Err(reason) if !e2e_required() => {
            eprintln!("skipping: {reason}");
            return;
        }
        Err(reason) => panic!("{reason}"),
    };

    // The workflow worker, registered the way main.rs does it.
    let host = Arc::new(register_worker(&engine.url, named("workflow")));
    let deps = Deps {
        iii: host.clone(),
        cfg: Arc::new(RwLock::new(Arc::new(
            workflow::config::WorkerConfig::default(),
        ))),
        locks: workflow::locks::WorkflowLocks::default(),
        events: host.clone(),
    };
    functions::register_all(&host, &deps);

    // Registered private, with the event as request and response.
    let observer = register_worker(&engine.url, named("workflow-test-observer"));
    let deadline = Instant::now() + Duration::from_secs(10);
    let info = loop {
        match call(
            &observer,
            "engine::functions::info",
            json!({ "function_id": ON_RUN_COMPLETED_FN }),
        )
        .await
        {
            Ok(info) => break info,
            Err(e) => {
                assert!(
                    Instant::now() < deadline,
                    "{ON_RUN_COMPLETED_FN} never registered: {e}"
                );
                sleep(Duration::from_millis(100)).await;
            }
        }
    };
    assert_eq!(info["private"], json!(true), "{info}");
    for schema in ["request_schema", "response_schema"] {
        assert!(
            info[schema]["properties"]["run_id"].is_object()
                && info[schema]["properties"]["status"].is_object(),
            "{schema} is the RunCompletedEvent: {info}"
        );
    }
    assert!(
        info["args_format"]["properties"]["run_id"].is_object(),
        "observer args are {{run_id}}: {info}"
    );
    // Its handler returns the event it is called with.
    let event = json!({
        "run_id": "r-direct",
        "status": "completed",
        "result": { "answer": 42 },
        "result_error": null,
    });
    let returned = call(&host, ON_RUN_COMPLETED_FN, event.clone())
        .await
        .expect("the host calls its own function");
    assert_eq!(returned, event);

    // Unobserved: the emitter's gate is closed.
    assert!(!host.is_observed(ON_RUN_COMPLETED_FN));

    // An observer of failed runs only.
    let (tx, mut rx) = mpsc::unbounded_channel::<RunCompletedEvent>();
    observer.register_function(
        TARGET_FN,
        RegisterFunction::new(move |event: Observed<Value, RunCompletedEvent>| {
            if let Some(event) = event.output {
                let _ = tx.send(event);
            }
            Ok::<_, Error>(json!({}))
        }),
    );
    let handle = observer.observe(
        Source::function(ON_RUN_COMPLETED_FN)
            .filters(json!({ "input.status": { "$eq": "failed" } }))
            .capture([Capture::Output]),
        TARGET_FN,
    );
    timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer became active in time")
        .expect("observer active");
    wait_until("the host to see the observer", || {
        host.is_observed(ON_RUN_COMPLETED_FN)
    })
    .await;

    emit_run_completed(host.as_ref(), &record("r-ok", RunStatus::Completed)).await;
    emit_run_completed(host.as_ref(), &record("r-fail", RunStatus::Failed)).await;

    let received = timeout(Duration::from_secs(10), rx.recv())
        .await
        .expect("the failed run reached the observer")
        .expect("channel open");
    assert_eq!(
        received,
        RunCompletedEvent {
            run_id: "r-fail".into(),
            status: RunStatus::Failed,
            result: None,
            result_error: Some("node 'a': boom".into()),
            failed_nodes: vec![],
        }
    );
    // The completed run does not match the observer's filters.
    assert!(
        timeout(Duration::from_millis(500), rx.recv())
            .await
            .is_err(),
        "only the failed run is delivered"
    );

    handle.dispose().await.expect("dispose the observer");
    observer.shutdown_async().await;
    host.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// One run's observer and its replay
// ---------------------------------------------------------------------------

/// How long a target is given to receive what it is owed.
const DELIVERY: Duration = Duration::from_secs(20);
/// How long a target owed nothing more is watched for.
const QUIET: Duration = Duration::from_millis(1500);

async fn engine_or_skip() -> Option<Engine> {
    match spawn_engine().await {
        Ok(engine) => Some(engine),
        Err(reason) if !e2e_required() => {
            eprintln!("skipping: {reason}");
            None
        }
        Err(reason) => panic!("{reason}"),
    }
}

/// The run records the stand-in `state::get` answers from.
type Runs = Arc<Mutex<HashMap<String, Value>>>;

/// A worker standing in for the state worker: run records in `runs`, and one
/// one-node definition for every run. These are the state calls an observer's
/// added hook, its replay and a finalizing tick of a run with no nodes make.
async fn fake_state(url: &str) -> (IIIClient, Runs) {
    let runs: Runs = Arc::default();
    let state = register_worker(url, named("workflow-test-state"));
    let store = runs.clone();
    state.register_function(
        "state::get",
        RegisterFunction::new(move |req: Value| {
            let found = match req["scope"].as_str() {
                Some(workflow::state::SCOPE_RUN) => req["key"]
                    .as_str()
                    .and_then(|k| store.lock().unwrap().get(k).cloned()),
                Some(workflow::state::SCOPE_DEF) => Some(json!({
                    "nodes": { "a": { "agent": { "model": "m" }, "input": { "from": "run_input" } } },
                    "output": { "from": "node:a" }
                })),
                _ => None,
            };
            Ok::<_, Error>(found.unwrap_or(Value::Null))
        }),
    );
    let store = runs.clone();
    state.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            if let (Some(workflow::state::SCOPE_RUN), Some(key)) =
                (req["scope"].as_str(), req["key"].as_str())
            {
                store
                    .lock()
                    .unwrap()
                    .insert(key.to_string(), req["value"].clone());
            }
            Ok::<_, Error>(json!({}))
        }),
    );
    wait_registered(&state, "state::get").await;
    wait_registered(&state, "state::set").await;
    (state, runs)
}

fn put(runs: &Runs, record: &WorkflowRunRecord) {
    runs.lock()
        .unwrap()
        .insert(record.run_id.clone(), serde_json::to_value(record).unwrap());
}

/// The workflow worker, registered the way main.rs does it.
fn workflow_host(url: &str) -> (Arc<IIIClient>, Deps) {
    let host = Arc::new(register_worker(url, named("workflow")));
    let deps = Deps {
        iii: host.clone(),
        cfg: Arc::new(RwLock::new(Arc::new(
            workflow::config::WorkerConfig::default(),
        ))),
        locks: workflow::locks::WorkflowLocks::default(),
        events: host.clone(),
    };
    functions::register_all(&host, &deps);
    (host, deps)
}

async fn wait_registered(client: &IIIClient, function_id: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while call(
        client,
        "engine::functions::info",
        json!({ "function_id": function_id }),
    )
    .await
    .is_err()
    {
        assert!(Instant::now() < deadline, "{function_id} never registered");
        sleep(Duration::from_millis(100)).await;
    }
}

/// A completed run with one tolerated failure.
fn ended(run_id: &str) -> WorkflowRunRecord {
    let mut record = record(run_id, RunStatus::Completed);
    record.nodes.insert(
        "side".into(),
        NodeCheckpoint {
            state: NodeState::Failed,
            result_error: Some("boom".into()),
            ..NodeCheckpoint::default()
        },
    );
    record
}

/// What one target received, in order.
#[derive(Default)]
struct Received(Mutex<Vec<Value>>);

impl Received {
    fn all(&self) -> Vec<Value> {
        self.0.lock().unwrap().clone()
    }

    /// The events received for `run_id`.
    fn of(&self, run_id: &str) -> Vec<RunCompletedEvent> {
        self.all()
            .into_iter()
            .map(event_of)
            .filter(|event| event.run_id == run_id)
            .collect()
    }

    async fn wait_for(&self, what: &str, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + DELIVERY;
        loop {
            let all = self.all();
            if all.len() >= count {
                return all;
            }
            assert!(Instant::now() < deadline, "{what}: received {all:?}");
            sleep(Duration::from_millis(50)).await;
        }
    }
}

/// Registers `id` on `client`; every payload it is called with is recorded.
fn recorder(client: &IIIClient, id: &str) -> Arc<Received> {
    let received = Arc::new(Received::default());
    let sink = received.clone();
    client.register_function(
        id,
        RegisterFunction::new(move |payload: Value| {
            sink.0.lock().unwrap().push(payload);
            Ok::<_, Error>(json!({}))
        }),
    );
    received
}

/// The event a target got, decoded the way the harness target decodes it: the
/// output of an `Observed` envelope (a live delivery), else the payload as
/// sent through the observer (a replay) without the engine's caller stamp.
fn event_of(payload: Value) -> RunCompletedEvent {
    if let Ok(envelope) =
        serde_json::from_value::<Observed<Value, RunCompletedEvent>>(payload.clone())
    {
        return envelope.output.expect("a live delivery carries the output");
    }
    let mut event = payload;
    if let Some(object) = event.as_object_mut() {
        object.remove("_caller_worker_id");
    }
    serde_json::from_value(event).expect("a replay is the bare event")
}

fn is_envelope(payload: &Value) -> bool {
    payload.get("observer_id").is_some()
}

fn run(run_id: &str) -> Source {
    Source::function(ON_RUN_COMPLETED_FN).args(json!({ "run_id": run_id }))
}

/// Observes `source` into `target` and waits until it settles.
async fn observe(
    client: &IIIClient,
    source: Source,
    target: &str,
    options: ObserverOptions,
) -> Result<ObserverHandle, Error> {
    let handle = client.observe_with(source.capture([Capture::Output]), target, options);
    timeout(Duration::from_secs(10), handle.ready())
        .await
        .unwrap_or_else(|_| panic!("observer of {target} did not settle"))
        .map(|()| handle)
}

#[tokio::test]
async fn a_run_observer_gets_its_ended_run_replayed_and_others_get_nothing() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (state, runs) = fake_state(&engine.url).await;
    let (host, _deps) = workflow_host(&engine.url);
    let observer = register_worker(&engine.url, named("workflow-test-observer"));
    wait_registered(&observer, ON_RUN_COMPLETED_FN).await;
    let done = ended("r-done");
    put(&runs, &done);
    put(&runs, &record("r-running", RunStatus::Running));

    // An observer of a running run: no replay, and it is not observed for another run.
    let other = recorder(&observer, "test::other-run");
    observe(
        &observer,
        run("r-running"),
        "test::other-run",
        ObserverOptions::default(),
    )
    .await
    .expect("an observer of a running run is accepted");
    let call_for = |run_id: &str| Call {
        input: json!({ "run_id": run_id }),
        ..Call::default()
    };
    wait_until("the host to see the run observer", || {
        host.is_observed_for(ON_RUN_COMPLETED_FN, &call_for("r-running"))
    })
    .await;
    assert!(!host.is_observed_for(ON_RUN_COMPLETED_FN, &call_for("r-done")));

    // A late observer with only `filters` on the run gets no replay.
    let filtered = recorder(&observer, "test::filtered");
    observe(
        &observer,
        Source::function(ON_RUN_COMPLETED_FN)
            .filters(json!({ "input.run_id": { "$eq": "r-done" } })),
        "test::filtered",
        ObserverOptions::default(),
    )
    .await
    .expect("an arg-less observer is accepted");
    // It takes every run's end, but observes no run for a waiting caller.
    wait_until("the host to see the every-run observer", || {
        host.is_observed_for(ON_RUN_COMPLETED_FN, &call_for("r-done"))
    })
    .await;
    assert!(!host.run_observed("r-done"));
    assert!(host.run_observed("r-running"));

    // An observer of the ended run gets it once, as the bare event.
    let late = recorder(&observer, "test::late");
    observe(
        &observer,
        run("r-done"),
        "test::late",
        ObserverOptions::default(),
    )
    .await
    .expect("an observer of an ended run is accepted");
    let replay = late.wait_for("the replay", 1).await;
    sleep(QUIET).await;
    assert_eq!(late.all().len(), 1, "one replay: {:?}", late.all());
    assert!(
        !is_envelope(&replay[0]),
        "a replay is the bare event: {replay:?}"
    );
    let expected = RunCompletedEvent::from(&done);
    assert_eq!(expected.failed_nodes, ["node 'side': boom"]);
    assert_eq!(event_of(replay[0].clone()), expected);
    assert!(filtered.all().is_empty(), "filters get no replay");
    assert!(
        other.all().is_empty(),
        "another run's observer gets nothing"
    );

    // A live delivery of the same end decodes to the same event.
    emit_run_completed(host.as_ref(), &done).await;
    let live = late.wait_for("the live delivery", 2).await;
    assert!(
        is_envelope(&live[1]),
        "a live delivery is the envelope: {live:?}"
    );
    assert_eq!(event_of(live[1].clone()), expected);
    filtered
        .wait_for("the live delivery to the filter", 1)
        .await;
    sleep(QUIET).await;
    assert!(
        other.all().is_empty(),
        "another run's observer gets nothing"
    );

    // Bad args and an unknown run are refused.
    let refusal = |source: Source| {
        let observer = &observer;
        async move {
            match observe(observer, source, "test::late", ObserverOptions::default()).await {
                Ok(_) => panic!("the observer was accepted"),
                Err(error) => error.to_string(),
            }
        }
    };
    let typo =
        refusal(Source::function(ON_RUN_COMPLETED_FN).args(json!({ "runid": "r-done" }))).await;
    assert!(typo.contains("INVALID_ARGS"), "{typo}");
    let unknown = refusal(run("r-missing")).await;
    assert!(unknown.contains("UNKNOWN_RUN"), "{unknown}");

    observer.shutdown_async().await;
    host.shutdown_async().await;
    state.shutdown_async().await;
}

#[tokio::test]
async fn a_run_that_ends_while_its_observer_is_added_reaches_it_once() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (state, runs) = fake_state(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let observer = Arc::new(register_worker(
        &engine.url,
        named("workflow-test-observer"),
    ));
    wait_registered(&observer, ON_RUN_COMPLETED_FN).await;
    let received = recorder(&observer, "test::race");

    let ids: Vec<String> = (0..20).map(|i| format!("r-race-{i}")).collect();
    let mut tasks = Vec::new();
    for (i, run_id) in ids.iter().enumerate() {
        // Aborted with no nodes: its next tick finalizes it `cancelled` without
        // a harness call.
        let mut running = record(run_id, RunStatus::Running);
        running.abort = true;
        put(&runs, &running);
        let (deps, observer) = (deps.clone(), observer.clone());
        let tick = TickRequest {
            run_id: run_id.clone(),
            step: running.step,
            wake: false,
        };
        let run_id = run_id.clone();
        tasks.push(tokio::spawn(async move {
            // The real tick: it holds the run lock from its load through the
            // emit to the persist.
            let finalize = async {
                // Staggered, so runs end before, while and after their observer lands.
                sleep(Duration::from_millis(3 * i as u64)).await;
                let ticked = functions::tick::handle(&deps, tick)
                    .await
                    .expect("the finalizing tick");
                assert!(!ticked.skipped);
            };
            // One-shot, like the harness wake: a plain observer can get the live
            // event and the replay when it lands during the final tick.
            let wake = observe(
                &observer,
                run(&run_id),
                "test::race",
                ObserverOptions::default().max_fires(1),
            );
            let ((), handle) = tokio::join!(finalize, wake);
            handle.expect("the run observer is accepted");
        }));
    }
    for task in tasks {
        task.await.expect("race task");
    }
    received.wait_for("every run's end", ids.len()).await;
    sleep(QUIET).await;
    for run_id in &ids {
        let events = received.of(run_id);
        assert_eq!(events.len(), 1, "{run_id}: {events:?}");
        assert_eq!(events[0].status, RunStatus::Cancelled);
        assert_eq!(runs.lock().unwrap()[run_id]["status"], "cancelled");
    }

    observer.shutdown_async().await;
    host.shutdown_async().await;
    state.shutdown_async().await;
}

/// A TCP proxy to the engine on an ephemeral port. `cut` closes every
/// proxied connection and refuses new ones until `restore`.
struct Proxy {
    port: u16,
    open: Arc<AtomicBool>,
    links: Arc<Mutex<Vec<JoinHandle<()>>>>,
    accept: JoinHandle<()>,
}

impl Proxy {
    async fn start(upstream: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Arc::new(AtomicBool::new(true));
        let links: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::default();
        let accept = tokio::spawn({
            let (open, links) = (open.clone(), links.clone());
            async move {
                while let Ok((mut inbound, _)) = listener.accept().await {
                    if !open.load(Ordering::SeqCst) {
                        continue;
                    }
                    let upstream = upstream.clone();
                    let link = tokio::spawn(async move {
                        if let Ok(mut outbound) = TcpStream::connect(&upstream).await {
                            let _ =
                                tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                        }
                    });
                    links.lock().unwrap().push(link);
                }
            }
        });
        Self {
            port,
            open,
            links,
            accept,
        }
    }

    fn url(&self) -> String {
        format!("ws://127.0.0.1:{}", self.port)
    }

    fn cut(&self) {
        self.open.store(false, Ordering::SeqCst);
        for link in self.links.lock().unwrap().drain(..) {
            link.abort();
        }
    }

    fn restore(&self) {
        self.open.store(true, Ordering::SeqCst);
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.cut();
        self.accept.abort();
    }
}

/// iii removes the observing worker's observers from the host when its
/// connection drops and adds them again when it reattaches; each add replays.
#[tokio::test]
async fn a_run_observer_added_again_after_a_reconnect_is_replayed() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (state, runs) = fake_state(&engine.url).await;
    let (host, _deps) = workflow_host(&engine.url);
    let done = ended("r-reconnect");
    put(&runs, &done);
    let proxy = Proxy::start(engine.url.trim_start_matches("ws://").to_string()).await;
    let consumer = register_worker(&proxy.url(), named("workflow-test-consumer"));
    wait_registered(&consumer, ON_RUN_COMPLETED_FN).await;
    let received = recorder(&consumer, "test::reconnect");
    observe(
        &consumer,
        run("r-reconnect"),
        "test::reconnect",
        ObserverOptions::default(),
    )
    .await
    .expect("observer accepted");
    received.wait_for("the first replay", 1).await;

    proxy.cut();
    wait_until("the host to drop the observer", || {
        !host.is_observed(ON_RUN_COMPLETED_FN)
    })
    .await;
    proxy.restore();
    received.wait_for("the replay after the reconnect", 2).await;
    sleep(QUIET).await;

    let events: Vec<RunCompletedEvent> = received.all().into_iter().map(event_of).collect();
    assert_eq!(events.len(), 2, "{events:?}");
    let expected = RunCompletedEvent::from(&done);
    assert!(events.iter().all(|event| *event == expected), "{events:?}");

    consumer.shutdown_async().await;
    host.shutdown_async().await;
    state.shutdown_async().await;
}

/// The registry's function list is taken from the worker booted alone, with no
/// queue worker and no harness, so `workflow::start` and `workflow::list` must be
/// registered there, refusing calls while boot has not settled its stamp hook.
#[tokio::test]
async fn start_is_registered_and_gated_when_the_worker_boots_alone() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let mut worker = Command::new(env!("CARGO_BIN_EXE_workflow"))
        .env("III_URL", &engine.url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the workflow binary");
    let caller = register_worker(&engine.url, named("workflow-test-caller"));
    let not_ready = |reply: &Result<Value, Error>| matches!(reply, Err(e) if e.to_string().contains("not ready"));
    let mut replies = Vec::new();
    for (function_id, payload) in [
        (
            "workflow::start",
            json!({ "nodes": { "a": { "task": "t" } } }),
        ),
        ("workflow::list", json!({ "caller_session_id": "s" })),
    ] {
        let deadline = Instant::now() + Duration::from_secs(10);
        let reply = loop {
            let reply = call(&caller, function_id, payload.clone()).await;
            if not_ready(&reply) || Instant::now() > deadline {
                break reply;
            }
            sleep(Duration::from_millis(100)).await;
        };
        replies.push((function_id, reply));
    }
    let _ = worker.kill();
    let _ = worker.wait();
    caller.shutdown_async().await;
    for (function_id, reply) in &replies {
        assert!(not_ready(reply), "{function_id}: {reply:?}");
    }
}

// ---------------------------------------------------------------------------
// A start from an agent turn reads the caller's policy (MOT-6005)
// ---------------------------------------------------------------------------

/// A worker standing in for the state worker: the harness turn record of
/// session `s_caller` is `turn`, every other read is empty, and every write
/// lands in the returned map as `scope/key`.
async fn turn_state(url: &str, turn: Value) -> (IIIClient, Runs) {
    let writes: Runs = Arc::default();
    let state = register_worker(url, named("workflow-test-turn-state"));
    state.register_function(
        "state::get",
        RegisterFunction::new(move |req: Value| {
            let hit = req["scope"] == "harness_turn" && req["key"] == "s_caller";
            Ok::<_, Error>(if hit { turn.clone() } else { Value::Null })
        }),
    );
    let store = writes.clone();
    state.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            let at = format!(
                "{}/{}",
                req["scope"].as_str().unwrap_or(""),
                req["key"].as_str().unwrap_or("")
            );
            store.lock().unwrap().insert(at, req["value"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    wait_registered(&state, "state::get").await;
    wait_registered(&state, "state::set").await;
    (state, writes)
}

/// The stored definition, if `workflow::start` wrote one.
fn stored_def(writes: &Runs) -> Option<Value> {
    let prefix = format!("{}/", workflow::state::SCOPE_DEF);
    writes
        .lock()
        .unwrap()
        .iter()
        .find(|(at, _)| at.starts_with(&prefix))
        .map(|(_, def)| def.clone())
}

#[tokio::test]
async fn a_start_from_a_session_stores_node_policies_narrowed_to_its_turn_record() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let turn = json!({
        "session_id": "s_caller",
        "options": { "functions": { "allow": ["shell::*"], "deny": ["shell::rm"], "expose": "agent_call" } }
    });
    let (state, writes) = turn_state(&engine.url, turn).await;
    let (host, deps) = workflow_host(&engine.url);
    let start = |session: &str| {
        serde_json::from_value::<functions::start::StartRequest>(json!({
            "nodes": {
                "a": { "task": "t", "model": "m", "functions": ["*"] },
                "b": { "task": "t", "model": "m" }
            },
            "caller_session_id": session
        }))
        .expect("a start request")
    };

    // No turn record: refused before anything is stored.
    let err = functions::start::handle(&deps, start("s_unknown"))
        .await
        .expect_err("no policy to narrow to")
        .to_string();
    assert!(
        err.contains("dispatch policy of session `s_unknown` could not be read"),
        "{err}"
    );
    assert!(
        writes.lock().unwrap().is_empty(),
        "{:?}",
        writes.lock().unwrap()
    );

    // With one: the stored definition is narrowed. No queue worker runs here, so
    // whether the first tick is enqueued does not matter; the definition is
    // stored before it.
    let _ = functions::start::handle(&deps, start("s_caller")).await;
    let def = stored_def(&writes).expect("the definition is stored");
    assert_eq!(
        def["nodes"]["a"]["agent"]["functions"]["allow"],
        json!(["shell::*"]),
        "{def}"
    );
    assert!(
        def["nodes"]["b"]["agent"].get("functions").is_none(),
        "{def}"
    );
    let default = &def["default_functions"];
    assert_eq!(default["allow"], json!(["shell::*"]), "{def}");
    for denied in ["shell::rm", "workflow::*"] {
        assert!(
            default["deny"].as_array().unwrap().contains(&json!(denied)),
            "{def}"
        );
    }

    state.shutdown_async().await;
    host.shutdown_async().await;
}

/// The engine's own answer for an unknown function is what `workflow::start`
/// matches to refuse a function node no worker registered (MOT-6012).
#[tokio::test]
async fn a_start_refuses_a_function_node_whose_function_no_worker_registered() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (host, deps) = workflow_host(&engine.url);
    wait_registered(&host, ON_RUN_COMPLETED_FN).await;
    let req = serde_json::from_value::<functions::start::StartRequest>(json!({
        "nodes": { "f": { "call": { "function_id": "fp::compact" } } }
    }))
    .expect("a start request");
    let err = functions::start::handle(&deps, req)
        .await
        .expect_err("no fp worker runs here")
        .to_string();
    assert!(
        err.contains("node 'f': \"fp::compact\" is not registered on this engine"),
        "{err}"
    );
    host.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// A refire does not stop a session held since the sweep's read (MOT-6010)
// ---------------------------------------------------------------------------

/// A run whose node `a` the sweep marked for refire: attempt 1 is next and the
/// checkpoint still names attempt 0's session.
fn refired(run_id: &str) -> WorkflowRunRecord {
    let mut record = record(run_id, RunStatus::AwaitingNodes);
    record.nodes.insert(
        "a".into(),
        NodeCheckpoint {
            state: NodeState::Pending,
            session_id: Some(workflow::ids::attempt_session_id(run_id, "a", 0)),
            turn_id: Some("t0".into()),
            pending_at: Some(0),
            retries: 1,
            ..NodeCheckpoint::default()
        },
    );
    record
}

async fn tick_and_read(deps: &Deps, runs: &Runs, run_id: &str) -> NodeCheckpoint {
    put(runs, &refired(run_id));
    let tick = TickRequest {
        run_id: run_id.into(),
        step: 3,
        wake: false,
    };
    functions::tick::handle(deps, tick).await.expect("the tick");
    let stored = runs.lock().unwrap()[run_id]["nodes"]["a"].clone();
    serde_json::from_value(stored).expect("a checkpoint")
}

#[tokio::test]
async fn a_refire_whose_old_session_is_held_keeps_the_node_on_its_attempt() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (state, runs) = fake_state(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let harness = register_worker(&engine.url, named("workflow-test-harness"));
    let stops: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = stops.clone();
    harness.register_function(
        "harness::stop",
        RegisterFunction::new(move |req: Value| {
            seen.lock()
                .unwrap()
                .push(req["session_id"].as_str().unwrap_or("").into());
            Ok::<_, Error>(json!({}))
        }),
    );
    wait_registered(&harness, "harness::stop").await;
    let r0 = |run_id: &str| workflow::ids::attempt_session_id(run_id, "a", 0);
    let r1 = |run_id: &str| workflow::ids::attempt_session_id(run_id, "a", 1);

    // approval-gate not installed: the refire goes ahead as before.
    let cp = tick_and_read(&deps, &runs, "r-gone").await;
    assert_eq!(cp.session_id, Some(r1("r-gone")));
    assert!(stops.lock().unwrap().contains(&r0("r-gone")));

    // A sub-agent of r-held's old session holds a call, filed by its parent.
    let held = r0("r-held");
    let approval = register_worker(&engine.url, named("workflow-test-approval"));
    approval.register_function(
        workflow::holds::LIST_PENDING_FN,
        RegisterFunction::new(move |req: Value| {
            let pending = if req["metadata"]["parent_session_id"] == held.as_str() {
                vec![json!({
                    "session_id": "sub_1", "function_call_id": "fc_1",
                    "function_id": "shell::run", "pending_at": 600,
                    "session_metadata": { "parent_session_id": held },
                })]
            } else {
                vec![]
            };
            Ok::<_, Error>(json!({ "pending": pending }))
        }),
    );
    wait_registered(&approval, workflow::holds::LIST_PENDING_FN).await;

    let cp = tick_and_read(&deps, &runs, "r-held").await;
    assert_eq!(
        (cp.state, cp.retries, cp.session_id, cp.held_since),
        (NodeState::Running, 0, Some(r0("r-held")), Some(600))
    );
    assert!(!stops.lock().unwrap().contains(&r0("r-held")));

    // Nothing held: the refire goes ahead.
    let cp = tick_and_read(&deps, &runs, "r-free").await;
    assert_eq!(cp.session_id, Some(r1("r-free")));
    assert!(stops.lock().unwrap().contains(&r0("r-free")));

    approval.shutdown_async().await;
    harness.shutdown_async().await;
    state.shutdown_async().await;
    host.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// A start with `from_run` stores the reused results before the run (MOT-6013)
// ---------------------------------------------------------------------------

/// A worker standing in for the state worker: values under `scope/key` in the
/// returned map, every set and delete appended to the log as `set|del scope/key`.
/// Sets of run records fail while `fail_runs` is on.
async fn kv_state(
    url: &str,
    fail_runs: Arc<AtomicBool>,
) -> (IIIClient, Runs, Arc<Mutex<Vec<String>>>) {
    let (store, log): (Runs, Arc<Mutex<Vec<String>>>) = Default::default();
    let state = register_worker(url, named("workflow-test-kv-state"));
    let at = |req: &Value| {
        format!(
            "{}/{}",
            req["scope"].as_str().unwrap_or(""),
            req["key"].as_str().unwrap_or("")
        )
    };
    let s = store.clone();
    state.register_function(
        "state::get",
        RegisterFunction::new(move |req: Value| {
            Ok::<_, Error>(
                s.lock()
                    .unwrap()
                    .get(&at(&req))
                    .cloned()
                    .unwrap_or(Value::Null),
            )
        }),
    );
    let (s, l) = (store.clone(), log.clone());
    state.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            if fail_runs.load(Ordering::SeqCst) && req["scope"] == workflow::state::SCOPE_RUN {
                return Err(Error::Handler("run writes are off".into()));
            }
            l.lock().unwrap().push(format!("set {}", at(&req)));
            s.lock().unwrap().insert(at(&req), req["value"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    let (s, l) = (store.clone(), log.clone());
    state.register_function(
        "state::delete",
        RegisterFunction::new(move |req: Value| {
            l.lock().unwrap().push(format!("del {}", at(&req)));
            s.lock().unwrap().remove(&at(&req));
            Ok::<_, Error>(json!({}))
        }),
    );
    for id in ["state::get", "state::set", "state::delete"] {
        wait_registered(&state, id).await;
    }
    (state, store, log)
}

#[tokio::test]
async fn a_start_from_an_ended_run_stores_its_reused_results_before_the_run() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let fail_runs = Arc::new(AtomicBool::new(false));
    let (state, store, log) = kv_state(&engine.url, fail_runs.clone()).await;
    let (host, deps) = workflow_host(&engine.url);
    let start = |from_run: Option<&str>| {
        serde_json::from_value::<functions::start::StartRequest>(json!({
            "nodes": {
                "a": { "task": "t", "model": "m" },
                "b": { "task": "t", "model": "m", "reads": "a" }
            },
            "from_run": from_run
        }))
        .expect("a start request")
    };
    let run_key = |line: &str| {
        line.strip_prefix(&format!("set {}/", workflow::state::SCOPE_RUN))
            .map(str::to_string)
    };
    let new_run = |log: &[String]| log.iter().find_map(|l| run_key(l)).expect("a run write");

    // The source: a first start of the same request, ended Failed with `a` done.
    // No queue worker runs here, so whether its first tick is enqueued does not
    // matter.
    let _ = functions::start::handle(&deps, start(None)).await;
    let src_id = new_run(&log.lock().unwrap());
    let src_at = format!("{}/{src_id}", workflow::state::SCOPE_RUN);
    let mut src: WorkflowRunRecord =
        serde_json::from_value(store.lock().unwrap()[&src_at].clone()).unwrap();
    src.status = RunStatus::Failed;
    let a_ref = workflow::ids::node_result_key(&src_id, "a");
    src.nodes.insert(
        "a".into(),
        NodeCheckpoint {
            state: NodeState::Done,
            result_ref: Some(a_ref.clone()),
            ..NodeCheckpoint::default()
        },
    );
    {
        let mut s = store.lock().unwrap();
        s.insert(src_at, serde_json::to_value(&src).unwrap());
        s.insert(
            format!("{}/{a_ref}", workflow::state::SCOPE_RESULT),
            json!("a out"),
        );
    }

    log.lock().unwrap().clear();
    let _ = functions::start::handle(&deps, start(Some(&src_id))).await;
    let writes = log.lock().unwrap().clone();
    let run_id = new_run(&writes);
    let result_at = format!(
        "{}/{}",
        workflow::state::SCOPE_RESULT,
        workflow::ids::node_result_key(&run_id, "a")
    );
    let pos = |line: &str| writes.iter().position(|l| l == line).expect(line);
    assert!(
        pos(&format!("set {result_at}"))
            < pos(&format!("set {}/{run_id}", workflow::state::SCOPE_RUN)),
        "{writes:?}"
    );
    assert_eq!(store.lock().unwrap()[&result_at], json!("a out"));
    let run: WorkflowRunRecord = serde_json::from_value(
        store.lock().unwrap()[&format!("{}/{run_id}", workflow::state::SCOPE_RUN)].clone(),
    )
    .unwrap();
    assert_eq!(run.from_run.as_deref(), Some(src_id.as_str()));
    assert!(run.nodes["a"].reused && run.nodes["a"].state == NodeState::Done);
    assert!(!run.nodes.contains_key("b"), "{:?}", run.nodes);

    // The run write fails: what the start stored is deleted, as no record lists it.
    log.lock().unwrap().clear();
    fail_runs.store(true, Ordering::SeqCst);
    let err = functions::start::handle(&deps, start(Some(&src_id)))
        .await
        .expect_err("the run write fails");
    assert!(err.to_string().contains("run writes are off"), "{err}");
    let writes = log.lock().unwrap().clone();
    let def_at = writes
        .iter()
        .find_map(|l| l.strip_prefix(&format!("set {}/", workflow::state::SCOPE_DEF)))
        .expect("a definition write")
        .to_string();
    let failed_result = format!(
        "{}/{}",
        workflow::state::SCOPE_RESULT,
        workflow::ids::node_result_key(&def_at, "a")
    );
    assert!(
        writes.contains(&format!("set {failed_result}")),
        "{writes:?}"
    );
    let kept = |at: &str| store.lock().unwrap().contains_key(at);
    assert!(!kept(&failed_result), "{writes:?}");
    assert!(
        !kept(&format!("{}/{def_at}", workflow::state::SCOPE_DEF)),
        "{writes:?}"
    );

    state.shutdown_async().await;
    host.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// A run stops at its budget (MOT-6023)
// ---------------------------------------------------------------------------

type Calls = Arc<Mutex<Vec<Value>>>;

/// A worker standing in for the state worker (every scope, keyed `scope/key`)
/// and for the harness: sends and ledger deletes are recorded, node `a`'s turn
/// ends on the run budget while `b`'s runs, and the ledger has used 950 tokens.
async fn budget_stack(url: &str) -> (IIIClient, Runs, Calls, Calls) {
    let store: Runs = Arc::default();
    let (sends, deletes): (Calls, Calls) = Default::default();
    let fake = register_worker(url, named("workflow-test-budget"));
    let at = |req: &Value| {
        format!(
            "{}/{}",
            req["scope"].as_str().unwrap_or(""),
            req["key"].as_str().unwrap_or("")
        )
    };
    let s = store.clone();
    fake.register_function(
        "state::get",
        RegisterFunction::new(move |req: Value| {
            Ok::<_, Error>(
                s.lock()
                    .unwrap()
                    .get(&at(&req))
                    .cloned()
                    .unwrap_or_default(),
            )
        }),
    );
    let s = store.clone();
    fake.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            s.lock().unwrap().insert(at(&req), req["value"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    let s = store.clone();
    fake.register_function(
        "state::delete",
        RegisterFunction::new(move |req: Value| {
            s.lock().unwrap().remove(&at(&req));
            Ok::<_, Error>(json!({}))
        }),
    );
    let s = store.clone();
    fake.register_function(
        "state::list",
        RegisterFunction::new(move |req: Value| {
            let prefix = format!("{}/", req["scope"].as_str().unwrap_or(""));
            let rows = s.lock().unwrap();
            let values: Vec<Value> = rows
                .iter()
                .filter(|(k, _)| k.starts_with(&prefix))
                .map(|(_, v)| v.clone())
                .collect();
            Ok::<_, Error>(json!(values))
        }),
    );
    let sent = sends.clone();
    fake.register_function(
        "harness::send",
        RegisterFunction::new(move |req: Value| {
            sent.lock().unwrap().push(req);
            Ok::<_, Error>(json!({ "turn_id": "t" }))
        }),
    );
    let a = workflow::ids::attempt_session_id("r-budget", "a", 0);
    fake.register_function(
        "harness::status",
        RegisterFunction::new(move |req: Value| {
            Ok::<_, Error>(if req["session_id"] == a {
                json!({"status": "failed", "expects_wake": false,
                       "result_error": "generation requires up to 600 tokens, but only 50 remain in the shared 1000-token budget",
                       "failure": {"code": "harness.budget_exceeded", "retryable": false}})
            } else {
                json!({ "status": "running" })
            })
        }),
    );
    fake.register_function(
        "harness::budget::get",
        RegisterFunction::new(|req: Value| {
            Ok::<_, Error>(json!({"id": req["id"],
                "tokens": {"total": 1000, "used": 950, "reserved": 0, "remaining": 50},
                "cost_usd": {"total": null, "used": 0.01, "reserved": 0.0, "remaining": null}}))
        }),
    );
    let deleted = deletes.clone();
    fake.register_function(
        "harness::budget::delete",
        RegisterFunction::new(move |req: Value| {
            deleted.lock().unwrap().push(req["id"].clone());
            Ok::<_, Error>(json!({ "deleted": true }))
        }),
    );
    // The stop cascade and the usage reads of the ended attempts.
    fake.register_function(
        "harness::session-tree",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "sessions": [] }))),
    );
    for id in ["harness::stop", "harness::metrics"] {
        fake.register_function(
            id,
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
        );
    }
    for id in [
        "state::get",
        "state::set",
        "state::delete",
        "state::list",
        "harness::send",
        "harness::status",
        "harness::budget::get",
        "harness::budget::delete",
        "harness::session-tree",
        "harness::stop",
        "harness::metrics",
    ] {
        wait_registered(&fake, id).await;
    }
    (fake, store, sends, deletes)
}

#[tokio::test]
async fn a_capped_run_sends_every_node_into_its_ledger_and_stops_at_it() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (fake, store, sends, deletes) = budget_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let run_id = "r-budget";
    let run_key = format!("{}/{run_id}", workflow::state::SCOPE_RUN);
    let mut running = record(run_id, RunStatus::Running);
    running.step = 0;
    running.budget = Some(workflow::budget::RunBudget {
        max_total_tokens: Some(1000),
        max_cost_usd: None,
    });
    {
        let mut rows = store.lock().unwrap();
        rows.insert(run_key.clone(), serde_json::to_value(&running).unwrap());
        rows.insert(
            format!("{}/{run_id}", workflow::state::SCOPE_DEF),
            json!({
                "nodes": {
                    "a": { "agent": { "model": "m" }, "input": { "from": "run_input" } },
                    "b": { "agent": { "model": "m" }, "input": { "from": "run_input" } }
                },
                "output": { "from": "node:a" }
            }),
        );
    }
    let tick = |step| {
        functions::tick::handle(
            &deps,
            TickRequest {
                run_id: run_id.into(),
                step,
                wake: false,
            },
        )
    };

    // Both node sends join the run's ledger, and neither node may start a run.
    tick(0).await.expect("the first tick");
    let sent = sends.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "{sent:?}");
    for send in &sent {
        assert_eq!(
            send["options"]["budget_ledger"],
            json!({ "id": "wf:r-budget", "max_total_tokens": 1000 }),
            "{send}"
        );
        let deny = send["options"]["functions"]["deny"].as_array().unwrap();
        assert!(deny.contains(&json!("workflow::start")), "{send}");
    }

    // `a`'s turn ended on the budget: the run fails naming it and stops `b`.
    tick(1).await.expect("the second tick");
    let stored = store.lock().unwrap()[&run_key].clone();
    assert_eq!(stored["status"], "failed", "{stored}");
    assert_eq!(
        stored["result_error"],
        "run budget exceeded: max_total_tokens 1000 (used 950); node 'a': generation requires \
         up to 600 tokens, but only 50 remain in the shared 1000-token budget"
    );
    assert_eq!(stored["nodes"]["b"]["state"], "cancelled", "{stored}");

    // workflow::status reads the ledger.
    let status = functions::status::handle(
        &deps,
        functions::status::StatusRequest {
            run_id: run_id.into(),
            details: false,
        },
    )
    .await
    .expect("status")
    .expect("the run");
    assert_eq!(
        json!(status.budget),
        json!({"max_total_tokens": 1000,
               "tokens": {"total": 1000, "used": 950, "reserved": 0, "remaining": 50},
               "cost_usd": {"total": null, "used": 0.01, "reserved": 0.0, "remaining": null}})
    );

    // The GC deletes the ledger with the run.
    let mut ended = store.lock().unwrap()[&run_key].clone();
    ended["updated_at"] = json!(0);
    store.lock().unwrap().insert(run_key.clone(), ended);
    functions::sweep::handle(&deps, functions::sweep::SweepEvent::default())
        .await
        .expect("sweep");
    assert_eq!(*deletes.lock().unwrap(), [json!("wf:r-budget")]);
    assert!(!store.lock().unwrap().contains_key(&run_key));

    host.shutdown_async().await;
    fake.shutdown_async().await;
}

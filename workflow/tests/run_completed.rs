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
//!
//! What depends on the state worker's own replies runs against the real one too:
//! `III_STATE_BIN`, or this repository's own debug build, with the same rule when
//! there is none.

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::protocol::observe_codes;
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
    EventDeliverer, ON_RUN_CHANGED_FN, ON_RUN_COMPLETED_FN, RunCompletedEvent, emit_run_completed,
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
        loop_ends: Vec::new(),
        acceptance: None,
        profile_digests: BTreeMap::new(),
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
            acceptance: None,
            loop_ends: Vec::new(),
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

    /// Exactly `count` so far, and no more follow.
    async fn settle_at(&self, count: usize) -> Vec<Value> {
        self.wait_for("the events so far", count).await;
        sleep(QUIET).await;
        let all = self.all();
        assert_eq!(all.len(), count, "{all:?}");
        all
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
            observer: false,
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
            // One-shot, like an observer that notifies a session: a plain observer can get the live
            // event and the replay when it lands during the final tick.
            let observed = observe(
                &observer,
                run(&run_id),
                "test::race",
                ObserverOptions::default().max_fires(1),
            );
            let ((), observed) = tokio::join!(finalize, observed);
            match observed {
                Ok(_) => {}
                // Accepted too: it had its one fire before `ready()` saw it active.
                Err(error) if error.code() == Some(observe_codes::MAX_FIRES) => {}
                Err(error) => panic!("the run observer is refused: {error}"),
            }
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
        observer: false,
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
/// Sets and deletes of run records fail while `fail_runs` is on.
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
    let (s, l, fail_set) = (store.clone(), log.clone(), fail_runs.clone());
    state.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            if fail_set.load(Ordering::SeqCst) && req["scope"] == workflow::state::SCOPE_RUN {
                return Err(Error::Handler("run writes are off".into()));
            }
            l.lock().unwrap().push(format!("set {}", at(&req)));
            let old = s.lock().unwrap().insert(at(&req), req["value"].clone());
            Ok::<_, Error>(json!({"old_value": old, "new_value": req["value"]}))
        }),
    );
    let (s, l) = (store.clone(), log.clone());
    state.register_function(
        "state::delete",
        RegisterFunction::new(move |req: Value| {
            if fail_runs.load(Ordering::SeqCst) && req["scope"] == workflow::state::SCOPE_RUN {
                return Err(Error::Handler("run writes are off".into()));
            }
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
    let a = workflow::ids::attempt_session_id("r-budget", "a", 0);
    run_stack(url, move |session_id| {
        if session_id == a {
            json!({"status": "failed", "observing": false,
                   "result_error": "generation requires up to 600 tokens, but only 50 remain in the shared 1000-token budget",
                   "failure": {"code": "harness.budget_exceeded", "retryable": false}})
        } else {
            json!({ "status": "running" })
        }
    })
    .await
}

/// [`budget_stack`] with what `harness::status` says of each session.
async fn run_stack(
    url: &str,
    status: impl Fn(&str) -> Value + Send + Sync + 'static,
) -> (IIIClient, Runs, Calls, Calls) {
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
    fake.register_function(
        "harness::status",
        RegisterFunction::new(move |req: Value| {
            Ok::<_, Error>(status(req["session_id"].as_str().unwrap_or_default()))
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
        ..Default::default()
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
                observer: false,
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

// ---------------------------------------------------------------------------
// An objective's budget spans its runs (MOT-6192)
// ---------------------------------------------------------------------------

/// A copy of the harness's `options.budget_ledger` (`BudgetLedger` in
/// harness/src/types/turn.rs), which refuses a field it does not know.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SentLedger {
    id: String,
    #[serde(default)]
    max_total_tokens: Option<u64>,
    #[serde(default)]
    max_cost_usd: Option<f64>,
    #[serde(default)]
    max_parallel: Option<u32>,
}

/// Ledgers of the stand-in harness by id: `{"max_total_tokens", "max_cost_usd",
/// "max_parallel", "used", "open", "raised"}` (tokens only are charged; cost
/// stays at 0, and a send's cost cap is compared in floored micro-dollars).
type Ledgers = Arc<Mutex<HashMap<String, Value>>>;

struct ObjectiveStack {
    client: IIIClient,
    store: Runs,
    ledgers: Ledgers,
    sends: Calls,
    raises: Calls,
    deletes: Calls,
}

/// `harness::budget::get`'s report of a stand-in ledger.
fn ledger_report(id: &str, row: &Value) -> Value {
    let (total, used) = (
        row["max_total_tokens"].as_u64(),
        row["used"].as_u64().unwrap(),
    );
    let usd = row["max_cost_usd"].as_f64();
    let mut report = json!({"id": id,
           "tokens": {"total": total, "used": used, "reserved": 0,
                      "remaining": total.map(|t| t.saturating_sub(used))},
           "cost_usd": {"total": usd, "used": 0.0, "reserved": 0.0, "remaining": usd},
           "stranded": {"tokens": 0, "cost_usd": 0.0}});
    if let Some(max) = row["max_parallel"].as_u64() {
        report["max_parallel"] = json!(max);
    }
    if id.starts_with("wfo:") {
        report["open"] = json!(row["open"].as_u64().unwrap_or(0));
    }
    report
}

/// One worker standing in for the state worker (`scope/key`), the queue (an
/// enqueue is accepted and nothing runs it: the test ticks) and the harness. Its
/// ledgers follow the harness's contract: the first send that names one creates
/// it with its limits; a send with other limits is refused, except limits at
/// most the stored ones once it was raised (and then any `max_parallel`); a
/// raise refuses a lower value or a token or cost limit the ledger does not
/// have, sets `max_parallel` up or down, and answers null for a missing ledger.
/// The report of a `wfo:` ledger carries `open`. A read of `wfo:unreadable`
/// fails.
async fn objective_stack(url: &str) -> ObjectiveStack {
    let client = register_worker(url, named("workflow-test-objective"));
    let store: Runs = Arc::default();
    let ledgers: Ledgers = Arc::default();
    let (sends, raises, deletes): (Calls, Calls, Calls) = Default::default();
    let at = |req: &Value| {
        format!(
            "{}/{}",
            req["scope"].as_str().unwrap_or(""),
            req["key"].as_str().unwrap_or("")
        )
    };
    let s = store.clone();
    client.register_function(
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
    let s = store.clone();
    client.register_function(
        "state::set",
        RegisterFunction::new(move |req: Value| {
            s.lock().unwrap().insert(at(&req), req["value"].clone());
            Ok::<_, Error>(json!({}))
        }),
    );
    let s = store.clone();
    client.register_function(
        "state::delete",
        RegisterFunction::new(move |req: Value| {
            s.lock().unwrap().remove(&at(&req));
            Ok::<_, Error>(json!({}))
        }),
    );
    let s = store.clone();
    client.register_function(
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
    client.register_function(
        "engine::queue::enqueue",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
    );
    let (l, sent) = (ledgers.clone(), sends.clone());
    client.register_function(
        "harness::send",
        RegisterFunction::new(move |req: Value| {
            sent.lock().unwrap().push(req.clone());
            let Some(option) = req["options"].get("budget_ledger") else {
                return Ok::<_, Error>(json!({ "turn_id": "t" }));
            };
            let ledger: SentLedger = serde_json::from_value(option.clone())
                .map_err(|e| Error::Handler(format!("harness/invalid_request: {e}")))?;
            // As the harness: a cost cap is kept in whole micro-dollars, rounded
            // down, and reported divided back.
            let micro = |usd: Option<f64>| usd.map(|u| (u * 1e6).floor() as u64);
            let mut ledgers = l.lock().unwrap();
            let row = ledgers.entry(ledger.id.clone()).or_insert_with(|| {
                json!({"max_total_tokens": ledger.max_total_tokens,
                       "max_cost_usd": micro(ledger.max_cost_usd).map(|m| m as f64 / 1e6),
                       "max_parallel": ledger.max_parallel, "used": 0, "raised": false})
            });
            let raised = row["raised"] == true;
            let fits = |sent: Option<u64>, stored: Option<u64>| {
                sent == stored || raised && matches!((sent, stored), (Some(a), Some(b)) if a <= b)
            };
            let stored_micro = row["max_cost_usd"]
                .as_f64()
                .map(|u| (u * 1e6).round() as u64);
            // After a raise max_parallel is not compared.
            let parallel_fits =
                raised || ledger.max_parallel.map(u64::from) == row["max_parallel"].as_u64();
            if !fits(ledger.max_total_tokens, row["max_total_tokens"].as_u64())
                || !fits(micro(ledger.max_cost_usd), stored_micro)
                || !parallel_fits
            {
                return Err(Error::Handler(format!(
                    "harness/invalid_request: budget ledger {} already exists with other limits; \
                     a ledger's limits are frozen when it is created",
                    ledger.id
                )));
            }
            Ok(json!({ "turn_id": "t" }))
        }),
    );
    client.register_function(
        "harness::status",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "status": "running" }))),
    );
    let l = ledgers.clone();
    client.register_function(
        "harness::budget::get",
        RegisterFunction::new(move |req: Value| {
            let id = req["id"].as_str().unwrap_or_default();
            if id == "wfo:unreadable" {
                return Err(Error::Handler("state::get timed out".into()));
            }
            Ok::<_, Error>(match l.lock().unwrap().get(id) {
                Some(row) => ledger_report(id, row),
                None => Value::Null,
            })
        }),
    );
    let (l, raised) = (ledgers.clone(), raises.clone());
    client.register_function(
        "harness::budget::raise",
        RegisterFunction::new(move |req: Value| {
            raised.lock().unwrap().push(req.clone());
            let id = req["id"].as_str().unwrap_or_default();
            let mut ledgers = l.lock().unwrap();
            let Some(row) = ledgers.get_mut(id) else {
                return Ok::<_, Error>(Value::Null);
            };
            if req["max_parallel"] == 0 {
                return Err(Error::Handler("max_parallel must be at least 1".into()));
            }
            for field in ["max_total_tokens", "max_cost_usd"] {
                match (row[field].as_f64(), req[field].as_f64()) {
                    (None, Some(_)) => {
                        return Err(Error::Handler(format!(
                            "{field} cannot be raised: the ledger has no {field} cap"
                        )));
                    }
                    (Some(stored), Some(value)) if value < stored => {
                        return Err(Error::Handler(format!(
                            "{field} cannot be lowered: a raise must be at least the stored limit"
                        )));
                    }
                    _ => {}
                }
            }
            // max_parallel goes up or down, also on a ledger created without it.
            for field in ["max_total_tokens", "max_cost_usd", "max_parallel"] {
                if !req[field].is_null() {
                    row[field] = req[field].clone();
                }
            }
            row["raised"] = json!(true);
            Ok(ledger_report(id, row))
        }),
    );
    let (l, deleted) = (ledgers.clone(), deletes.clone());
    client.register_function(
        "harness::budget::delete",
        RegisterFunction::new(move |req: Value| {
            deleted.lock().unwrap().push(req["id"].clone());
            let id = req["id"].as_str().unwrap_or_default();
            Ok::<_, Error>(json!({ "deleted": l.lock().unwrap().remove(id).is_some() }))
        }),
    );
    client.register_function(
        "harness::session-tree",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({ "sessions": [] }))),
    );
    for id in ["harness::stop", "harness::metrics"] {
        client.register_function(
            id,
            RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
        );
    }
    for id in [
        "state::get",
        "state::set",
        "state::delete",
        "state::list",
        "engine::queue::enqueue",
        "harness::send",
        "harness::status",
        "harness::budget::get",
        "harness::budget::raise",
        "harness::budget::delete",
        "harness::session-tree",
        "harness::stop",
        "harness::metrics",
    ] {
        wait_registered(&client, id).await;
    }
    ObjectiveStack {
        client,
        store,
        ledgers,
        sends,
        raises,
        deletes,
    }
}

/// A one-node start request with `extra` merged in at the top level.
fn objective_start(extra: Value) -> functions::start::StartRequest {
    let mut request = json!({ "nodes": { "a": { "task": "t", "model": "m" } } });
    for (key, value) in extra.as_object().unwrap() {
        request[key] = value.clone();
    }
    serde_json::from_value(request).expect("a start request")
}

/// The run's first tick, which sends its node.
async fn first_tick(deps: &Deps, run_id: &str) {
    functions::tick::handle(
        deps,
        TickRequest {
            run_id: run_id.into(),
            step: 0,
            observer: false,
        },
    )
    .await
    .expect("the first tick");
}

fn run_key(run_id: &str) -> String {
    format!("{}/{run_id}", workflow::state::SCOPE_RUN)
}

/// Prevents: publishing a failed write, repeated housekeeping or chat details.
#[tokio::test]
async fn run_changes_follow_visible_writes_once_each() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let fail = Arc::new(AtomicBool::new(false));
    let (state, _, _) = kv_state(&engine.url, fail.clone()).await;
    let (host, _deps) = workflow_host(&engine.url);
    let observer = register_worker(&engine.url, named("workflow-test-changes"));
    wait_registered(&observer, ON_RUN_CHANGED_FN).await;
    let info = call(
        &observer,
        "engine::functions::info",
        json!({"function_id": ON_RUN_CHANGED_FN}),
    )
    .await
    .unwrap();
    assert_eq!(info["private"], true);
    for schema in ["request_schema", "response_schema"] {
        let fields = info[schema]["properties"].as_object().unwrap();
        assert_eq!(fields.len(), 4);
        for key in ["run_id", "status", "paused", "revision"] {
            assert!(fields.contains_key(key), "{schema}: {fields:?}");
        }
    }
    let target = "test::run-changed";
    let received = recorder(&observer, target);
    let handle = observe(
        &observer,
        Source::function(ON_RUN_CHANGED_FN),
        target,
        ObserverOptions::default(),
    )
    .await
    .expect("observe run changes");
    wait_until("the change observer", || {
        host.is_observed(ON_RUN_CHANGED_FN)
    })
    .await;

    let mut run = record("r-changes", RunStatus::Running);
    run.caller_session_id = Some("chat-a".into());
    run.title = Some("Draft a report".into());
    run.input = json!({"topic": "weather"});
    let save = workflow::state::put_run;
    save(&host, &run).await.unwrap();
    run.step += 1;
    run.updated_at += 1;
    save(&host, &run).await.unwrap();

    run.nodes.insert(
        "a".into(),
        NodeCheckpoint {
            state: NodeState::Running,
            session_id: Some("wf_r-changes_a@r0".into()),
            pending_at: Some(1),
            ..Default::default()
        },
    );
    save(&host, &run).await.unwrap();
    run.nodes.get_mut("a").unwrap().held_ms = 100;
    save(&host, &run).await.unwrap();
    run.paused = true;
    received.settle_at(2).await;
    fail.store(true, Ordering::SeqCst);
    assert!(save(&host, &run).await.is_err());
    received.settle_at(2).await;
    fail.store(false, Ordering::SeqCst);
    save(&host, &run).await.unwrap();
    run.paused = false;
    save(&host, &run).await.unwrap();
    run.nodes.get_mut("a").unwrap().state = NodeState::Skipped;
    save(&host, &run).await.unwrap();
    run.status = RunStatus::Failed;
    run.result_error = Some("No result".into());
    save(&host, &run).await.unwrap();
    save(&host, &run).await.unwrap();
    // Collecting it: nothing while the store is away, one event once it is gone.
    received.settle_at(6).await;
    fail.store(true, Ordering::SeqCst);
    assert!(workflow::state::delete_run(&host, &run).await.is_err());
    received.settle_at(6).await;
    fail.store(false, Ordering::SeqCst);
    workflow::state::delete_run(&host, &run).await.unwrap();

    let expected = [
        ("running", false),
        ("running", false),
        ("running", true),
        ("running", false),
        ("running", false),
        ("failed", false),
        ("failed", false),
    ];
    let mut events = received.settle_at(expected.len()).await;
    events.sort_by_key(|e| e["output"]["revision"].as_u64().unwrap());
    let mut previous = 0;
    for (event, (status, paused)) in events.iter().zip(expected) {
        let revision = event["output"]["revision"].as_u64().unwrap();
        assert!(revision > previous);
        previous = revision;
        assert_eq!(
            event["output"],
            json!({
                "run_id": run.run_id, "status": status, "paused": paused, "revision": revision
            })
        );
    }
    handle.dispose().await.unwrap();
    observer.shutdown_async().await;
    state.shutdown_async().await;
    host.shutdown_async().await;
}

/// The repository's own state worker, keeping everything in memory.
struct StateWorker(Child);

impl Drop for StateWorker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `None`: there is no state worker to test with here.
fn real_state(engine: &Engine) -> Option<StateWorker> {
    let built = concat!(env!("CARGO_MANIFEST_DIR"), "/../state/target/debug/state");
    let bin: PathBuf = std::env::var_os("III_STATE_BIN").map_or_else(|| built.into(), Into::into);
    if !bin.is_file() {
        assert!(
            !e2e_required(),
            "e2e requires a state worker (III_STATE_BIN)"
        );
        eprintln!("skipped: no state worker (III_STATE_BIN)");
        return None;
    }
    // It starts in another folder, and a relative path counts from this one.
    let bin = bin.canonicalize().expect("the state worker's path");
    let config = engine.dir.join("state.yaml");
    let memory = json!({"adapter": {"name": "kv", "config": {"store_method": "in_memory"}}});
    std::fs::write(&config, memory.to_string()).expect("the state worker's config");
    let child = Command::new(&bin)
        .args(["--url", &engine.url, "--config"])
        .arg(&config)
        .current_dir(&engine.dir)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    Some(StateWorker(child.expect("start the state worker")))
}

/// Prevents: an event that hangs on replies only the stand-in gives.
#[tokio::test]
async fn run_changes_follow_visible_writes_of_the_real_state_worker() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let Some(_state) = real_state(&engine) else {
        return;
    };
    let (host, _deps) = workflow_host(&engine.url);
    for id in ["state::get", "state::set", "state::delete"] {
        wait_registered(&host, id).await;
    }
    let observer = register_worker(&engine.url, named("workflow-test-real-changes"));
    wait_registered(&observer, ON_RUN_CHANGED_FN).await;
    let target = "test::real-run-changed";
    let received = recorder(&observer, target);
    let handle = observe(
        &observer,
        Source::function(ON_RUN_CHANGED_FN),
        target,
        ObserverOptions::default(),
    )
    .await
    .expect("observe run changes");
    wait_until("the change observer", || {
        host.is_observed(ON_RUN_CHANGED_FN)
    })
    .await;

    let save = workflow::state::put_run;
    let mut run = record("r-real", RunStatus::Running);
    save(&host, &run).await.unwrap();
    // Housekeeping: nothing of it shows.
    run.step += 1;
    run.updated_at += 1;
    save(&host, &run).await.unwrap();
    let node = NodeCheckpoint {
        state: NodeState::Running,
        pending_at: Some(1),
        ..Default::default()
    };
    run.nodes.insert("a".into(), node);
    save(&host, &run).await.unwrap();
    run.nodes.get_mut("a").unwrap().held_ms = 100;
    save(&host, &run).await.unwrap();
    run.paused = true;
    save(&host, &run).await.unwrap();
    save(&host, &run).await.unwrap();
    run.paused = false;
    run.status = RunStatus::Failed;
    save(&host, &run).await.unwrap();

    let expected = [
        ("running", false),
        ("running", false),
        ("running", true),
        ("failed", false),
    ];
    received
        .wait_for("the visible writes", expected.len())
        .await;
    sleep(QUIET).await;
    let mut events = received.all();
    events.sort_by_key(|e| e["output"]["revision"].as_u64().unwrap());
    let told: Vec<_> = events
        .iter()
        .map(|e| {
            let output = &e["output"];
            (output["status"].as_str(), output["paused"].as_bool())
        })
        .collect();
    let expected = expected.map(|(status, paused)| (Some(status), Some(paused)));
    assert_eq!(told, expected, "{events:?}");

    handle.dispose().await.unwrap();
    observer.shutdown_async().await;
    host.shutdown_async().await;
}

/// Prevents: a Workflows page whose observers a real engine refuses, or whose
/// filters let nothing through, or every chat's events.
#[tokio::test]
async fn the_pages_observers_hear_their_events_and_no_others() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (state, _, _) = kv_state(&engine.url, Arc::default()).await;
    let (host, _deps) = workflow_host(&engine.url);
    let target = "test::workflows-page";
    let sources = include_str!("../ui/src/page/sources.json")
        .replace("{target}", target)
        .replace("{run_id}", "r-page");
    let sources: Value = serde_json::from_str(&sources).unwrap();
    let source = |of: &Value| {
        let mut source = Source::function(of["function_id"].as_str().unwrap());
        if let Some(filters) = of.get("filters") {
            source = source.filters(filters.clone());
        }
        match of.get("capture") {
            Some(_) => source.capture([]),
            None => source.capture([Capture::Output]),
        }
    };
    let many = |key: &str| sources[key].as_array().unwrap().clone();
    let calls: Vec<Value> = [many("approvals"), many("turns")].concat();

    // Stand-ins for approval-gate's and the harness's events.
    let others = register_worker(&engine.url, named("workflow-test-events"));
    for of in &calls {
        let id = of["function_id"].as_str().unwrap();
        others.register_function(id, RegisterFunction::new(|v: Value| Ok::<_, Error>(v)));
        wait_registered(&others, id).await;
    }
    let page = register_worker(&engine.url, named("workflow-test-page"));
    wait_registered(&page, ON_RUN_CHANGED_FN).await;
    let ready = async |handle: ObserverHandle| {
        timeout(Duration::from_secs(10), handle.ready())
            .await
            .expect("the observer settles")
            .expect("the engine accepts it");
        handle
    };

    // The changes, and that the page's observer of them stands.
    let changes = recorder(&page, target);
    let of_state = source(&sources["observer_state"]);
    let mut handles =
        vec![ready(page.observe_with(of_state, target, ObserverOptions::default())).await];
    let of_runs = source(&sources["run_changed"]);
    let options = ObserverOptions::default().id(target);
    handles.push(ready(page.observe_with(of_runs, target, options)).await);
    wait_until("the page to hear that its observer stands", || {
        changes.all().iter().any(|event| {
            event["output"]["observer_id"] == target && event["output"]["state"] == "active"
        })
    })
    .await;
    workflow::state::put_run(&host, &record("r-page", RunStatus::Running))
        .await
        .unwrap();
    wait_until("the stored run", || {
        let all = changes.all();
        all.iter()
            .any(|event| event["output"]["run_id"] == "r-page")
    })
    .await;

    // The bells of the approvals and of an unfolded run's turns.
    let bell = "test::workflows-page-bell";
    let bells = recorder(&page, bell);
    for of in &calls {
        handles.push(ready(page.observe_with(source(of), bell, ObserverOptions::default())).await);
    }
    let of_a_chat = json!({ "session_id": "s_other", "session_metadata": {} });
    let of_a_step = json!({ "session_id": "wf_r-page_a@r0", "session_metadata": {} });
    let below_a_step = json!({
        "session_id": "s_sub", "session_metadata": { "parent_session_id": "wf_r-page_a@r0" }
    });
    let of_another_run = json!({ "session_id": "wf_r-other_a@r0", "session_metadata": {} });
    let send = async |sources: &str, input: &Value| {
        for of in many(sources) {
            let id = of["function_id"].as_str().unwrap();
            call(&host, id, input.clone()).await.unwrap();
        }
    };
    send("approvals", &of_a_chat).await;
    send("turns", &of_a_chat).await;
    send("turns", &of_another_run).await;
    send("approvals", &of_a_step).await;
    send("approvals", &below_a_step).await;
    send("turns", &of_a_step).await;
    bells.wait_for("the bells", 6).await;
    sleep(QUIET).await;
    assert_eq!(bells.all().len(), 6, "{:?}", bells.all());

    for handle in handles {
        handle.dispose().await.unwrap();
    }
    for client in [&page, &others, &state] {
        client.shutdown_async().await;
    }
    host.shutdown_async().await;
}

/// Prevents: accepting a chat observer of changes across all chats.
#[tokio::test]
async fn run_changes_refuse_a_chat_observer() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (host, _deps) = workflow_host(&engine.url);
    let agent = register_worker(&engine.url, named("harness"));
    let target = "harness::observer::deliver";
    let _received = recorder(&agent, target);
    wait_registered(&agent, ON_RUN_CHANGED_FN).await;
    wait_registered(&agent, target).await;
    let direct = call(
        &agent,
        ON_RUN_CHANGED_FN,
        json!({
            "run_id": "r", "status": "running", "paused": false, "revision": 1
        }),
    )
    .await;
    assert!(matches!(direct, Err(Error::Remote { code, .. }) if code == "FORBIDDEN"));
    let result = observe(
        &agent,
        Source::function(ON_RUN_CHANGED_FN),
        target,
        ObserverOptions::default(),
    )
    .await;
    assert!(
        matches!(result, Err(Error::Remote { message, .. }) if message.contains("Run changes are for the console"))
    );
    assert!(!host.is_observed(ON_RUN_CHANGED_FN));
    agent.shutdown_async().await;
    host.shutdown_async().await;
}

/// Prevents: burying a held run, hiding a failed approval check or showing
/// another chat's runs to an agent.
#[tokio::test]
async fn list_all_orders_two_chats_by_approval_and_reports_a_failed_check() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let caller = register_worker(&engine.url, named("workflow-test-list"));
    let list = functions::list_all::ID;
    wait_registered(&caller, list).await;

    for chat in ["chat-a", "chat-b"] {
        stack.store.lock().unwrap().insert(
            format!("harness_turn/{chat}"),
            json!({"session_id": chat, "options": {"functions": {"allow": ["shell::*"]}}}),
        );
    }
    let start = |extra: Value| functions::start::handle(&deps, objective_start(extra));
    let older = start(json!({
        "caller_session_id": "chat-a", "title": "Draft a report",
        "nodes": {
            "a": {"task": "Read", "model": "m"},
            "b": {"task": "Write", "model": "m", "reads": "a"}
        }
    }))
    .await
    .unwrap()
    .run_id;
    first_tick(&deps, &older).await;
    let newer = start(json!({"caller_session_id": "chat-b", "title": "Check tests"}))
        .await
        .unwrap()
        .run_id;
    first_tick(&deps, &newer).await;
    // Keep the order independent of the clock's resolution.
    for (id, at) in [(&older, 100), (&newer, 200)] {
        stack.store.lock().unwrap().get_mut(&run_key(id)).unwrap()["created_at"] = json!(at);
    }

    let page = || call(&caller, list, json!({}));
    let no_gate = page().await.unwrap();
    assert!(no_gate.get("approvals_unknown").is_none(), "{no_gate}");
    assert_eq!(no_gate["runs"][0]["run_id"], newer);
    assert_eq!(no_gate["runs"][1]["run_id"], older);
    assert_eq!(no_gate["runs"][0]["waiting_approval"], false);
    assert_eq!(no_gate["runs"][1]["waiting_approval"], false);

    let failing = Arc::new(AtomicBool::new(false));
    let fail = failing.clone();
    let held = workflow::ids::attempt_session_id(&older, "a", 0);
    stack.client.register_function(
        workflow::holds::LIST_PENDING_FN,
        RegisterFunction::new(move |_: Value| {
            if fail.load(Ordering::SeqCst) {
                return Err(Error::Handler("approval check failed".into()));
            }
            Ok(json!({"pending": [{
                "session_id": held, "function_call_id": "fc", "function_id": "shell::run",
                "pending_at": 300
            }]}))
        }),
    );
    wait_registered(&caller, workflow::holds::LIST_PENDING_FN).await;
    let checked = page().await.unwrap();
    assert_eq!(
        checked,
        json!({
            "total": 2,
            "runs": [
                {
                    "run_id": older, "caller_session_id": "chat-a", "title": "Draft a report",
                    "created_at": 100, "status": "awaiting_nodes", "paused": false,
                    "waiting_approval": true, "done": 0, "steps": 2, "result_error": null
                },
                {
                    "run_id": newer, "caller_session_id": "chat-b", "title": "Check tests",
                    "created_at": 200, "status": "awaiting_nodes", "paused": false,
                    "waiting_approval": false, "done": 0, "steps": 1, "result_error": null
                }
            ]
        })
    );

    failing.store(true, Ordering::SeqCst);
    let mut expected = no_gate;
    expected["approvals_unknown"] = json!(true);
    assert_eq!(page().await.unwrap(), expected);
    failing.store(false, Ordering::SeqCst);
    assert_eq!(page().await.unwrap(), checked);

    let refused = caller
        .call(CallRequest::new(list, json!({})).metadata(json!({"__harness_session": "chat-a"})))
        .await
        .expect_err("a chat must use its own list");
    assert!(
        refused
            .to_string()
            .contains("Use workflow::list from a chat"),
        "{refused}"
    );

    caller.shutdown_async().await;
    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

/// T7. Real: the engine, the worker's start, tick and status. Stand-ins: the
/// harness ledger (as the contract describes it), state and the queue.
#[tokio::test]
async fn a_second_run_of_an_objective_gets_only_what_the_first_left() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let start = |extra: Value| functions::start::handle(&deps, objective_start(extra));

    // The first run names the objective with its cap; its first node send
    // creates the ledger.
    let first = start(json!({"objective": "t7", "max_total_tokens": 1000}))
        .await
        .expect("the first run");
    assert!(first.budget.is_none(), "no ledger before the first send");
    first_tick(&deps, &first.run_id).await;
    assert_eq!(
        stack.ledgers.lock().unwrap()["wfo:t7"]["max_total_tokens"],
        1000
    );
    // Its generations used 600, then it ended.
    stack.ledgers.lock().unwrap().get_mut("wfo:t7").unwrap()["used"] = json!(600);
    stack
        .store
        .lock()
        .unwrap()
        .get_mut(&run_key(&first.run_id))
        .unwrap()["status"] = json!("failed");

    // A second run, and a resume of the first, get the 400 left of the same 1,000.
    let left = json!({"total": 1000, "used": 600, "reserved": 0, "remaining": 400});
    let mut later = Vec::new();
    for extra in [
        json!({"objective": "t7"}),
        json!({"objective": "t7", "from_run": first.run_id}),
        json!({"objective": "t7", "max_total_tokens": 1000}),
    ] {
        let run = start(extra.clone()).await.expect("a later run");
        let budget = json!(run.budget.expect("the objective's budget"));
        assert_eq!(budget["objective"], "t7", "{extra}: {budget}");
        assert_eq!(budget["max_total_tokens"], 1000, "{extra}: {budget}");
        assert_eq!(budget["tokens"], left, "{extra}: {budget}");
        first_tick(&deps, &run.run_id).await;
        later.push(run.run_id);
    }
    // Every node send joined the one ledger with the one cap: nothing renewed it.
    let sends = stack.sends.lock().unwrap().clone();
    assert_eq!(sends.len(), 4, "{sends:?}");
    for send in &sends {
        assert_eq!(
            send["options"]["budget_ledger"],
            json!({"id": "wfo:t7", "max_total_tokens": 1000}),
            "{send}"
        );
    }
    assert_eq!(stack.ledgers.lock().unwrap().len(), 1);
    // A resume that omits the objective is outside it: its own ledger, its own cap.
    let outside = start(json!({"from_run": first.run_id, "max_total_tokens": 1000}))
        .await
        .expect("a resume without the objective");
    assert!(outside.budget.is_none());
    first_tick(&deps, &outside.run_id).await;
    let sends = stack.sends.lock().unwrap().clone();
    assert_eq!(
        sends.last().unwrap()["options"]["budget_ledger"],
        json!({"id": format!("wf:{}", outside.run_id), "max_total_tokens": 1000})
    );
    // Nor can a start raise it.
    let err = start(json!({"objective": "t7", "max_total_tokens": 2000}))
        .await
        .expect_err("a start cannot change the objective's cap")
        .to_string();
    assert!(
        err.contains(
            "objective `t7` has a budget of max_total_tokens 1000, 600 tokens used; a start \
             cannot change it: omit the limits, or raise it with workflow::objective::raise"
        ),
        "{err}"
    );
    // workflow::status of a later run reads the objective's ledger.
    let status = functions::status::handle(
        &deps,
        functions::status::StatusRequest {
            run_id: later[0].clone(),
            details: false,
        },
    )
    .await
    .expect("status")
    .expect("the run");
    let budget = json!(status.budget);
    assert_eq!(budget["objective"], "t7", "{budget}");
    assert_eq!(budget["tokens"], left, "{budget}");
    assert_eq!(budget["stranded"], json!({"tokens": 0, "cost_usd": 0.0}));

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn an_idempotent_restart_of_a_spent_objective_still_returns_the_run() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let keyed = || {
        objective_start(json!({"objective": "spent", "max_total_tokens": 1000,
                               "idempotency_key": "k1"}))
    };
    let run = functions::start::handle(&deps, keyed())
        .await
        .expect("the run");
    stack.ledgers.lock().unwrap().insert(
        "wfo:spent".into(),
        json!({"max_total_tokens": 1000, "max_cost_usd": null, "used": 1000, "raised": false}),
    );

    let again = functions::start::handle(&deps, keyed())
        .await
        .expect("a replay returns its run");
    assert_eq!(again.run_id, run.run_id);
    let err = functions::start::handle(
        &deps,
        objective_start(json!({"objective": "spent", "max_total_tokens": 1000})),
    )
    .await
    .expect_err("a new start of a spent objective")
    .to_string();
    assert!(
        err.contains("objective `spent` is spent: 1000 of 1000 tokens used"),
        "{err}"
    );

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

/// A retry with the key that comes while the first start holds the key's lock,
/// before it stored the key, waits for it and gets its run, though the
/// objective is spent by then.
#[tokio::test]
async fn a_concurrent_retry_of_a_spent_objective_still_returns_the_run() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let keyed = |key: &str| {
        objective_start(json!({"objective": "race", "max_total_tokens": 1000,
                               "idempotency_key": key}))
    };
    let run = functions::start::handle(&deps, keyed("k1"))
        .await
        .expect("the run");
    stack.ledgers.lock().unwrap().insert(
        "wfo:race".into(),
        json!({"max_total_tokens": 1000, "max_cost_usd": null, "used": 1000, "raised": false}),
    );
    let idem = format!("{}/_anon|k1", workflow::state::SCOPE_IDEM);
    let key = stack.store.lock().unwrap().remove(&idem).expect("the key");
    let lock = deps.locks.guard(functions::start::IDEM_LOCK).await;

    let mut retry = std::pin::pin!(functions::start::handle(&deps, keyed("k1")));
    let early = timeout(Duration::from_secs(1), &mut retry).await;
    assert!(early.is_err(), "answered before the lock: {early:?}");
    stack.store.lock().unwrap().insert(idem, key);
    drop(lock);
    assert_eq!(retry.await.expect("the retry").run_id, run.run_id);

    // A new key still gets the refusal, and nothing is stored.
    let before = stack.store.lock().unwrap().clone();
    let err = functions::start::handle(&deps, keyed("k2"))
        .await
        .expect_err("a new key")
        .to_string();
    assert!(
        err.contains("objective `race` is spent: 1000 of 1000 tokens used"),
        "{err}"
    );
    assert_eq!(*stack.store.lock().unwrap(), before);

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

/// The harness keeps a cost cap in whole micro-dollars, rounded down: a later
/// run that omits it sends back what the ledger reports, and joins it.
#[tokio::test]
async fn a_later_run_of_a_cost_capped_objective_joins_its_ledger() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let start = |extra: Value| functions::start::handle(&deps, objective_start(extra));
    let first = start(json!({"objective": "usd", "max_cost_usd": 4.18}))
        .await
        .expect("the first run");
    first_tick(&deps, &first.run_id).await;
    let later = start(json!({"objective": "usd"}))
        .await
        .expect("a later run");
    assert!(later.budget.is_some());
    first_tick(&deps, &later.run_id).await;
    for run_id in [&first.run_id, &later.run_id] {
        let stored = stack.store.lock().unwrap()[&run_key(run_id)].clone();
        assert_eq!(stored["nodes"]["a"]["state"], "running", "{stored}");
    }

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn a_start_whose_objective_cannot_be_read_is_refused_and_stores_no_run() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    // With a limit, an unread ledger taken as "none yet" would start the run.
    let err = functions::start::handle(
        &deps,
        objective_start(json!({"objective": "unreadable", "max_total_tokens": 1000})),
    )
    .await
    .expect_err("a start whose objective cannot be read")
    .to_string();
    assert!(
        err.contains("harness::budget::get of objective `unreadable`: ")
            && err.contains("state::get timed out"),
        "{err}"
    );
    let store = stack.store.lock().unwrap().clone();
    for scope in [workflow::state::SCOPE_RUN, workflow::state::SCOPE_DEF] {
        let prefix = format!("{scope}/");
        assert!(!store.keys().any(|k| k.starts_with(&prefix)), "{store:?}");
    }
    assert!(stack.sends.lock().unwrap().is_empty());

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn collecting_a_run_keeps_its_objectives_ledger() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (_host, deps) = workflow_host(&engine.url);
    for (run_id, objective) in [("r-plain", None), ("r-objective", Some("keep"))] {
        let mut ended = record(run_id, RunStatus::Completed);
        ended.budget = Some(workflow::budget::RunBudget {
            max_total_tokens: Some(1000),
            objective: objective.map(str::to_string),
            ..Default::default()
        });
        stack
            .store
            .lock()
            .unwrap()
            .insert(run_key(run_id), serde_json::to_value(&ended).unwrap());
    }
    functions::sweep::handle(&deps, functions::sweep::SweepEvent::default())
        .await
        .expect("sweep");
    assert_eq!(*stack.deletes.lock().unwrap(), [json!("wf:r-plain")]);
    for run_id in ["r-plain", "r-objective"] {
        assert!(!stack.store.lock().unwrap().contains_key(&run_key(run_id)));
    }
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn a_raise_goes_through_the_harness_and_shows_in_status() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    stack.ledgers.lock().unwrap().insert(
        "wfo:r".into(),
        json!({"max_total_tokens": 1000, "max_cost_usd": null, "used": 600, "raised": false}),
    );
    let run = functions::start::handle(&deps, objective_start(json!({"objective": "r"})))
        .await
        .expect("a run of the objective");

    // Through the engine, as an agent's call would come once a person approved it.
    let raised = call(
        &stack.client,
        functions::objective::RAISE_ID,
        json!({"objective": "r", "max_total_tokens": 1500}),
    )
    .await
    .expect("the raise");
    let tokens = json!({"total": 1500, "used": 600, "reserved": 0, "remaining": 900});
    assert_eq!(
        raised,
        json!({"objective": "r", "max_total_tokens": 1500, "tokens": tokens,
               "cost_usd": {"total": null, "used": 0.0, "reserved": 0.0, "remaining": null},
               "stranded": {"tokens": 0, "cost_usd": 0.0}, "open": 0})
    );
    // The start probed the function on `wf:probe` first. The engine adds
    // `_caller_worker_id` to what the harness receives, so the harness's raise
    // request must take a field it does not know.
    let mut sent = stack.raises.lock().unwrap().last().cloned().unwrap();
    assert!(
        sent.as_object_mut()
            .unwrap()
            .remove("_caller_worker_id")
            .is_some(),
        "{sent}"
    );
    assert_eq!(
        sent,
        json!({"id": "wfo:r", "max_total_tokens": 1500, "max_cost_usd": null})
    );

    let status = functions::status::handle(
        &deps,
        functions::status::StatusRequest {
            run_id: run.run_id.clone(),
            details: false,
        },
    )
    .await
    .expect("status")
    .expect("the run");
    let budget = json!(status.budget);
    assert_eq!(budget["max_total_tokens"], 1500, "{budget}");
    assert_eq!(budget["tokens"], tokens, "{budget}");
    // The run's sessions keep the cap they started with, which the raised
    // ledger still takes.
    first_tick(&deps, &run.run_id).await;
    let sends = stack.sends.lock().unwrap().clone();
    assert_eq!(
        sends[0]["options"]["budget_ledger"],
        json!({"id": "wfo:r", "max_total_tokens": 1000})
    );
    let stored = stack.store.lock().unwrap()[&run_key(&run.run_id)].clone();
    assert_eq!(stored["nodes"]["a"]["state"], "running", "{stored}");

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn a_raise_below_the_limit_on_an_uncapped_dimension_or_of_a_missing_objective_is_refused() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, _deps) = workflow_host(&engine.url);
    wait_registered(&stack.client, functions::objective::RAISE_ID).await;
    let row = json!({"max_total_tokens": 1000, "max_cost_usd": null, "used": 0, "raised": false});
    stack
        .ledgers
        .lock()
        .unwrap()
        .insert("wfo:r".into(), row.clone());
    for (args, want) in [
        (
            json!({"objective": "r", "max_total_tokens": 900}),
            "workflow::objective::raise: objective `r`: ",
        ),
        (
            json!({"objective": "r", "max_total_tokens": 900}),
            "max_total_tokens cannot be lowered: a raise must be at least the stored limit",
        ),
        (
            json!({"objective": "r", "max_cost_usd": 2.0}),
            "max_cost_usd cannot be raised: the ledger has no max_cost_usd cap",
        ),
        (
            json!({"objective": "gone", "max_total_tokens": 2000}),
            "workflow::objective::raise: no objective `gone`: the first workflow::start that \
             names it with a limit creates it",
        ),
        (
            json!({"objective": "r"}),
            "give max_total_tokens, max_cost_usd or max_parallel",
        ),
        (
            json!({"objective": "r s", "max_total_tokens": 2000}),
            "`objective` must be 1 to 100 characters",
        ),
    ] {
        let err = call(&stack.client, functions::objective::RAISE_ID, args.clone())
            .await
            .expect_err("refused")
            .to_string();
        assert!(err.contains(want), "{args}: {err}");
    }
    assert_eq!(stack.ledgers.lock().unwrap()["wfo:r"], row);

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

/// A harness with run ledgers but no `harness::budget::raise` (the stand-in of
/// the MOT-6023 test): nothing could raise an objective, so it is refused.
#[tokio::test]
async fn an_objective_needs_a_harness_that_can_raise_it() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let (fake, _store, _sends, _deletes) = budget_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let err = functions::start::handle(
        &deps,
        objective_start(json!({"objective": "o", "max_total_tokens": 1000})),
    )
    .await
    .expect_err("no raise on this harness")
    .to_string();
    assert!(
        err.contains(
            "this run names an objective, but the harness refused or lacks harness::budget::raise"
        ) && err.contains("update the harness worker"),
        "{err}"
    );
    host.shutdown_async().await;
    fake.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// max_parallel: generations in flight across an objective's runs (MOT-6192)
// ---------------------------------------------------------------------------

async fn status_budget(deps: &Deps, run_id: &str) -> Value {
    let status = functions::status::handle(
        deps,
        functions::status::StatusRequest {
            run_id: run_id.into(),
            details: false,
        },
    )
    .await
    .expect("status")
    .expect("the run");
    json!(status.budget)
}

/// Real: the engine, the worker's start, tick and status. Stand-ins: the
/// harness ledger, state and the queue.
#[tokio::test]
async fn max_parallel_reaches_the_harness_and_shows_in_status() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let start = |extra: Value| functions::start::handle(&deps, objective_start(extra));

    // Alone, it is the first run's limit; the first node send creates the ledger.
    let first = start(json!({"objective": "mp", "max_parallel": 2}))
        .await
        .expect("the first run");
    assert!(first.budget.is_none(), "no ledger before the first send");
    first_tick(&deps, &first.run_id).await;
    assert_eq!(
        stack.sends.lock().unwrap()[0]["options"]["budget_ledger"],
        json!({"id": "wfo:mp", "max_parallel": 2})
    );
    // One generation in flight.
    stack.ledgers.lock().unwrap().get_mut("wfo:mp").unwrap()["open"] = json!(1);
    assert_eq!(
        status_budget(&deps, &first.run_id).await,
        json!({"objective": "mp", "max_parallel": 2, "open": 1,
               "tokens": {"total": null, "used": 0, "reserved": 0, "remaining": null},
               "cost_usd": {"total": null, "used": 0.0, "reserved": 0.0, "remaining": null},
               "stranded": {"tokens": 0, "cost_usd": 0.0}})
    );

    // A later run omits it and takes the ledger's, or repeats it.
    for extra in [
        json!({"objective": "mp"}),
        json!({"objective": "mp", "max_parallel": 2}),
    ] {
        let run = start(extra.clone()).await.expect("a later run");
        let budget = json!(run.budget.expect("the objective's budget"));
        assert_eq!(
            (&budget["max_parallel"], &budget["open"]),
            (&json!(2), &json!(1)),
            "{extra}: {budget}"
        );
        first_tick(&deps, &run.run_id).await;
        assert_eq!(
            stack.sends.lock().unwrap().last().unwrap()["options"]["budget_ledger"],
            json!({"id": "wfo:mp", "max_parallel": 2}),
            "{extra}"
        );
    }
    // Another value is another limit.
    let err = start(json!({"objective": "mp", "max_parallel": 3}))
        .await
        .expect_err("a start cannot change it")
        .to_string();
    assert!(
        err.contains(
            "objective `mp` has a budget of max_parallel 2; a start cannot change it: omit the \
             limits, or raise it with workflow::objective::raise"
        ),
        "{err}"
    );
    // So is a value on an objective created without one.
    let tokens = start(json!({"objective": "mt", "max_total_tokens": 1000}))
        .await
        .expect("a run of a token cap");
    first_tick(&deps, &tokens.run_id).await;
    let err = start(json!({"objective": "mt", "max_parallel": 2}))
        .await
        .expect_err("a dimension the objective lacks")
        .to_string();
    assert!(
        err.contains("objective `mt` has a budget of max_total_tokens 1000, 0 tokens used;"),
        "{err}"
    );

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

#[tokio::test]
async fn a_raise_changes_max_parallel() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = objective_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    wait_registered(&stack.client, functions::objective::RAISE_ID).await;
    stack.ledgers.lock().unwrap().insert(
        "wfo:p".into(),
        json!({"max_total_tokens": 1000, "max_cost_usd": null, "max_parallel": 2,
               "used": 0, "raised": false}),
    );
    let run = functions::start::handle(&deps, objective_start(json!({"objective": "p"})))
        .await
        .expect("a run of the objective");
    assert_eq!(json!(run.budget)["max_parallel"], 2);
    let raise = |args: Value| call(&stack.client, functions::objective::RAISE_ID, args);

    // Down, then up.
    let lowered = raise(json!({"objective": "p", "max_parallel": 1}))
        .await
        .expect("lowered");
    assert_eq!(
        (&lowered["max_parallel"], &lowered["max_total_tokens"]),
        (&json!(1), &json!(1000))
    );
    let mut sent = stack.raises.lock().unwrap().last().cloned().unwrap();
    sent.as_object_mut().unwrap().remove("_caller_worker_id");
    assert_eq!(
        sent,
        json!({"id": "wfo:p", "max_total_tokens": null, "max_cost_usd": null, "max_parallel": 1})
    );
    raise(json!({"objective": "p", "max_parallel": 4}))
        .await
        .expect("raised");
    assert_eq!(status_budget(&deps, &run.run_id).await["max_parallel"], 4);
    // The run started at 2 keeps sending 2, which the raised ledger takes; a
    // new run takes 4.
    first_tick(&deps, &run.run_id).await;
    let stored = stack.store.lock().unwrap()[&run_key(&run.run_id)].clone();
    assert_eq!(stored["nodes"]["a"]["state"], "running", "{stored}");
    assert_eq!(
        stack.sends.lock().unwrap()[0]["options"]["budget_ledger"]["max_parallel"],
        2
    );
    let later = functions::start::handle(&deps, objective_start(json!({"objective": "p"})))
        .await
        .expect("a later run");
    assert_eq!(json!(later.budget)["max_parallel"], 4);

    // Below 1 the harness refuses it; the ledger keeps 4.
    let err = raise(json!({"objective": "p", "max_parallel": 0}))
        .await
        .expect_err("0")
        .to_string();
    assert!(
        err.contains("workflow::objective::raise: objective `p`: ")
            && err.contains("max_parallel must be at least 1"),
        "{err}"
    );
    assert_eq!(stack.ledgers.lock().unwrap()["wfo:p"]["max_parallel"], 4);
    // It can be set on an objective created without it.
    stack.ledgers.lock().unwrap().insert(
        "wfo:q".into(),
        json!({"max_total_tokens": 1000, "max_cost_usd": null, "used": 0, "raised": false}),
    );
    let set = raise(json!({"objective": "q", "max_parallel": 3}))
        .await
        .expect("set");
    assert_eq!(set["max_parallel"], 3);

    host.shutdown_async().await;
    stack.client.shutdown_async().await;
}

// ---------------------------------------------------------------------------
// Profile digests: `from_run` reruns a node whose profile changed (MOT-6192)
// ---------------------------------------------------------------------------

/// Agent profiles the stand-in `directory::agents::get` serves, by id.
type Profiles = Arc<Mutex<HashMap<String, Value>>>;

struct ProfileStack {
    state: IIIClient,
    directory: IIIClient,
    store: Runs,
    profiles: Profiles,
    /// Every id the directory was asked for.
    reads: Arc<Mutex<Vec<String>>>,
    /// The most reads the directory served at once.
    peak: Arc<AtomicUsize>,
}

/// State (`scope/key`), a queue that accepts and runs nothing, and a directory
/// that serves `profiles`, each read taking 50 ms, and fails the read of any
/// other id.
async fn profile_stack(url: &str) -> ProfileStack {
    let (state, store, _log) = kv_state(url, Arc::default()).await;
    let directory = register_worker(url, named("workflow-test-directory"));
    let (profiles, reads): (Profiles, Arc<Mutex<Vec<String>>>) = Default::default();
    let (live, peak) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (p, r, pk) = (profiles.clone(), reads.clone(), peak.clone());
    directory.register_function(
        "directory::agents::get",
        RegisterFunction::new_async(move |req: Value| {
            let (p, r, live, pk) = (p.clone(), r.clone(), live.clone(), pk.clone());
            async move {
                let id = req["id"].as_str().unwrap_or_default().to_string();
                r.lock().unwrap().push(id.clone());
                pk.fetch_max(live.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                sleep(Duration::from_millis(50)).await;
                live.fetch_sub(1, Ordering::SeqCst);
                p.lock()
                    .unwrap()
                    .get(&id)
                    .cloned()
                    .ok_or_else(|| Error::Handler(format!("no agent profile `{id}`")))
            }
        }),
    );
    directory.register_function(
        "engine::queue::enqueue",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
    );
    for id in ["directory::agents::get", "engine::queue::enqueue"] {
        wait_registered(&directory, id).await;
    }
    ProfileStack {
        state,
        directory,
        store,
        profiles,
        reads,
        peak,
    }
}

impl ProfileStack {
    async fn shutdown(self) {
        self.state.shutdown_async().await;
        self.directory.shutdown_async().await;
    }

    fn run(&self, run_id: &str) -> WorkflowRunRecord {
        serde_json::from_value(self.store.lock().unwrap()[&run_key(run_id)].clone()).unwrap()
    }

    /// Ends the run completed, each node done with a result.
    fn complete(&self, run_id: &str) {
        let mut run = self.run(run_id);
        let mut store = self.store.lock().unwrap();
        for uid in ["a", "b", "c", "d", "e"] {
            let key = workflow::ids::node_result_key(run_id, uid);
            store.insert(
                format!("{}/{key}", workflow::state::SCOPE_RESULT),
                json!(format!("{uid} out")),
            );
            run.nodes.insert(
                uid.into(),
                NodeCheckpoint {
                    state: NodeState::Done,
                    result_ref: Some(key),
                    ..NodeCheckpoint::default()
                },
            );
        }
        run.status = RunStatus::Completed;
        store.insert(run_key(run_id), serde_json::to_value(&run).unwrap());
    }

    /// The node uids `run_id` reused.
    fn reused(&self, run_id: &str) -> Vec<String> {
        let run = self.run(run_id);
        run.nodes
            .into_iter()
            .filter(|(_, cp)| cp.reused)
            .map(|(uid, _)| uid)
            .collect()
    }
}

/// A `directory::agents::get` reply.
fn agent_profile(id: &str, prompt: &str) -> Value {
    json!({"id": id, "name": id, "description": "A profile.", "logo": null,
           "system_prompt": prompt, "skills": [], "unknown_skills": [], "functions": [],
           "unknown_functions": [], "model": null, "reasoning_effort": null, "icon": null,
           "color": null, "extends": null, "source": {"kind": "local"},
           "modified_at": "2026-12-15T00:00:00Z"})
}

/// `a` and `e` run as `worker`, `c` as `checker`; `b` reads `a`; `d` has no profile.
fn profiled_start(from_run: Option<&str>) -> functions::start::StartRequest {
    serde_json::from_value(json!({
        "nodes": {
            "a": {"task": "Build.", "model": "m", "profile": "worker"},
            "b": {"task": "Report.", "model": "m", "reads": "a"},
            "c": {"task": "Check.", "model": "m", "profile": "checker"},
            "d": {"task": "Note.", "model": "m"},
            "e": {"task": "Other.", "model": "m", "profile": "worker"}
        },
        "from_run": from_run
    }))
    .expect("a start request")
}

fn is_digest(value: &str) -> bool {
    value.len() == 16 && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// Real: the engine and the worker's start. Stand-ins: state, the queue and
/// the directory.
#[tokio::test]
async fn an_edited_profile_reruns_its_nodes_and_what_reads_them() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = profile_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    for id in ["worker", "checker"] {
        stack
            .profiles
            .lock()
            .unwrap()
            .insert(id.into(), agent_profile(id, "You do the work."));
    }
    let src = functions::start::handle(&deps, profiled_start(None))
        .await
        .expect("the source run")
        .run_id;
    let digests = stack.run(&src).profile_digests;
    assert_eq!(
        digests.keys().collect::<Vec<_>>(),
        ["checker", "worker"],
        "{digests:?}"
    );
    assert!(digests.values().all(|d| is_digest(d)), "{digests:?}");
    stack.complete(&src);

    stack.profiles.lock().unwrap().get_mut("worker").unwrap()["system_prompt"] =
        json!("You do the work, then test it.");
    let edited = functions::start::handle(&deps, profiled_start(Some(&src)))
        .await
        .expect("a rerun")
        .run_id;
    assert_eq!(stack.reused(&edited), ["c", "d"]);
    assert_ne!(
        stack.run(&edited).profile_digests["worker"],
        digests["worker"]
    );

    // A profile the new start could not read is not known unchanged: rerun.
    stack.profiles.lock().unwrap().remove("worker");
    let unread = functions::start::handle(&deps, profiled_start(Some(&src)))
        .await
        .expect("a rerun without the worker profile")
        .run_id;
    assert_eq!(stack.reused(&unread), ["c", "d"]);
    assert!(!stack.run(&unread).profile_digests.contains_key("worker"));

    host.shutdown_async().await;
    stack.shutdown().await;
}

#[tokio::test]
async fn an_unchanged_profile_is_reused() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = profile_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    for id in ["worker", "checker"] {
        stack
            .profiles
            .lock()
            .unwrap()
            .insert(id.into(), agent_profile(id, "You do the work."));
    }
    let src = functions::start::handle(&deps, profiled_start(None))
        .await
        .expect("the source run")
        .run_id;
    stack.complete(&src);
    // Fields the harness does not read changed: the file was touched.
    {
        let mut profiles = stack.profiles.lock().unwrap();
        let worker = profiles.get_mut("worker").unwrap();
        worker["description"] = json!("Builds things.");
        worker["modified_at"] = json!("2026-12-16T00:00:00Z");
    }
    let again = functions::start::handle(&deps, profiled_start(Some(&src)))
        .await
        .expect("a rerun")
        .run_id;
    assert_eq!(stack.reused(&again), ["a", "b", "c", "d", "e"]);
    assert_eq!(
        stack.run(&again).profile_digests,
        stack.run(&src).profile_digests
    );

    host.shutdown_async().await;
    stack.shutdown().await;
}

#[tokio::test]
async fn a_failed_profile_read_does_not_fail_the_start() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = profile_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    // `checker` is not served: its read fails.
    stack
        .profiles
        .lock()
        .unwrap()
        .insert("worker".into(), agent_profile("worker", "You do the work."));
    let keyed = || {
        let mut req = profiled_start(None);
        req.idempotency_key = Some("k1".into());
        req
    };
    let run = functions::start::handle(&deps, keyed())
        .await
        .expect("the start")
        .run_id;
    let digests = stack.run(&run).profile_digests;
    assert_eq!(
        digests.keys().collect::<Vec<_>>(),
        ["worker"],
        "{digests:?}"
    );
    // Each distinct profile is read once.
    let mut reads = stack.reads.lock().unwrap().clone();
    reads.sort();
    assert_eq!(reads, ["checker", "worker"]);
    // A repeated key returns the run and reads nothing.
    let again = functions::start::handle(&deps, keyed())
        .await
        .expect("the replay")
        .run_id;
    assert_eq!(again, run);
    assert_eq!(stack.reads.lock().unwrap().len(), 2);

    host.shutdown_async().await;
    stack.shutdown().await;
}

#[tokio::test]
async fn a_start_reads_at_most_sixteen_profiles_at_once() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let stack = profile_stack(&engine.url).await;
    let (host, deps) = workflow_host(&engine.url);
    let mut nodes = serde_json::Map::new();
    for i in 0..20 {
        let id = format!("p{i:02}");
        stack
            .profiles
            .lock()
            .unwrap()
            .insert(id.clone(), agent_profile(&id, "You do the work."));
        nodes.insert(
            format!("n{i:02}"),
            json!({"task": "t", "model": "m", "profile": id}),
        );
    }
    let req = serde_json::from_value(json!({ "nodes": nodes })).expect("a start request");
    let run = functions::start::handle(&deps, req)
        .await
        .expect("the start")
        .run_id;
    assert_eq!(stack.run(&run).profile_digests.len(), 20);
    let peak = stack.peak.load(Ordering::SeqCst);
    assert!((2..=16).contains(&peak), "{peak} reads at once");

    host.shutdown_async().await;
    stack.shutdown().await;
}

/// Prevents: a run that goes on after its caller was stopped. The Stop ends the wait of
/// a node at its usage limit and leaves its turn `failed`, which a tolerant node gets
/// over: what reads it would start.
#[tokio::test]
async fn a_stopped_caller_ends_a_run_whose_tolerant_node_waited_for_its_limit() {
    let Some(engine) = engine_or_skip().await else {
        return;
    };
    let run_id = "r-waited";
    for (caller, code, ends) in [
        ("cancelled", "llm.usage_limit", true),
        ("running", "llm.usage_limit", false),
        // Nothing waits for this one, so the caller isn't asked.
        ("cancelled", "llm.invalid_request", false),
    ] {
        let a = workflow::ids::attempt_session_id(run_id, "a", 0);
        let of_a = a.clone();
        let (fake, store, sends, _) = run_stack(&engine.url, move |session_id| {
            if session_id == of_a {
                json!({"status": "failed", "observing": false, "result_error": "no",
                       "failure": {"code": code, "retryable": false}})
            } else {
                json!({ "status": if session_id == "caller" { caller } else { "running" } })
            }
        })
        .await;
        let (host, deps) = workflow_host(&engine.url);
        let run_key = run_key(run_id);
        let mut run = record(run_id, RunStatus::AwaitingNodes);
        run.step = 0;
        run.caller_session_id = Some("caller".into());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let running = NodeCheckpoint {
            state: NodeState::Running,
            session_id: Some(a),
            pending_at: Some(now.as_millis() as i64),
            ..Default::default()
        };
        run.nodes.insert("a".into(), running);
        {
            let mut rows = store.lock().unwrap();
            rows.insert(run_key.clone(), serde_json::to_value(&run).unwrap());
            rows.insert(
                format!("{}/{run_id}", workflow::state::SCOPE_DEF),
                json!({
                    "nodes": {
                        "a": { "agent": { "model": "m" }, "input": { "from": "run_input" },
                               "on_error": "continue" },
                        "b": { "agent": { "model": "m" }, "input": { "from": "node:a" } }
                    },
                    "output": { "from": "node:b" }
                }),
            );
        }
        first_tick(&deps, run_id).await;
        let stored = store.lock().unwrap()[&run_key].clone();
        let case = format!("caller {caller}, {code}: {stored}");
        assert_eq!(stored["nodes"]["a"]["state"], "failed", "{case}");
        assert_eq!(stored["abort"] == true, ends, "{case}");
        assert_eq!(stored["status"] == "cancelled", ends, "{case}");
        assert_eq!(sends.lock().unwrap().is_empty(), ends, "{case}");
        host.shutdown_async().await;
        fake.shutdown_async().await;
    }
}

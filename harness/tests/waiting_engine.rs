//! `harness::waiting::list` and `harness::waiting::stop`, called over a real engine
//! (`III_ENGINE_BIN`, or `iii` on PATH; skipped without one). The workers behind them
//! (state, sessions, the shell, another harness) are stand-ins. What the shell's says and
//! takes is in `fixtures/shell_work.json`, which the real one is held to as well
//! (`ide/tests/harness_work.rs`). Held here:
//!
//! - the list reads across those workers, and names the part it could not read;
//! - `harness::on-waiting-changed` rings when a command ends or becomes a server, so no
//!   client has to read on a timer;
//! - a Stop reaches the worker the entry is from, and one with `ask_first` is refused until
//!   the person was asked.

#[path = "support/engine.rs"]
mod engine;

use engine::{Engine, isolated_engine_028, worker_options};

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use harness::bindings::Binding;
use harness::config::WorkerConfig;
use harness::deps::Deps;
use harness::events::TurnEvents;
use iii_sdk::{
    CallAction, CallRequest, Capture, IIIClient, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const LIST: &str = "harness::waiting::list";
const STOP: &str = "harness::waiting::stop";
/// Where the stand-in for the sessions keeps the sub-agents.
const CHILDREN: &str = "test children";

fn on(worker: &IIIClient, id: &str, answer: impl Fn(Value) -> Value + Send + Sync + 'static) {
    worker.register_function(
        id,
        RegisterFunction::new(move |data: Value| Ok::<_, iii_sdk::Error>(answer(data))),
    );
}

/// An event function: what it is called with is what its observers get.
fn event(worker: &IIIClient, id: &str) {
    worker.register_function(
        id,
        RegisterFunction::new(|event: Value| Ok::<_, iii_sdk::Error>(event)).private(),
    );
}

async fn connect(worker: &IIIClient) {
    worker
        .wait_until_registered(Duration::from_secs(10))
        .await
        .expect("registered");
}

async fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !holds() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

type Rows = Arc<Mutex<BTreeMap<(String, String), Value>>>;

/// State and sessions. `cc` runs in the harness `other`.
async fn backends(engine: &Engine, rows: &Rows) -> IIIClient {
    let worker = register_worker(&engine.url, worker_options("backends"));
    let key = |data: &Value| {
        let text = |name: &str| data[name].as_str().unwrap_or_default().to_string();
        (text("scope"), text("key"))
    };
    for private in ["", "harness::"] {
        let id = |name: &str| format!("{private}state::{name}");
        let at = rows.clone();
        on(&worker, &id("get"), move |data| {
            at.lock()
                .unwrap()
                .get(&key(&data))
                .cloned()
                .unwrap_or_default()
        });
        let at = rows.clone();
        on(&worker, &id("set"), move |data| {
            at.lock().unwrap().insert(key(&data), data["value"].clone());
            json!({})
        });
        let at = rows.clone();
        on(&worker, &id("delete"), move |data| {
            at.lock().unwrap().remove(&key(&data));
            json!({})
        });
        let at = rows.clone();
        on(&worker, &id("list"), move |data| {
            let at = at.lock().unwrap();
            let of_scope = at.iter().filter(|((scope, _), _)| data["scope"] == **scope);
            of_scope.map(|(_, row)| row.clone()).collect()
        });
    }
    let at = rows.clone();
    on(&worker, "harness::state::compare-and-set", move |data| {
        let mut at = at.lock().unwrap();
        let current = at.get(&key(&data)).cloned().unwrap_or_default();
        let swapped = current == data["expected"];
        // As an older state worker does: a deleted record leaves its key, with `null`.
        if swapped {
            at.insert(key(&data), data["value"].clone());
        }
        json!({ "swapped": swapped, "current": current })
    });
    on(
        &worker,
        "state::claim-namespace",
        |_| json!({ "claimed": true }),
    );
    on(&worker, "session::get", |data| {
        let harness = if data["session_id"] == "cc" {
            "other"
        } else {
            ""
        };
        json!({ "meta": { "session_id": data["session_id"], "title": "", "harness": harness,
            "metadata": {} } })
    });
    let at = rows.clone();
    on(&worker, "session::list", move |data| {
        let parent = &data["metadata"]["parent_session_id"];
        let at = at.lock().unwrap();
        let children = at.iter().filter(|((scope, _), _)| scope == CHILDREN);
        let children = children.map(|(_, child)| child.clone());
        let of = |child: &Value| child["metadata"]["parent_session_id"] == *parent;
        json!({ "sessions": children.filter(of).collect::<Vec<_>>() })
    });
    event(&worker, "session::on-status-changed");
    on(
        &worker,
        "session::append",
        |data| json!({ "entry_id": data["entry_id"] }),
    );
    connect(&worker).await;
    worker
}

/// A worker that runs commands: what runs, and the stops it was asked for.
#[derive(Clone, Default)]
struct Runs {
    commands: Arc<Mutex<Vec<Value>>>,
    servers: Arc<Mutex<Vec<Value>>>,
    /// The machine doesn't say who listens on its ports.
    no_ports: Arc<AtomicBool>,
    stops: Arc<Mutex<Vec<(String, Value)>>>,
}

impl Runs {
    fn stopped(&self, id: &str, data: Value, answer: Value) -> Value {
        self.stops.lock().unwrap().push((id.to_string(), data));
        answer
    }
    fn stops(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut *self.stops.lock().unwrap())
    }
}

/// One call or event of the real shell.
fn work(name: &str) -> Value {
    let work: Value =
        serde_json::from_str(include_str!("fixtures/shell_work.json")).expect("the shell's work");
    work[name].clone()
}

fn changed(mut row: Value, change: Value) -> Value {
    let change = change.as_object().unwrap().clone();
    row.as_object_mut().unwrap().extend(change);
    row
}

fn job(id: &str) -> Value {
    let row = work("list_jobs")["answer"]["jobs"][0].clone();
    changed(row, json!({ "id": format!("{id}@1"), "job_id": id }))
}

fn server(change: Value) -> Value {
    changed(work("list_servers")["answer"]["servers"][0].clone(), change)
}

/// Answers `name` of the shell's work, once the harness asks for it as the real one is asked.
fn does(
    worker: &IIIClient,
    name: &'static str,
    answer: impl Fn(Value) -> Value + Send + Sync + 'static,
) {
    let call = work(name);
    let id = call["function_id"].as_str().unwrap().to_string();
    on(worker, &id, move |data| {
        let asked = data.as_object().expect("an object");
        let known = call["payload"].as_object().unwrap();
        // The harness and the engine add names of their own; none of the shell's is missing.
        for (field, value) in known {
            let has = asked.get(field).map(std::mem::discriminant);
            assert_eq!(has, Some(std::mem::discriminant(value)), "{name}: {field}");
        }
        changed(call["answer"].clone(), answer(data))
    });
}

async fn shell(engine: &Engine, runs: &Runs) -> IIIClient {
    let worker = register_worker(&engine.url, worker_options("shell"));
    on(&worker, "shell::exec_bg", |_| json!({}));
    let of = runs.clone();
    does(&worker, "list_jobs", move |data| {
        let jobs = of.commands.lock().unwrap().clone();
        let asked = data["session_ids"].as_array().cloned().unwrap_or_default();
        let jobs = jobs
            .into_iter()
            .filter(|job| asked.contains(&job["session_id"]));
        json!({ "jobs": jobs.collect::<Vec<_>>() })
    });
    let of = runs.clone();
    does(&worker, "list_servers", move |_| {
        let supported = !of.no_ports.load(Ordering::SeqCst);
        json!({ "servers": *of.servers.lock().unwrap(), "supported": supported })
    });
    let of = runs.clone();
    does(&worker, "stop_job", move |data| {
        of.stopped("shell::background::stop", data, json!({}))
    });
    let of = runs.clone();
    does(&worker, "stop_server", move |data| {
        of.stopped("shell::servers::stop", data, json!({}))
    });
    event(&worker, "shell::on-job-finished");
    event(&worker, "shell::background::on-changed");
    event(&worker, "shell::servers::on-changed");
    connect(&worker).await;
    worker
}

/// The harness `other`, whose agent runs commands of its own.
async fn other_harness(engine: &Engine, runs: &Runs) -> IIIClient {
    let worker = register_worker(&engine.url, worker_options("other"));
    on(&worker, "other::harness::turn", |_| json!({}));
    let of = runs.clone();
    on(
        &worker,
        "other::background::list",
        move |_| json!({ "items": *of.commands.lock().unwrap(), "now_ms": 1 }),
    );
    let of = runs.clone();
    on(&worker, "other::background::stop", move |data| {
        of.stopped("other::background::stop", data, json!({}))
    });
    event(&worker, "other::background::on-changed");
    connect(&worker).await;
    worker
}

async fn harness(engine: &Engine) -> Arc<Deps> {
    let iii = Arc::new(register_worker(&engine.url, worker_options("harness")));
    let cfg = WorkerConfig {
        session_timeout_ms: 5_000,
        dispatch_timeout_ms: 5_000,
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
    connect(&iii).await;
    harness::discovery::seed(&iii, &deps.functions, 5_000, &tokio::sync::Notify::new()).await;
    harness::functions::waiting::start_needs_person(&deps);
    harness::background::register(&deps);
    deps
}

/// A client that shows the list, and what rang for it.
struct Client {
    iii: IIIClient,
    rang: Arc<Mutex<Vec<String>>>,
}

impl Client {
    async fn new(engine: &Engine) -> Self {
        let iii = register_worker(&engine.url, worker_options("client"));
        let rang: Arc<Mutex<Vec<String>>> = Arc::default();
        let heard = rang.clone();
        on(&iii, "client::rang", move |event| {
            let session_id = event["input"]["session_id"].as_str().unwrap_or_default();
            heard.lock().unwrap().push(session_id.to_string());
            json!({})
        });
        connect(&iii).await;
        let source = Source::function("harness::on-waiting-changed").capture([Capture::Input]);
        let observer = iii.observe(source, "client::rang");
        observer.ready().await.expect("observes the list");
        Self { iii, rang }
    }

    async fn call(&self, id: &str, payload: Value) -> Result<Value, String> {
        let request = CallRequest {
            function_id: id.into(),
            payload,
            action: None,
            timeout_ms: Some(20_000),
        };
        let answer = self.iii.call(request).await;
        answer.map_err(|error| error.to_string())
    }

    async fn list(&self, session_id: &str) -> Value {
        let asked = json!({ "session_id": session_id });
        self.call(LIST, asked).await.expect("the list")
    }

    /// `id kind state` of each entry.
    async fn entries(&self, session_id: &str) -> Vec<String> {
        let list = self.list(session_id).await;
        let word = |entry: &Value, key: &str| entry[key].as_str().unwrap().to_string();
        let entry = |e: &Value| ["id", "kind", "state"].map(|key| word(e, key)).join(" ");
        let mut entries: Vec<String> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(entry)
            .collect();
        entries.sort();
        entries
    }

    async fn stop(&self, session_id: &str, id: &str, asked: bool) -> Result<Value, String> {
        let req = json!({ "session_id": session_id, "id": id, "asked": asked });
        self.call(STOP, req).await
    }

    /// Waits for the ring, and forgets it.
    async fn hears(&self, session_id: &str, why: &str) {
        until(why, || {
            let mut rang = self.rang.lock().unwrap();
            let before = rang.len();
            rang.retain(|id| id != session_id);
            rang.len() < before
        })
        .await;
    }

    /// Lets the rings of what was set up come in, and forgets them.
    async fn settles(&self) {
        loop {
            tokio::time::sleep(Duration::from_millis(300)).await;
            if std::mem::take(&mut *self.rang.lock().unwrap()).is_empty() {
                return;
            }
        }
    }
}

async fn emit(worker: &IIIClient, id: &str, payload: Value) {
    let request = CallRequest {
        function_id: id.into(),
        payload,
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    worker.call(request).await.expect("called");
}

fn finished(id: &str) -> Value {
    changed(
        work("job_finished")["event"].clone(),
        json!({ "job_id": id }),
    )
}

fn servers_changed(servers: Vec<Value>) -> Value {
    let event = work("servers_changed")["event"].clone();
    changed(event, json!({ "servers": servers }))
}

// Prevents: a list that takes a shell it could not ask for "nothing runs", a client that
// has to read on a timer to notice an end, and a Stop that reaches the wrong worker or
// ends what iii did not start without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn iiis_own_chat_is_listed_rung_for_and_stopped() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let rows = Rows::default();
    let _backends = backends(&engine, &rows).await;
    let deps = harness(&engine).await;
    let client = Client::new(&engine).await;

    let unknown = client.list("s").await["unknown"].clone();
    assert_eq!(unknown, json!(["commands", "servers"]));
    // Not "it is gone": nobody could say.
    for id in ["command:build@1", "server:42-1:5173"] {
        let refused = client.stop("s", id, false).await.unwrap_err();
        assert!(refused.contains("unread"), "{refused}");
    }
    let gone = client.stop("s", "observer:o1", false).await.unwrap();
    assert_eq!(gone, json!({ "stopped": false }));

    let runs = Runs::default();
    *runs.commands.lock().unwrap() = vec![job("build"), job("dev"), job("tests")];
    *runs.servers.lock().unwrap() = vec![server(json!({}))];
    let shell = shell(&engine, &runs).await;
    harness::discovery::refresh(&deps.iii, &deps.functions, 5_000).await;
    let observer = json!({ "id": "o1", "owner": { "session_id": "s" }, "created_at": 1,
        "source": { "function_id": "workflow::on-run-completed" },
        "target": { "function_id": "harness::send" }, "lifecycle": { "once": true } });
    // As the harness stores it: a delete compares the whole record.
    let observer: Binding = serde_json::from_value(observer).unwrap();
    let observer = serde_json::to_value(observer).unwrap();
    let at = ("harness_binding".to_string(), "o1".to_string());
    rows.lock().unwrap().insert(at.clone(), observer);

    let list = client.list("s").await;
    assert_eq!(
        (&list["waiting"], &list["unknown"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(
        client.entries("s").await,
        [
            "command:build@1 command running",
            "command:dev@1 server running",
            "command:tests@1 command running",
            "observer:o1 observer waiting"
        ]
    );

    // A command ends, and nobody has asked since.
    let is_heard = |id: &'static str| {
        let shell = shell.clone();
        move || shell.is_observed(id)
    };
    until("hears jobs end", is_heard("shell::on-job-finished")).await;
    until("hears new servers", is_heard("shell::servers::on-changed")).await;
    client.settles().await;
    runs.commands.lock().unwrap().remove(0);
    emit(&shell, "shell::on-job-finished", finished("build")).await;
    client.hears("s", "build ended").await;
    assert_eq!(client.entries("s").await.len(), 3);

    // One that leaves something running (`npm run dev &`) goes on for the person, and the end
    // of that is no job's end.
    runs.commands.lock().unwrap().push(job("left"));
    assert_eq!(client.entries("s").await.len(), 4);
    until(
        "hears what is left",
        is_heard("shell::background::on-changed"),
    )
    .await;
    client.settles().await;
    emit(&shell, "shell::on-job-finished", finished("left")).await;
    client.hears("s", "its command ended").await;
    assert_eq!(client.entries("s").await.len(), 4);
    client.settles().await;
    let left = runs.commands.lock().unwrap().pop().unwrap();
    let ended = json!({ "state": "exited", "exit_code": 0, "ended_at_ms": 3, "rev": 2,
        "change": "state", "now_ms": 3 });
    emit(
        &shell,
        "shell::background::on-changed",
        changed(left, ended),
    )
    .await;
    client.hears("s", "what it left ended").await;
    assert_eq!(client.entries("s").await.len(), 3);

    // Its server ends what iii did not start: not without the person's yes.
    let refused = client.stop("s", "command:dev@1", false).await.unwrap_err();
    assert!(refused.contains("ask_first"), "{refused}");
    assert!(runs.stops().is_empty());
    let stopped = json!({ "stopped": true });
    assert_eq!(
        client.stop("s", "command:dev@1", true).await.unwrap(),
        stopped
    );
    let asked = json!({ "id": "42-1:5173", "asked": true });
    let [(id, data)] = &runs.stops()[..] else {
        panic!("one stop");
    };
    assert_eq!(id, "shell::servers::stop");
    assert!(
        asked
            .as_object()
            .unwrap()
            .iter()
            .all(|(k, v)| &data[k] == v),
        "{data}"
    );

    // Without the ports any command can be such a server.
    runs.no_ports.store(true, Ordering::SeqCst);
    let refused = client
        .stop("s", "command:tests@1", false)
        .await
        .unwrap_err();
    assert!(refused.contains("ask_first"), "{refused}");
    assert!(runs.stops().is_empty());
    runs.no_ports.store(false, Ordering::SeqCst);

    // A job goes to the shell, an observer is the harness's own.
    assert_eq!(
        client.stop("s", "command:tests@1", false).await.unwrap(),
        stopped
    );
    let stops = runs.stops();
    assert_eq!((stops.len(), &*stops[0].0), (1, "shell::background::stop"));
    assert_eq!(
        (&stops[0].1["id"], &stops[0].1["session_ids"]),
        (&json!("tests@1"), &json!(["s"]))
    );
    assert_eq!(
        client.stop("s", "observer:o1", false).await.unwrap(),
        stopped
    );
    assert_eq!(rows.lock().unwrap()[&at], Value::Null);
    // It is deleted, not one that could not be read.
    assert_eq!(client.list("s").await["unknown"], Value::Null);
    assert!(runs.stops().is_empty());

    // Not this chat's to stop, or gone already.
    for (session_id, id) in [("elsewhere", "command:tests@1"), ("s", "command:build@1")] {
        let answer = client.stop(session_id, id, true).await.unwrap();
        assert_eq!(answer, json!({ "stopped": false }), "{id}");
    }
    assert!(runs.stops().is_empty());

    // A server that outlived its command is there by itself, until it ends.
    let by_itself = json!({ "id": "50-1:3000", "name": "node", "group": "50-1" });
    let elsewhere = server(json!({ "session_id": "elsewhere" }));
    runs.commands.lock().unwrap().clear();
    *runs.servers.lock().unwrap() = vec![elsewhere.clone(), server(by_itself)];
    assert_eq!(
        client.entries("s").await,
        ["server:50-1:3000 server running"]
    );
    client.settles().await;
    *runs.servers.lock().unwrap() = vec![elsewhere.clone()];
    let now = servers_changed(vec![elsewhere]);
    emit(&shell, "shell::servers::on-changed", now).await;
    client.hears("s", "the server ended").await;
    assert!(client.entries("s").await.is_empty());

    // Nothing left that could become a server: the shell need not look any more.
    *runs.commands.lock().unwrap() = vec![job("dev")];
    *runs.servers.lock().unwrap() = vec![server(json!({}))];
    client.list("s").await;
    let looks = is_heard("shell::servers::on-changed");
    until("stops looking for servers", || !looks()).await;

    // Nor for a chat that nobody shows any more. Nobody says so: this one is rung, and
    // whoever still shows it reads it again.
    client.settles().await;
    deps.ears.look_for_servers_for(Duration::from_millis(500));
    *runs.servers.lock().unwrap() = Vec::new();
    client.list("s").await;
    until("looks for servers", &looks).await;
    client.hears("s", "is it still shown?").await;
    until("looks no longer", || !looks()).await;
}

// Prevents: another harness's dev server said to be waited for until somebody happens to
// read again, a ring for every line a command prints, and a Stop that goes to the shell.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_harnesss_commands_ring_and_stop_there() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let rows = Rows::default();
    let sessions = backends(&engine, &rows).await;
    let (on_shell, theirs) = (Runs::default(), Runs::default());
    let shell = shell(&engine, &on_shell).await;
    let other = other_harness(&engine, &theirs).await;
    let background = json!({ "id": "b1", "kind": "shell", "state": "running",
        "description": "Start the dev server", "started_at_ms": 1, "groups": ["42-1"] });
    *theirs.commands.lock().unwrap() = vec![background];
    let _deps = harness(&engine).await;
    let client = Client::new(&engine).await;

    assert_eq!(client.entries("cc").await, ["command:b1 command waiting"]);
    until("hears sessions", || {
        sessions.is_observed("session::on-status-changed")
    })
    .await;
    until("hears its commands", || {
        other.is_observed("other::background::on-changed")
    })
    .await;
    until("hears new servers", || {
        shell.is_observed("shell::servers::on-changed")
    })
    .await;
    client.settles().await;

    // Its port opens.
    let server = server(json!({ "session_id": "elsewhere", "ask_first": false }));
    *on_shell.servers.lock().unwrap() = vec![server.clone()];
    let now = servers_changed(vec![server]);
    emit(&shell, "shell::servers::on-changed", now).await;
    client.hears("cc", "it is a server").await;
    assert_eq!(client.entries("cc").await, ["command:b1 server running"]);

    // What it prints is not news, its end is.
    client.settles().await;
    let change = |change: &str| {
        json!({ "id": "b1", "session_id": "cc", "transcript_session_id": "in-cc",
            "change": change })
    };
    emit(&other, "other::background::on-changed", change("output")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(client.rang.lock().unwrap().is_empty());

    let stopped = client.stop("cc", "command:b1", false).await.unwrap();
    assert_eq!(stopped, json!({ "stopped": true }));
    let [(id, data)] = &theirs.stops()[..] else {
        panic!("one stop");
    };
    assert_eq!(
        (&**id, &data["id"]),
        ("other::background::stop", &json!("b1"))
    );
    assert_eq!(data["session_id"], "cc");
    assert!(on_shell.stops().is_empty());

    client.settles().await;
    theirs.commands.lock().unwrap().clear();
    emit(&other, "other::background::on-changed", change("state")).await;
    client.hears("cc", "it ended").await;
    client
        .hears(
            "in-cc",
            "it ended, in the chat of the sub-agent that ran it",
        )
        .await;
    assert!(client.entries("cc").await.is_empty());

    // A sub-agent its agent runs itself: only its session says that it began, has ended,
    // and goes on with another task.
    let child = |status: &str| {
        json!({ "session_id": "a", "title": "Look around", "status": status, "created_at": 1,
            "metadata": { "parent_session_id": "cc", "read_only": true } })
    };
    let at = (CHILDREN.to_string(), "a".to_string());
    client.settles().await;
    for (status, names) in [("working", 1), ("done", 0), ("working", 1), ("done", 0)] {
        let session = child(status);
        rows.lock().unwrap().insert(at.clone(), session.clone());
        let event = json!({ "session_id": "a", "status": status,
            "session_metadata": session["metadata"] });
        emit(&sessions, "session::on-status-changed", event).await;
        client
            .hears("cc", &format!("the sub-agent is {status}"))
            .await;
        assert_eq!(client.entries("cc").await.len(), names, "{status}");
    }

    // One that iii's own agent runs isn't asked about here.
    client.settles().await;
    let theirs = json!({ "session_id": "b", "status": "done",
        "session_metadata": { "parent_session_id": "cc" } });
    emit(&sessions, "session::on-status-changed", theirs).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(client.rang.lock().unwrap().is_empty());
}

// Prevents: a chat that waits for the person and looks like one at work, one that says so for
// good once the wait is over, and one that forgets it when the harness restarts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chat_says_what_only_the_person_can_do_while_it_waits_for_that() {
    let Some(engine) = isolated_engine_028().await else {
        eprintln!("skipped: no iii 0.28+ engine binary");
        return;
    };
    let rows = Rows::default();
    let _backends = backends(&engine, &rows).await;
    let runs = Runs::default();
    *runs.commands.lock().unwrap() = vec![job("dev")];
    let _shell = shell(&engine, &runs).await;
    // Said before the harness was away: what it hung on is over, so it goes.
    let old = json!({ "session_id": "old", "what": "Unlock the phone", "entries": ["observer:x"],
        "since_ms": 1 });
    let mark = |chat: &str| ("harness_needs_person".to_string(), chat.to_string());
    // Deleted there, a row is `null`.
    let is_kept = |chat: &str| {
        let rows = rows.lock().unwrap();
        rows.get(&mark(chat)).is_some_and(|row| !row.is_null())
    };
    rows.lock().unwrap().insert(mark("old"), old);
    // And one that is still waited for.
    let observe = |chat: &str, id: &str| {
        let observer = json!({ "id": id, "owner": { "session_id": chat }, "created_at": 1,
            "source": { "function_id": "harness::on-timer", "args": { "at": 9_000_000_000_000_i64 } },
            "target": { "function_id": "harness::send" }, "lifecycle": { "once": true } });
        let observer: Binding = serde_json::from_value(observer).unwrap();
        let at = ("harness_binding".to_string(), id.to_string());
        let observer = serde_json::to_value(observer).unwrap();
        rows.lock().unwrap().insert(at, observer);
    };
    observe("kept", "o0");
    let kept = json!({ "session_id": "kept", "what": "Plug in the phone",
        "entries": ["observer:o0"], "since_ms": 1 });
    rows.lock().unwrap().insert(mark("kept"), kept);
    let _deps = harness(&engine).await;
    let client = Client::new(&engine).await;
    let needs = |of: &'static str| {
        let client = &client;
        async move {
            let asked = json!({ "session_id": of });
            let list = client
                .call("harness::needs-you::list", asked)
                .await
                .unwrap();
            let items = list["items"].as_array().unwrap().iter();
            let said = items.map(|i| format!("{} {}", i["kind"], i["summary"]).replace('"', ""));
            said.collect::<Vec<_>>()
        }
    };
    let say = |payload: Value| client.call("harness::waiting::needs-person", payload);
    let gone = async |chat: &'static str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !needs(chat).await.is_empty() {
            assert!(Instant::now() < deadline, "{chat} still needs somebody");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    while needs("kept").await != ["action Plug in the phone"] {
        assert!(Instant::now() < deadline, "a mark is lost with the harness");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Its row, not the list: "old" can still be the one that hasn't been read back.
    while is_kept("old") {
        assert!(Instant::now() < deadline, "what is over is still kept");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    gone("old").await;
    assert_eq!(needs("kept").await.len(), 1);

    // A command that nobody waits for would wake nobody.
    let what = json!({ "session_id": "s", "what": "Wake the Mac" });
    let refused = say(what.clone()).await.unwrap_err();
    assert!(refused.contains("nothing_waits"), "{refused}");

    observe("s", "o1");
    let said = say(what.clone()).await.unwrap();
    let matched = json!({ "waiting": true, "matched": ["observer:o1"], "unmatched": [] });
    assert_eq!(said, matched);
    assert_eq!(needs("s").await, ["action Wake the Mac"]);
    assert_eq!(
        client.entries("s").await,
        [
            "command:dev@1 command running",
            "ny_w_1_s.waits action needs_you",
            "observer:o1 timer waiting"
        ]
    );
    let list = client.list("s").await;
    let of_person = list["items"].as_array().unwrap().iter();
    let of_person: Vec<&Value> = of_person.filter(|i| i["needs_person"] == true).collect();
    assert_eq!(
        (of_person.len(), &of_person[0]["id"]),
        (1, &json!("observer:o1"))
    );

    // The wait is over.
    client.stop("s", "observer:o1", false).await.unwrap();
    gone("s").await;
    assert!(!is_kept("s"));

    // The agent takes it back.
    observe("s", "o2");
    say(what.clone()).await.unwrap();
    assert_eq!(needs("s").await.len(), 1);
    let back = json!({ "session_id": "s", "waiting": false });
    assert_eq!(say(back).await.unwrap()["waiting"], false);
    assert!(needs("s").await.is_empty());
}

//! A browser profile that is closed to agents, over a real engine: the same
//! calls made as a person and as an agent, and what the observers of each are
//! told. Returns early without an `iii` engine, as the other engine tests do
//! (`support/required.rs`); without a Chromium it fails.
#![cfg(unix)]

use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use browser::events::Emitter;
use browser::session::Sessions;
use browser::{events, functions};
use iii_sdk::{CallRequest, IIIClient, InitOptions, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

#[path = "support/private_home.rs"]
mod private_home;
#[path = "support/profile_world.rs"]
mod profile_world;
#[path = "support/required.rs"]
mod required;

use profile_world::{Scratch, serve_site};

/// An engine of this test's own.
struct Engine {
    process: Child,
    url: String,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

async fn engine(dir: &Path) -> Option<Engine> {
    let iii = required::required(which::which("iii").ok(), "`iii` on PATH")?;
    let port = TcpListener::bind("127.0.0.1:0")
        .and_then(|free| free.local_addr())
        .expect("a free port")
        .port();
    let config = dir.join("engine.yaml");
    std::fs::write(
        &config,
        format!(
            "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
        ),
    )
    .expect("write the engine's config");
    let process = Command::new(iii)
        .args(["--config", config.to_str()?, "--no-update-check"])
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the engine");
    sleep(Duration::from_millis(1_000)).await;
    Some(Engine {
        process,
        url: format!("ws://127.0.0.1:{port}"),
    })
}

/// A client under its own name: the engine holds one connection per name.
fn connect(url: &str, name: &str) -> IIIClient {
    register_worker(
        url,
        InitOptions {
            metadata: Some(iii_sdk::runtime::WorkerMetadata {
                name: name.to_string(),
                ..iii_sdk::runtime::WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    )
}

/// A worker on an engine of its own, and somebody who calls it.
struct World {
    _engine: Engine,
    _scratch: Scratch,
    worker: Arc<IIIClient>,
    sessions: Arc<Sessions>,
    caller: IIIClient,
}

impl World {
    async fn start() -> Option<Self> {
        let scratch = Scratch::new();
        let engine = engine(&scratch.0).await?;
        let worker = Arc::new(connect(&engine.url, "browser"));
        events::register_event_functions(&worker);
        let emitter = Arc::new(Emitter::for_iii(worker.clone()));
        let sessions = Sessions::new(scratch.config().into_shared(), emitter, worker.clone());
        events::keep_from_agents(&worker, &sessions);
        functions::register_all(&worker, &sessions);
        let world = Self {
            caller: connect(&engine.url, "caller"),
            _engine: engine,
            _scratch: scratch,
            worker,
            sessions,
        };
        // Until the worker's functions are there.
        timeout(Duration::from_secs(30), async {
            while world
                .ask(false, "browser::profiles::list", json!({}))
                .await
                .is_err()
            {
                sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .expect("the worker registered nothing");
        Some(world)
    }

    /// Call as an agent or as a person does.
    async fn ask(&self, agent: bool, function_id: &str, payload: Value) -> Result<Value, String> {
        ask(&self.caller, agent, function_id, payload).await
    }

    async fn end(self) {
        self.sessions.stop_all().await;
        self.caller.shutdown_async().await;
        self.worker.shutdown_async().await;
    }
}

async fn ask(
    caller: &IIIClient,
    agent: bool,
    function_id: &str,
    payload: Value,
) -> Result<Value, String> {
    let request = CallRequest::new(function_id, payload);
    let call = async {
        if agent {
            let stamp = json!({ "__harness_session": "s-1" });
            caller.call(request.metadata(stamp)).await
        } else {
            caller.call(request).await
        }
    };
    timeout(Duration::from_secs(60), call)
        .await
        .expect("an answer in time")
        .map_err(|e| e.to_string())
}

/// The same calls a person and an agent make, over a real engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_closed_to_agents_refuses_them() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let site = serve_site();
    let caller = &world.caller;
    let ask = |agent, function_id, payload| world.ask(agent, function_id, payload);

    // What an agent's observer would be delivered, and a person's.
    let seen: Arc<Mutex<Vec<(&str, Value)>>> = Arc::default();
    for target in [browser::caller::AGENTS_TARGET, "persontest::seen"] {
        let seen = seen.clone();
        caller.register_function(
            target,
            RegisterFunction::new(move |event: Value| {
                seen.lock().unwrap().push((target, event));
                Ok::<_, iii_sdk::errors::Error>(json!({ "ok": true }))
            }),
        );
    }
    let mut observers = Vec::new();
    for source in [events::ON_NAVIGATED_FN, functions::SESSIONS_LIST_ID] {
        for target in [browser::caller::AGENTS_TARGET, "persontest::seen"] {
            let observer = caller.observe(Source::function(source), target);
            timeout(Duration::from_secs(30), observer.ready())
                .await
                .expect("the observer in time")
                .expect("the observer is accepted");
            observers.push(observer);
        }
    }

    let made = ask(
        false,
        "browser::profiles::create",
        json!({ "name": "Private", "agents": false }),
    )
    .await
    .expect("a person makes a profile");
    let private = &made["profile"]["id"];
    let url = format!("{site}/check");
    let tab = ask(
        false,
        "browser::sessions::start",
        json!({ "url": url, "profile": private }),
    )
    .await
    .expect("a person opens a tab in it");
    assert_eq!(tab["profile"]["name"], "Private", "{tab}");
    let id = &tab["session_id"];

    let listed = ask(false, "browser::sessions::list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["sessions"][0]["profile"]["name"], "Private");
    let listed = ask(true, "browser::sessions::list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["sessions"], json!([]));
    let profiles = ask(true, "browser::profiles::list", json!({}))
        .await
        .unwrap();
    assert!(!profiles.to_string().contains("Private"), "{profiles}");
    for (function, payload) in [
        ("browser::sessions::start", json!({ "profile": "Private" })),
        ("browser::sessions::start", json!({ "profile": private })),
        ("browser::sessions::stop", json!({ "session_id": id })),
        ("browser::navigate", json!({ "session_id": id, "url": url })),
        ("browser::snapshot", json!({ "session_id": id })),
        (
            "browser::evaluate",
            json!({ "session_id": id, "expression": "1" }),
        ),
        ("browser::history::list", json!({ "session_id": id })),
        ("browser::console::read", json!({ "session_id": id })),
        ("browser::cookies::list", json!({ "session_id": id })),
        ("browser::recording::stop", json!({ "session_id": id })),
        ("browser::profiles::create", json!({ "name": "Mine" })),
        (
            "browser::profiles::rename",
            json!({ "profile": "Private", "name": "Mine" }),
        ),
        (
            "browser::profiles::set-agents",
            json!({ "profile": "Private", "agents": true }),
        ),
        (
            "browser::profiles::remove",
            json!({ "profile": "Private", "confirm": true }),
        ),
        (
            "browser::clear-browser-data",
            json!({ "profile": "Private" }),
        ),
    ] {
        let answer = ask(true, function, payload).await;
        assert!(answer.is_err(), "{function} answered an agent: {answer:?}");
    }
    let read = json!({ "session_id": id, "expression": "document.title" });
    let read = ask(false, "browser::evaluate", read).await.unwrap();
    assert_eq!(read["value"], "nobody", "the tab is as it was");

    // An agent names no profile and gets the default one.
    let own = ask(true, "browser::sessions::start", json!({ "url": url }))
        .await
        .expect("an agent opens a tab");
    assert_eq!(own["profile"], Value::Null, "{own}");
    timeout(Duration::from_secs(10), async {
        let agents = |seen: &(&str, Value)| {
            seen.0 == browser::caller::AGENTS_TARGET
                && seen
                    .1
                    .to_string()
                    .contains(own["session_id"].as_str().unwrap())
        };
        while !seen.lock().unwrap().iter().any(agents) {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("an agent is told of its own tab");
    let private_tab = format!("\"{}\"", id.as_str().unwrap());
    let told = |who: &str| {
        let seen = seen.lock().unwrap();
        seen.iter()
            .any(|(target, event)| *target == who && event.to_string().contains(&private_tab))
    };
    assert!(told("persontest::seen"), "a person's observer hears of it");
    assert!(!told(browser::caller::AGENTS_TARGET), "an agent's does not");

    // What an agent may use it may also clear, and nothing else goes with it.
    let cleared = ask(true, "browser::clear-browser-data", json!({}))
        .await
        .expect("an agent clears the default profile");
    assert_eq!(cleared["closed_pages"], 1, "its own tab: {cleared}");
    ask(
        false,
        "browser::profiles::set-agents",
        closed_to_agents("default"),
    )
    .await
    .expect("a person closes the default profile");
    let refused = ask(true, "browser::clear-browser-data", json!({})).await;
    assert!(refused.is_err(), "{refused:?}");

    // Without confirm nothing happens yet, and the tabs are named.
    let remove = |confirm| json!({ "profile": "Private", "confirm": confirm });
    let asked = ask(false, "browser::profiles::remove", remove(false))
        .await
        .unwrap();
    assert_eq!(
        (&asked["removed"], &asked["tabs"][0]["session_id"]),
        (&json!(false), id)
    );
    let removed = ask(false, "browser::profiles::remove", remove(true))
        .await
        .unwrap();
    assert_eq!(removed["removed"], true);
    let profiles = ask(false, "browser::profiles::list", json!({}))
        .await
        .unwrap();
    assert_eq!(profiles["profiles"].as_array().unwrap().len(), 1);

    for observer in observers {
        let _ = observer.dispose().await;
    }
    world.end().await;
}

fn closed_to_agents(profile: &str) -> Value {
    json!({ "profile": profile, "agents": false })
}

/// A judge that would click. Which button is not asked: the page has one.
fn click(request: &Value) -> Value {
    let evaluation = &request["evaluations"][0];
    let probabilities: serde_json::Map<String, Value> =
        evaluation["questions"]["operation"]["criteria"]
            .as_object()
            .expect("choices")
            .keys()
            .map(|key| (key.clone(), json!(if key == "CLICK" { 1.0 } else { 0.0 })))
            .collect();
    let answers = json!({
        "operation": {
            "type": "choice", "choice": "CLICK", "probabilities": probabilities, "confidence": 0.9
        },
        "complete": { "type": "noul", "noul": 0.05 },
    });
    let id = evaluation["id"].as_str().expect("an id");
    json!({
        "status": "ok",
        "model": "scripted",
        "results": { id: { "answers": answers } },
        "stats": { "attempts": 1, "requests": 1, "questions": 2, "input_tokens": 0,
                   "output_tokens": 0, "elapsed_ms": 1, "usage_complete": false },
    })
}

/// A person closes the profile while the judge of an agent's run thinks: what it
/// chose is not done any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_under_way_does_no_more_in_a_profile_closed_to_agents() {
    if !private_home::in_child() {
        return;
    }
    let Some(world) = World::start().await else {
        eprintln!("skipping: `iii` not available");
        return;
    };
    let judge = world.caller.clone();
    world.caller.register_function(
        "judge::evaluate",
        RegisterFunction::new_async(move |request: Value| {
            let judge = judge.clone();
            async move {
                ask(
                    &judge,
                    false,
                    "browser::profiles::set-agents",
                    closed_to_agents("Work"),
                )
                .await
                .expect("a person closes the profile");
                Ok::<_, iii_sdk::errors::Error>(click(&request))
            }
        }),
    );
    world
        .ask(
            false,
            "browser::profiles::create",
            json!({ "name": "Work" }),
        )
        .await
        .expect("make a profile");
    let start = json!({ "url": format!("{}/check", serve_site()), "profile": "Work" });
    let tab = world
        .ask(false, "browser::sessions::start", start)
        .await
        .expect("open a tab");
    let evaluate = |expression: &str| {
        let payload = json!({ "session_id": tab["session_id"], "expression": expression });
        world.ask(false, "browser::evaluate", payload)
    };
    evaluate(
        "document.body.innerHTML = '<button onclick=\"document.title=1\">Go</button>'; \
         document.title = 'untouched'",
    )
    .await
    .expect("put a button on the page");

    let run = json!({ "session_id": tab["session_id"], "goal": "Press the button" });
    let answer = world.ask(true, "browser::run", run).await;
    let refused = answer.expect_err("the run went on");
    assert!(refused.contains("agents may not use"), "{refused}");
    let title = evaluate("document.title").await.expect("read the title");
    assert_eq!(title["value"], "untouched", "the button was pressed");
    world.end().await;
}

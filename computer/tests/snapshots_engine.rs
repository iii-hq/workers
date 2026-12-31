//! Who gets a SnapShot, as a real iii engine names the callers: the worker's
//! functions on it, and other workers that ask.
//!
//! ```sh
//! III_ENGINE_BIN=$(command -v iii) cargo test --locked --test snapshots_engine
//! ```
//!
//! It starts an engine of its own on a free port, with a home of its own.
//! Without `III_ENGINE_BIN` it is skipped, but not on Linux in CI (`ci.yml`
//! installs an engine there).

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use computer::config::WorkerConfig;
use computer::events::{Emitter, IiiEventSink};
use computer::frames::{self, FrameNotifier};
use computer::functions::{self, snapshots};
use computer::journal::Journal;
use computer::session::Sessions;
use computer::snapshots::shelf::{Picture, Shelf, SnapShot};
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, ObserverOptions, RegisterFunction, WorkerIdentityMode,
    register_worker,
};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Longer than anything here takes, also on a slow computer.
const PATIENCE: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_millis(100);

struct Engine {
    url: String,
    process: Child,
    home: PathBuf,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn engine() -> Option<Engine> {
    let Some(program) = std::env::var_os("III_ENGINE_BIN") else {
        let ci = std::env::var("CI").is_ok_and(|ci| ci == "true");
        assert!(!(ci && cfg!(target_os = "linux")), "set III_ENGINE_BIN");
        eprintln!("[skip] III_ENGINE_BIN is not set");
        return None;
    };
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let home = std::env::temp_dir().join(format!("snapshots-engine-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let config = home.join("config.yaml");
    let workers = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
    );
    std::fs::write(&config, workers).unwrap();
    let process = Command::new(program)
        .args(["--no-update-check", "--config"])
        .arg(&config)
        .current_dir(&home)
        .env("HOME", &home)
        .env("III_TELEMETRY_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("III_ENGINE_BIN starts");
    Some(Engine {
        url: format!("ws://127.0.0.1:{port}"),
        process,
        home,
    })
}

async fn ask(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    let request = CallRequest {
        function_id: function.to_string(),
        payload,
        action: None,
        timeout_ms: Some(5_000),
    };
    iii.call(request).await
}

/// A worker of this name, once the engine lists it by that name.
async fn worker(url: &str, name: &str) -> Arc<IIIClient> {
    let options = InitOptions {
        metadata: Some(WorkerMetadata {
            name: name.to_string(),
            ..WorkerMetadata::default()
        }),
        // Not the name of whoever runs the tests.
        identity: WorkerIdentityMode::Explicit,
        ..InitOptions::default()
    };
    let iii = Arc::new(register_worker(url, options));
    let listed = async {
        loop {
            if let Ok(all) = ask(&iii, "engine::workers::list", json!({})).await
                && let Some(all) = all["workers"].as_array()
                && all.iter().any(|worker| worker["name"] == name)
            {
                break;
            }
            tokio::time::sleep(AGAIN).await;
        }
    };
    let listed = tokio::time::timeout(PATIENCE, listed).await;
    assert!(listed.is_ok(), "the engine never listed {name}");
    iii
}

/// The worker's functions, registered as `main` does it, and its shelf.
fn register_everything(iii: &Arc<IIIClient>) -> Arc<Shelf> {
    let emitter = Arc::new(Emitter::new(Arc::new(IiiEventSink::new(iii.clone()))));
    let notifier = FrameNotifier::new((**iii).clone());
    frames::register(iii, &notifier);
    let config = WorkerConfig::default().into_shared();
    let journal = Journal::new(config.clone(), emitter.clone(), None);
    let sessions = Sessions::new(config.clone(), emitter, notifier, journal, iii.clone());
    functions::register_all(iii, &sessions, &config)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_gets_a_snapshot_and_nobody_who_calls_for_others() {
    let Some(engine) = engine() else {
        return;
    };
    let computer = worker(&engine.url, "computer").await;
    let shelf = register_everything(&computer);
    // What the worker says to whoever comes through an observer: the engine tells
    // nobody what became of such a call.
    let (tell, mut told) = mpsc::unbounded_channel();
    let kept = shelf.clone();
    computer.register_function(
        "computer-test::waiting",
        RegisterFunction::new(move |_: Value| {
            let _ = tell.send(snapshots::waiting(&kept).map_err(|e| e.to_string()));
            Ok::<_, Error>(json!({}))
        }),
    );
    computer.register_function(
        "computer-test::happened",
        RegisterFunction::new(|input: Value| Ok::<_, Error>(input)),
    );
    // The last one registered answers: then the engine has them all.
    let registered = async {
        while ask(&computer, "computer-test::happened", json!({}))
            .await
            .is_err()
        {
            tokio::time::sleep(AGAIN).await;
        }
    };
    let registered = tokio::time::timeout(PATIENCE, registered).await;
    assert!(registered.is_ok(), "the engine never had the functions");
    let id = shelf.add(SnapShot {
        app: "Notes".to_string(),
        title: "Shopping".to_string(),
        picture: Picture {
            bytes: vec![1, 2, 3],
            mime: "image/png",
        },
        text: Some("Bread".to_string()),
    });
    let all = [
        functions::SNAPSHOTS_WAITING_ID,
        functions::SNAPSHOTS_CLAIM_ID,
        functions::SNAPSHOTS_READ_ID,
        functions::SNAPSHOTS_DONE_ID,
    ];

    for name in ["code-runner", "mcp-server", "queue"] {
        let relay = worker(&engine.url, name).await;
        for function in all {
            let refused = ask(&relay, function, json!({ "id": id, "claim": 1 })).await;
            let why = refused.unwrap_err().to_string();
            assert!(why.contains("person's own"), "{name} {function}: {why}");
        }
        relay.shutdown_async().await;
    }

    let page = worker(&engine.url, "browser:0a1b2c3d").await;
    ask(&page, "computer-test::waiting", json!({}))
        .await
        .unwrap();
    let direct = told.recv().await.unwrap();
    assert_eq!(direct.unwrap().ids, [id.as_str()]);
    let observer = page.observe_with(
        "computer-test::happened",
        "computer-test::waiting",
        ObserverOptions::default(),
    );
    tokio::time::timeout(PATIENCE, observer.ready())
        .await
        .unwrap()
        .unwrap();
    ask(&page, "computer-test::happened", json!({}))
        .await
        .unwrap();
    let through = tokio::time::timeout(PATIENCE, told.recv()).await.unwrap();
    let why = through.unwrap().unwrap_err();
    assert!(why.contains("person's own"), "{why}");

    // Nobody took it or put it away: the page gets it.
    let mut claim = json!(0);
    for function in all {
        let answer = ask(&page, function, json!({ "id": id, "claim": claim })).await;
        let answer = answer.unwrap_or_else(|why| panic!("{function}: {why}"));
        if function == functions::SNAPSHOTS_CLAIM_ID {
            assert_eq!(answer["snapshot"]["text"], "Bread", "{answer}");
            claim = answer["snapshot"]["claim"].clone();
        }
    }
    page.shutdown_async().await;
    computer.shutdown_async().await;
}

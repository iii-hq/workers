//! `shell::servers::on-changed` through a real engine (`III_ENGINE_BIN`; the
//! test skips when it is not set): an observer gets the answer as it is, hears
//! of a server that starts and of one that ends, and nothing more once it is
//! disposed. And `shell::servers::stop-own`: whom the engine says it is called by.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ide::servers::{self, ON_CHANGED_FN, STOP_OWN_FN, Servers};
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, Capture, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source,
    register_worker,
};
use serde_json::{Value, json};

/// The machine is read every 3 seconds, and a server leaves after it was
/// missing twice.
const WAIT: Duration = Duration::from_secs(30);
const REPORT: &str = "SERVERS_ENGINE_TEST_REPORT";

/// Not a test of its own: with the variable above it is the server of the other
/// one. The worker never lists its own process, which is the test's here.
#[test]
fn listener() {
    let Ok(report) = std::env::var(REPORT) else {
        return;
    };
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let half = format!("{report}.half");
    std::fs::write(&half, port.to_string()).unwrap();
    std::fs::rename(&half, &report).unwrap();
    std::thread::sleep(Duration::from_secs(120));
    std::process::exit(0);
}

/// A process this test started, ended with it.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `III_ENGINE_BIN` with only its worker manager, and its address.
fn engine(folder: &Path) -> Option<(Started, String)> {
    let binary = PathBuf::from(std::env::var_os("III_ENGINE_BIN")?);
    let free = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let config = folder.join("engine.yaml");
    let text = format!(
        "workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
    );
    std::fs::write(&config, text).unwrap();
    let child = Command::new(binary)
        .args(["--no-update-check", "--config"])
        .arg(&config)
        .current_dir(folder)
        .env("III_TELEMETRY_ENABLED", "false")
        .env("OTEL_ENABLED", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    Some((Started(child), format!("ws://127.0.0.1:{port}")))
}

async fn client(url: &str, name: &str) -> IIIClient {
    let iii = register_worker(
        url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    );
    iii.wait_until_registered(WAIT)
        .await
        .expect("registered with the engine");
    iii
}

/// What one observer was told, in order.
#[derive(Clone, Default)]
struct Told(Arc<Mutex<Vec<Value>>>);

impl Told {
    fn len(&self) -> usize {
        self.0.lock().unwrap().len()
    }

    /// The last answer, once there is one that `is` right.
    async fn until(&self, what: &str, is: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            let last = self.0.lock().unwrap().last().cloned();
            if let Some(last) = last.filter(|last| is(last)) {
                return last;
            }
            assert!(tokio::time::Instant::now() < deadline, "not told: {what}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

async fn observe(iii: &IIIClient, target: &str) -> (Told, ObserverHandle) {
    let told = Told::default();
    let sink = told.clone();
    iii.register_function(
        target,
        RegisterFunction::new(move |envelope: Value| {
            let answer = envelope.get("output").cloned().unwrap_or(Value::Null);
            sink.0.lock().unwrap().push(answer);
            Ok::<_, Error>(json!({ "ok": true }))
        }),
    );
    let source = Source::function(ON_CHANGED_FN).capture([Capture::Output]);
    let handle = iii.observe(source, target);
    tokio::time::timeout(WAIT, handle.ready())
        .await
        .expect("the observer settles")
        .expect("the observer is accepted");
    (told, handle)
}

fn at(answer: &Value, port: u16) -> Option<&Value> {
    let mut servers = answer["servers"].as_array()?.iter();
    servers.find(|server| server["port"] == port)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_observer_is_told_at_once_of_each_change_and_nothing_after_the_end() {
    let folder = tempfile::tempdir().unwrap();
    let Some((_engine, url)) = engine(folder.path()) else {
        eprintln!("skipped: III_ENGINE_BIN is not set");
        return;
    };
    let owner = client(&url, "ide-servers-owner").await;
    servers::register(&owner, Servers::new(Some(owner.clone()), None));
    let page = client(&url, "ide-servers-page").await;

    let (first, first_handle) = observe(&page, "servers-test::first").await;
    let answer = first.until("the answer as it is", |_| true).await;
    assert_eq!(answer["supported"], true, "{answer}");

    // Nobody asks for this one: only the loop that reads can find it.
    let report = folder.path().join("report");
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "listener"])
        .env(REPORT, &report)
        .env("III_STARTED_FROM_SESSION", "chat-that-stays-unnamed")
        // This test may run from a chat or under a worker itself.
        .env_remove("III_SESSION_ID")
        .env_remove("III_WORKER_NAME")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let server = Started(command.spawn().unwrap());
    let deadline = tokio::time::Instant::now() + WAIT;
    while !report.exists() {
        assert!(tokio::time::Instant::now() < deadline, "it doesn't listen");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let port: u16 = std::fs::read_to_string(&report).unwrap().parse().unwrap();
    let answer = first
        .until("a server started", |answer| at(answer, port).is_some())
        .await;
    assert_eq!(at(&answer, port).unwrap()["from"], "agent", "{answer}");
    assert!(!answer.to_string().contains("unnamed"), "{answer}");

    let (second, second_handle) = observe(&page, "servers-test::second").await;
    let answer = second.until("the answer as it is", |_| true).await;
    assert!(at(&answer, port).is_some(), "{answer}");

    first_handle.dispose().await.unwrap();
    let at_the_end = first.len();
    drop(server);
    second
        .until("the server ended", |answer| at(answer, port).is_none())
        .await;
    assert_eq!(first.len(), at_the_end, "a disposed observer was told");

    second_handle.dispose().await.unwrap();
    page.shutdown_async().await;
    owner.shutdown_async().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_worker_that_is_the_harness_says_whose_turn_it_is() {
    let folder = tempfile::tempdir().unwrap();
    let Some((_engine, url)) = engine(folder.path()) else {
        eprintln!("skipped: III_ENGINE_BIN is not set");
        return;
    };
    let owner = client(&url, "ide-servers-owner").await;
    servers::register(&owner, Servers::new(Some(owner.clone()), None));
    let harness = client(&url, "ide-servers-harness").await;
    harness.register_function(
        "harness::send",
        RegisterFunction::new(|_: Value| Ok::<_, Error>(json!({}))),
    );
    let stranger = client(&url, "ide-servers-stranger").await;

    // No server has this id. `gone` says so, once the caller is believed.
    let stop = async |iii: &IIIClient| {
        let request = CallRequest::new(STOP_OWN_FN, json!({ "id": "1-1-1" }))
            .metadata(json!({ "__harness_session": "chat", "__harness_agent_call": true }));
        iii.call(request).await
    };
    // What was registered a moment ago may take one.
    let deadline = tokio::time::Instant::now() + WAIT;
    let by_harness = loop {
        let answer = stop(&harness).await;
        if answer.is_ok() || tokio::time::Instant::now() > deadline {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(by_harness.unwrap(), json!({ "state": "gone" }));
    let refused = stop(&stranger).await.unwrap_err().to_string();
    assert!(refused.contains("no_chat"), "{refused}");

    for iii in [stranger, harness, owner] {
        iii.shutdown_async().await;
    }
}

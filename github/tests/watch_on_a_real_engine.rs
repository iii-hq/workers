//! `github::pr::watch` without webhooks, with everything real but GitHub: the
//! engine (`III_ENGINE_BIN`), the cron worker that asks for each look, the queue
//! worker that brings each event, and the github binary, killed and started
//! again. `gh` is `tests/fixtures/graph-gh.py`.
//!
//! The two workers are `III_CRON_BIN` and `III_QUEUE_BIN`, else this
//! repository's own builds (`cargo build --manifest-path cron/Cargo.toml --bin
//! cron`, the same for queue). Without one of the three the test skips;
//! `III_E2E_REQUIRE=1` turns that into a failure. About a minute: the worker
//! looks at running checks every 30 seconds, and the test waits for that.

#[path = "support/real_engine.rs"]
mod real_engine;

use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::{Error, IIIClient, RegisterFunction, Source};
use real_engine::{RealEngine, call};
use serde_json::{Value, json};
use tokio::time::{Instant, sleep, timeout};

const ON_EVENT: &str = "github::pr::on-event";
const TARGET: &str = "test::pr-event";
/// A running check is looked at after 30 seconds, at the tick that follows.
/// The rest is for a notification that had to be published again.
const EVENT_WAIT: Duration = Duration::from_secs(90);

/// The binary of another worker of this repository.
fn worker_bin(variable: &str, worker: &str) -> Option<PathBuf> {
    let built =
        || Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{worker}/target/debug/{worker}"));
    let path = std::env::var_os(variable).map_or_else(built, PathBuf::from);
    // The processes start in a folder of their own.
    path.is_file().then(|| std::path::absolute(path).unwrap())
}

/// The engine and the paths of the cron and the queue worker, or a skip.
async fn stack() -> Option<(RealEngine, PathBuf, PathBuf)> {
    let workers = worker_bin("III_CRON_BIN", "cron").zip(worker_bin("III_QUEUE_BIN", "queue"));
    if let Some((cron, queue)) = workers
        && let Some(engine) = RealEngine::start().await
    {
        return Some((engine, cron, queue));
    }
    let missing = "III_ENGINE_BIN, III_CRON_BIN and III_QUEUE_BIN have to name an engine and two built workers";
    assert!(
        std::env::var("III_E2E_REQUIRE").as_deref() != Ok("1"),
        "III_E2E_REQUIRE=1, but {missing}"
    );
    eprintln!("skipping: {missing}");
    None
}

/// A worker's process, which ends with the test. Its log is `<name>.log`.
struct Process(Child);

impl Process {
    fn start(engine: &RealEngine, dir: &Path, name: &str, binary: &Path) -> Self {
        let log = std::fs::File::create(dir.join(format!("{name}.log"))).unwrap();
        let mut command = Command::new(binary);
        let config = dir.join(format!("{name}.yaml"));
        if config.exists() {
            command.arg("--config").arg(config);
        }
        for inherited in [
            "III_WORKER_NAME",
            "III_NAMESPACE",
            "III_CONFIG_NAME",
            "III_COMPOSE_DIR",
            "III_COMPOSE_FILE",
            "III_COMPOSE_NAMESPACE",
            "GH_TOKEN",
            "GITHUB_TOKEN",
        ] {
            command.env_remove(inherited);
        }
        let child = command
            .current_dir(dir)
            .env("HOME", dir)
            .env("III_URL", &engine.url)
            .env("III_TELEMETRY_ENABLED", "false")
            .env("OTEL_ENABLED", "false")
            .env("RUST_LOG", "info")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap_or_else(|e| panic!("spawn {}: {e}", binary.display()));
        Self(child)
    }
}

impl Drop for Process {
    /// SIGKILL: the process never says goodbye to the engine.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The state file of the fake `gh`, which locks it while it reads.
struct GitHub(PathBuf);

impl GitHub {
    /// One open pull request with a check that runs.
    fn new(dir: &Path) -> Self {
        let github = Self(dir.join("github.json"));
        let pr = json!({
            "number": 1, "title": "Add a cache", "url": "https://github.com/owner/repo/pull/1",
            "state": "OPEN", "isDraft": false, "merged": false,
            "updatedAt": "2026-01-01T00:00:00Z", "headRefOid": "head-1",
            "author": { "__typename": "User", "login": "me" },
            "commits": { "nodes": [{ "commit": { "oid": "head-1", "statusCheckRollup": { "contexts": {
                "pageInfo": { "hasNextPage": false, "endCursor": null },
                "nodes": [{
                    "__typename": "CheckRun", "databaseId": 7, "name": "tests", "status": "IN_PROGRESS",
                    "conclusion": null, "startedAt": "2026-01-01T00:00:00Z", "completedAt": null,
                    "url": "https://github.com/owner/repo/runs/7",
                }],
            } } } }] },
            "comments": { "nodes": [] }, "reviews": { "nodes": [] },
        });
        let state = json!({ "nodes": { "owner/repo#1": pr }, "calls": [] });
        std::fs::write(&github.0, state.to_string()).unwrap();
        github
    }
    /// Changes the pull request, and says how often GitHub was asked so far.
    fn edit(&self, change: impl FnOnce(&mut Value)) -> usize {
        let mut options = std::fs::File::options();
        let mut file = options.read(true).write(true).open(&self.0).unwrap();
        file.lock().unwrap();
        let mut text = String::new();
        file.read_to_string(&mut text).unwrap();
        let mut state: Value = serde_json::from_str(&text).unwrap();
        change(&mut state["nodes"]["owner/repo#1"]);
        file.set_len(0).unwrap();
        file.rewind().unwrap();
        file.write_all(state.to_string().as_bytes()).unwrap();
        state["calls"].as_array().unwrap().len()
    }
    fn asked(&self) -> usize {
        self.edit(|_| {})
    }
    /// Waits until no look is on its way any more, and says how many there were.
    async fn quiet(&self) -> usize {
        let mut asked = self.asked();
        loop {
            sleep(Duration::from_secs(2)).await;
            let now = self.asked();
            if now == asked {
                return now;
            }
            asked = now;
        }
    }
}

/// What the observer was told, in order.
#[derive(Clone, Default)]
struct Told(Arc<Mutex<Vec<Value>>>);

impl Told {
    fn kinds(&self) -> Vec<String> {
        let told = self.0.lock().unwrap();
        let kind = |event: &Value| event["kind"].as_str().unwrap_or_default().to_owned();
        told.iter().map(kind).collect()
    }
    /// Waits for the event `kind`, and gives it.
    async fn wait(&self, kind: &str, dir: &Path) -> Value {
        let until = Instant::now() + EVENT_WAIT;
        loop {
            let told = self.0.lock().unwrap().clone();
            if let Some(event) = told.into_iter().find(|event| event["kind"] == kind) {
                return event;
            }
            if Instant::now() > until {
                panic!("no {kind} in {:?}\n{}", self.kinds(), logs(dir));
            }
            sleep(Duration::from_millis(50)).await;
        }
    }
}

fn logs(dir: &Path) -> String {
    let log = |name: &str| {
        let text = std::fs::read_to_string(dir.join(format!("{name}.log"))).unwrap_or_default();
        format!("--- {name}\n{text}")
    };
    ["cron", "queue", "github"].map(log).join("\n")
}

/// Waits until every event was told and acknowledged, and gives the status.
async fn settled(iii: &IIIClient) -> Value {
    let status = async {
        loop {
            let payload = json!({ "watch_id": "w1" });
            // The worker may be on its way back.
            if let Ok(status) = call(iii, "github::pr::watch-status", payload).await
                && status["health"]["pending_jobs"] == 0
            {
                return status;
            }
            sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(30), status)
        .await
        .expect("nothing is left to tell")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_watch_without_webhooks_tells_each_event_once_and_goes_on_after_a_restart() {
    let Some((engine, cron, queue)) = stack().await else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let github = GitHub::new(dir);
    let write = |name: &str, config: Value| std::fs::write(dir.join(name), config.to_string());
    let in_memory = json!({ "name": "builtin", "config": { "store_method": "in_memory" } });
    write("queue.yaml", json!({ "adapter": in_memory })).unwrap();
    let store = dir.join("store/store.sqlite3");
    let gh = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/graph-gh.py");
    let config = json!({
        "gh_executable": gh, "token": github.0, "media": { "path": dir.join("media") },
        "webhooks": { "enabled": false, "storage_path": store },
    });
    write("github.yaml", config).unwrap();

    let _cron = Process::start(&engine, dir, "cron", &cron);
    let _queue = Process::start(&engine, dir, "queue", &queue);
    let chat = engine.client("chat").await;
    engine.function(&chat, "cron::on-tick").await;
    engine.function(&chat, "queue::on-message").await;
    let binary = Path::new(env!("CARGO_BIN_EXE_github"));
    let first = Process::start(&engine, dir, "github", binary);
    engine.function(&chat, "github::pr::watch").await;

    // Observed first, before anything is watched.
    let told = Told::default();
    let log = told.clone();
    chat.register_function(
        TARGET,
        RegisterFunction::new(move |event: Value| {
            log.0.lock().unwrap().push(event);
            Ok::<_, Error>(Value::Null)
        }),
    );
    let args = json!({ "watch_id": "w1", "notifications": { "profile": "all" } });
    let observer = chat.observe(Source::function(ON_EVENT).args(args), TARGET);
    timeout(Duration::from_secs(30), observer.ready())
        .await
        .expect("the worker answers the observer")
        .expect("the worker takes the observer");
    assert!(!store.exists(), "nothing is watched yet");

    let expires = chrono::Utc::now() + chrono::Duration::hours(1);
    let request =
        json!({ "watch_id": "w1", "repo": "owner/repo", "number": 1, "expires_at": expires });
    let watch = call(&chat, "github::pr::watch", request).await.unwrap();
    assert_eq!(watch["status"], "active", "{watch}");
    assert_eq!(watch["via"], "polling", "{watch}");
    assert_eq!(watch["expires_at"], json!(expires), "{watch}");
    let all = json!(["ci", "comments", "reviews", "pr"]);
    assert_eq!(watch["events"], all, "{watch}");
    let check = &watch["snapshot"]["ci"]["check_run:7"];
    assert_eq!(check["status"], "in_progress", "{watch}");
    let start = told.wait("snapshot", dir).await;
    assert_eq!(start["watch_id"], "w1", "{start}");

    // The look that a start brings is over, so only the tick asks for the next.
    github.quiet().await;
    let asked = github.edit(|pr| {
        let contexts = &mut pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"];
        let check = &mut contexts["nodes"][0];
        check["status"] = json!("COMPLETED");
        check["conclusion"] = json!("FAILURE");
        check["completedAt"] = json!("2026-01-01T00:05:00Z");
    });
    let failed = told.wait("check_run:completed", dir).await;
    assert_eq!(failed["detail"]["conclusion"], "failure", "{failed}");
    assert!(github.asked() > asked);
    settled(&chat).await;
    let before = told.kinds();

    drop(first);
    let gone = async {
        let payload = json!({ "watch_id": "w1" });
        while call(&chat, "github::pr::watch-status", payload.clone())
            .await
            .is_ok()
        {
            sleep(Duration::from_millis(50)).await;
        }
    };
    timeout(Duration::from_secs(30), gone)
        .await
        .expect("the engine lets the killed worker go");
    github.edit(|pr| {
        pr["comments"]["nodes"] = json!([{
            "fullDatabaseId": "1", "url": "https://github.com/owner/repo/pull/1#issuecomment-1",
            "body": "while it was down", "createdAt": "2026-01-01T04:00:00Z", "lastEditedAt": null,
            "author": { "__typename": "User", "login": "reviewer" },
        }]);
    });
    let _second = Process::start(&engine, dir, "github", binary);
    let comment = told.wait("issue_comment:created", dir).await;
    assert_eq!(comment["detail"]["body"], "while it was down", "{comment}");
    let status = settled(&chat).await;
    assert_eq!(status["status"], "active", "{status}");

    // One more look at everything, and still each event was told once.
    call(&chat, "github::pr::recover", json!({})).await.unwrap();
    github.quiet().await;
    settled(&chat).await;
    let mut expected = before.clone();
    expected.push("issue_comment:created".into());
    assert_eq!(told.kinds(), expected, "{}", logs(dir));
    assert_eq!(before, ["snapshot", "check_run:completed"]);

    chat.shutdown_async().await;
}

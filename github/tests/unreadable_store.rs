//! What a worker without webhooks makes of the store that it finds. One that
//! cannot be read is not an empty one: people hear of it, and nothing in it is
//! changed. What it holds goes on. Over the loopback engine, so it runs
//! everywhere.

#[path = "support/webhook_engine.rs"]
#[allow(dead_code)]
mod engine;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use engine::{Engine, wait};
use github::{
    config::Config,
    webhooks::{Job, Watch, WebhookConfig, store::Store},
};
use iii_sdk::{CallRequest, Error, IIIClient, RegisterFunction};
use serde_json::{Value, json};
use tokio::sync::RwLock;

const NAMESPACE: &str = "github";

/// The github worker, started without webhooks on the store at `path`.
struct Worker {
    engine: Engine,
    caller: Arc<IIIClient>,
}

impl Worker {
    async fn start(dir: &Path, path: &Path) -> Self {
        Self::on(Engine::start().await, dir, path).await
    }
    async fn on(mut engine: Engine, dir: &Path, path: &Path) -> Self {
        let state = dir.join("github.json");
        let pr = json!({
            "number": 1, "title": "Add a cache", "url": "https://github.com/owner/repo/pull/1",
            "state": "OPEN", "isDraft": false, "merged": false,
            "updatedAt": "2026-01-01T00:00:00Z", "headRefOid": "head-1",
            "author": { "__typename": "User", "login": "me" },
            "commits": { "nodes": [{ "commit": { "oid": "head-1", "statusCheckRollup": null } }] },
            "comments": { "nodes": [] }, "reviews": { "nodes": [] },
        });
        let github = json!({ "nodes": { "owner/repo#1": pr } });
        std::fs::write(&state, github.to_string()).unwrap();
        let config = Config {
            gh_executable: concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/graph-gh.py")
                .into(),
            token: state.display().to_string(),
            webhooks: WebhookConfig {
                storage_path: path.display().to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let worker = engine.client(NAMESPACE).await;
        let caller = engine.client(NAMESPACE).await;
        github::webhooks::register(&worker, &Arc::new(RwLock::new(Arc::new(config)))).await;
        engine
            .function(NAMESPACE, "github::webhooks::maintain")
            .await;
        Self { engine, caller }
    }
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, Error> {
        self.caller
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(10_000),
            })
            .await
    }
    async fn watch(&self, id: &str) -> Result<Value, Error> {
        let expires = chrono::Utc::now() + chrono::Duration::hours(1);
        let request =
            json!({ "watch_id": id, "repo": "owner/repo", "number": 1, "expires_at": expires });
        self.call("github::pr::watch", request).await
    }
    async fn status(&self, id: &str) -> Result<Value, Error> {
        self.call("github::pr::watch-status", json!({ "watch_id": id }))
            .await
    }
    /// `storage_error`, as the setup page and agents read it.
    async fn storage_error(&self) -> Value {
        let status = self.call("github::setup::webhooks-status", json!({})).await;
        status.unwrap()["storage_error"].clone()
    }
}

/// The store of a process before this one, with the watch `kept` in it.
fn stored(path: &Path) {
    // As that process wrote it.
    let watch: Watch = serde_json::from_value(json!({
        "spec": {
            "watch_id": "kept", "repo": "owner/repo", "number": 1, "events": ["ci"],
            "stop_on": "merged", "expires_at": chrono::Utc::now() + chrono::Duration::hours(1),
        },
        "status": "active",
        "snapshot": { "head_sha": "head-1", "state": "open", "merged": false, "ci": {}, "updated_at": null },
        "lease_id": null, "error": null, "seen": [],
    }))
    .unwrap();
    let store = Store::open(path).unwrap();
    store
        .change(|d| {
            d.watches.insert("kept".into(), watch);
            Ok(())
        })
        .unwrap();
}

fn journal(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}-journal", path.display()))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_does_not_open_is_said_everywhere_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store/store.sqlite3");
    stored(&path);
    let backup = dir.path().join("backup");
    std::fs::rename(&path, &backup).unwrap();
    let broken = b"this was a store once, and is not one any more".as_slice();
    std::fs::write(&path, broken).unwrap();

    let worker = Worker::start(dir.path(), &path).await;
    let said = [
        worker.storage_error().await.to_string(),
        worker.status("kept").await.unwrap_err().to_string(),
        worker.watch("new").await.unwrap_err().to_string(),
    ];
    for said in said {
        for part in [
            path.to_str().unwrap(),
            "file is not a database",
            "Remove that cause",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), broken);

    // With the backup in its place the next watch opens it, without a restart.
    std::fs::rename(&backup, &path).unwrap();
    worker.watch("new").await.unwrap();
    assert_eq!(worker.status("kept").await.unwrap()["status"], "active");
    assert_eq!(worker.storage_error().await, Value::Null);
    worker.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_another_worker_has_open_stays_with_that_one() {
    let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let path = one.path().join("store/store.sqlite3");
    let first = Worker::start(one.path(), &path).await;
    first.watch("kept").await.unwrap();

    let second = Worker::start(two.path(), &path).await;
    let said = [
        second.storage_error().await.to_string(),
        second.status("kept").await.unwrap_err().to_string(),
        second.watch("new").await.unwrap_err().to_string(),
    ];
    for said in said {
        for part in [
            path.to_str().unwrap(),
            "Stop the other worker",
            "another webhooks.storage_path",
        ] {
            assert!(said.contains(part), "no {part:?} in: {said}");
        }
        assert!(
            !said.contains("move"),
            "it would take the file from the first: {said}"
        );
    }
    second.engine.shutdown().await;
    assert_eq!(first.status("kept").await.unwrap()["status"], "active");
    first.watch("later").await.unwrap();
    let kept = Store::inspect(&path).unwrap().watches;
    assert_eq!(kept.keys().collect::<Vec<_>>(), ["kept", "later"]);
    first.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_a_killed_process_was_writing_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let whole = dir.path().join("whole.sqlite3");
    stored(&whole);
    // The disk of a process killed while it wrote: the store, and the journal
    // that takes the change back. Only a writer may apply it.
    let path = dir.path().join("store/store.sqlite3");
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    let writer = rusqlite::Connection::open(&whole).unwrap();
    writer
        .execute_batch(
            "PRAGMA synchronous=OFF; BEGIN IMMEDIATE; UPDATE metadata SET tunnel_status = 'half';",
        )
        .unwrap();
    std::fs::copy(&whole, &path).unwrap();
    std::fs::copy(journal(&whole), journal(&path)).unwrap();
    drop(writer);
    assert!(Store::inspect(&path).is_err(), "reading alone is refused");

    let worker = Worker::start(dir.path(), &path).await;
    assert_eq!(worker.status("kept").await.unwrap()["status"], "active");
    assert_eq!(worker.storage_error().await, Value::Null);
    worker.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_store_nothing_is_watched_and_none_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store/store.sqlite3");
    let worker = Worker::start(dir.path(), &path).await;
    let missing = worker.status("kept").await.unwrap_err().to_string();
    assert!(missing.contains("watch not found"), "{missing}");
    assert_eq!(worker.storage_error().await, Value::Null);
    assert!(!path.exists() && !path.parent().unwrap().exists());
    worker.engine.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_left_behind_is_published_again_once_the_queue_listens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store/store.sqlite3");
    let job = json!({ "kind": "inbox", "repo": "owner/repo", "event": "status", "delivery": "1", "body": {} });
    let job: Job = serde_json::from_value(job).unwrap();
    let insert = |d: &mut github::webhooks::Data| {
        d.jobs.insert("left".into(), job);
        Ok(())
    };
    Store::open(&path).unwrap().change(insert).unwrap();

    // Like the queue worker, it takes what nobody listens to, and that is lost.
    let mut engine = Engine::start().await;
    let queue = engine.client(NAMESPACE).await;
    let published: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = published.clone();
    queue.register_function(
        "iii::durable::publish",
        RegisterFunction::new(move |message: Value| {
            log.lock().unwrap().push(message["data"]["job_id"].clone());
            Ok::<_, Error>(Value::Null)
        }),
    );
    engine.function(NAMESPACE, "iii::durable::publish").await;
    let worker = Worker::on(engine, dir.path(), &path).await;
    let count = || published.lock().unwrap().len();
    wait(|| count() == 1).await;

    // Nothing else publishes: there is no cron worker here.
    queue.register_function(
        "queue::on-message",
        RegisterFunction::new(|message: Value| Ok::<_, Error>(message))
            .args_format_value(json!({ "type": "object" }))
            .private(),
    );
    wait(|| count() == 2).await;
    assert_eq!(*published.lock().unwrap(), ["left", "left"]);
    worker.engine.shutdown().await;
}

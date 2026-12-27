//! "Until a new version" where the only version is the commit of a checkout:
//! it is over when new code runs, not when somebody commits. Over a real store
//! and a real git repository.

#[path = "support/db.rs"]
mod db;
#[path = "support/temp_dir.rs"]
mod temp_dir;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use db::TestDb;
use sentinel::iii_runtime::Checkouts;
use sentinel::ingest::{CheckoutVersions, Ingest, IngestJob, Telemetry, ring::PhantomRing};
use sentinel::registry::{EngineRegistry, FunctionEntry, Registry, WorkerEntry};
use sentinel::service::TraceAvailability;
use sentinel::store::Db;
use sentinel::{
    Counters, RepositoryConfigV1, ResolveRequestV1, SentinelError, Service, Store, TraceSummary,
    WorkerConfig, ids,
};
use serde_json::{Value, json};
use temp_dir::TempDir;

fn git(path: &Path, at_ms: i64, args: &[&str]) -> String {
    let date = format!("@{} +0000", at_ms / 1000);
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["-c", "user.name=Mira", "-c", "user.email=mira@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_COMMITTER_DATE", &date)
        .env("GIT_AUTHOR_DATE", &date)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

/// Commits at a time, and says which commit that is as a version.
fn commit(path: &Path, at_ms: i64) -> String {
    git(
        path,
        at_ms,
        &["commit", "-q", "--allow-empty", "-m", "a fix"],
    );
    format!(
        "git:{}",
        git(path, at_ms, &["rev-parse", "--short", "HEAD"])
    )
}

fn checkouts(path: &Path) -> Checkouts {
    let config = WorkerConfig {
        projects: vec![RepositoryConfigV1 {
            id: "shop".into(),
            path: path.to_str().unwrap().into(),
            workers: vec!["shop".into()],
        }],
        ..WorkerConfig::default()
    };
    Checkouts::new(Arc::new(tokio::sync::RwLock::new(Arc::new(config))))
}

/// One worker without a version, connected since a time, or gone at 0.
struct Shop(Arc<AtomicI64>);

#[async_trait]
impl EngineRegistry for Shop {
    async fn list_functions(&self) -> Result<Vec<FunctionEntry>, SentinelError> {
        Ok(vec![FunctionEntry {
            function_id: "shop::pay".into(),
            namespace: "default".into(),
            worker_name: "shop".into(),
        }])
    }

    async fn list_workers(&self) -> Result<Vec<WorkerEntry>, SentinelError> {
        let since = self.0.load(Ordering::SeqCst);
        let shop = WorkerEntry {
            name: "shop".into(),
            namespace: "default".into(),
            connected_at_ms: Some(since),
            ..WorkerEntry::default()
        };
        Ok(if since > 0 { vec![shop] } else { vec![] })
    }
}

/// Every trace is one failure of the shop, at the time its id says.
struct Failures;

#[async_trait]
impl Telemetry for Failures {
    async fn traces(&self, trace_ids: &[String]) -> Result<Vec<TraceSummary>, SentinelError> {
        let of = |id: &String| TraceSummary {
            trace_id: id.clone(),
            status: "error".into(),
            error_count: 1,
            service_name: Some("shop".into()),
            function_id: Some("shop::pay".into()),
            name: Some("execute shop::pay".into()),
            span_count: 1,
            trace_tags: Default::default(),
        };
        Ok(trace_ids.iter().map(of).collect())
    }

    async fn tree(&self, trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        let nanos = trace_id.parse::<u64>().unwrap() * 1_000_000;
        Ok(vec![json!({
            "trace_id": trace_id,
            "span_id": "leaf",
            "name": "execute shop::pay",
            "service_name": "shop",
            "status": "error",
            "status_description": "no price",
            "start_time_unix_nano": nanos,
            "end_time_unix_nano": nanos,
            "attributes": [],
            "events": [{
                "name": "exception",
                "timestamp_unix_nano": nanos,
                "attributes": [["exception.type", "TypeError"], ["exception.message", "no price"]],
            }],
            "links": [],
            "children": [],
        })])
    }

    async fn logs(&self, _trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        Ok(Vec::new())
    }
}

#[async_trait]
impl TraceAvailability for Failures {
    async fn trace_exists(&self, _trace_id: &str) -> bool {
        false
    }
}

struct Stand {
    ingest: Ingest<TestDb, Shop>,
    registry: Arc<Registry<Shop>>,
    store: Arc<Store<TestDb>>,
    seen: Mutex<i64>,
}

impl Stand {
    async fn fails_at(&self, at_ms: i64) -> (String, String) {
        *self.seen.lock().unwrap() += 1;
        // The snapshot is read again after a moment; here at once.
        self.registry.invalidate().await;
        let job = IngestJob::Trace {
            trace_id: at_ms.to_string(),
        };
        let config = WorkerConfig::default();
        self.ingest.handle(job, &config).await.expect("ingest");
        let rows = self
            .store
            .db()
            .query(
                "SELECT g.status, g.occurrence_count, o.worker_version \
                 FROM sentinel_occurrences o JOIN sentinel_groups g ON g.id = o.group_id \
                 WHERE o.trace_id = ?",
                vec![json!(at_ms.to_string())],
            )
            .await
            .expect("query");
        let row = &rows[0];
        let count = db::plain(row["occurrence_count"].clone());
        assert_eq!(count, *self.seen.lock().unwrap(), "one problem");
        let text = |column: &str| row[column].as_str().unwrap_or_default().to_string();
        (text("status"), text("worker_version"))
    }
}

#[tokio::test]
async fn a_commit_is_no_new_version_until_the_worker_starts_again() {
    let root = TempDir::new("running");
    let path = root.path();
    let now = ids::now_ms();
    let s = 1_000;
    git(path, now, &["init", "-q"]);
    let one = commit(path, now - 900 * s);

    let since = Arc::new(AtomicI64::new(now - 800 * s));
    let registry = Arc::new(Registry::new(Shop(since.clone()), Duration::from_secs(60)));
    let store = Arc::new(Store::new(db::test_db().await));
    store.migrate().await.expect("migrate");
    let stand = Stand {
        ingest: Ingest::new(
            store.clone(),
            Arc::new(Failures),
            registry.clone(),
            Arc::new(checkouts(path)),
            Arc::new(Counters::default()),
            Arc::new(PhantomRing::default()),
        ),
        registry,
        store: store.clone(),
        seen: Mutex::new(0),
    };
    let is = |status: &str, version: &str| (status.to_string(), version.to_string());

    // Sentinel sees it for the first time after somebody committed already.
    let mid = commit(path, now - 700 * s);
    assert_ne!(mid, one);
    assert_eq!(stand.fails_at(now - 600 * s).await, is("new", &one));

    let group_id = store
        .db()
        .query("SELECT id FROM sentinel_groups", vec![])
        .await
        .unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    Service::new(store, Arc::new(Failures))
        .resolve(ResolveRequestV1 {
            group_id,
            until_version_change: true,
            ..Default::default()
        })
        .await
        .expect("resolve");

    // An agent commits the fix; the old process goes on failing, and dies.
    let two = commit(path, now + 10 * s);
    assert_eq!(stand.fails_at(now + 20 * s).await, is("resolved", &one));
    since.store(0, Ordering::SeqCst);
    assert_eq!(stand.fails_at(now + 25 * s).await, is("resolved", &one));

    // It starts again. What the old process still had to say comes late.
    since.store(now + 30 * s, Ordering::SeqCst);
    assert_eq!(stand.fails_at(now + 28 * s).await, is("resolved", &one));
    assert_eq!(stand.fails_at(now + 40 * s).await, is("regressed", &two));
}

#[tokio::test]
async fn a_checkout_without_a_reflog_keeps_the_first_commit_it_was_seen_on() {
    let root = TempDir::new("no-reflog");
    let path = root.path();
    let now = ids::now_ms();
    git(path, now, &["init", "-q"]);
    git(path, now, &["config", "core.logAllRefUpdates", "false"]);
    let one = commit(path, now - 10_000);
    let checkouts = checkouts(path);
    let at = |since| checkouts.running_version("shop", since, now + 60_000);
    assert_eq!(at(None).await, Some(one.clone()), "of a worker nobody saw");
    assert_eq!(at(Some(now)).await, Some(one.clone()));

    let two = commit(path, now + 1_000);
    assert_eq!(at(Some(now)).await, Some(one.clone()));
    assert_eq!(at(None).await, Some(one), "gone, with the code it had");
    assert_eq!(at(Some(now + 2_000)).await, Some(two.clone()));
    assert_eq!(checkouts.version_for("shop").await, Some(two), "to read");
    assert_eq!(checkouts.running_version("stock", None, now).await, None);
}

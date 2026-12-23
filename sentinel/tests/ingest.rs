//! The ingest pipeline end to end, over a real store (see support/db.rs).
//!
//! The engine is faked because its telemetry is what we are simulating; the
//! store is not, because what these tests are really checking is that a tick
//! becomes the right row.

#[path = "support/db.rs"]
mod db;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use db::TestDb;
use sentinel::ingest::{
    CheckoutVersions, Ingest, IngestJob, TICK_BACKLOG_MAX, Telemetry, ring::PhantomRing,
};
use sentinel::registry::{EngineRegistry, FunctionEntry, Registry, WorkerEntry};
use sentinel::store::Db;
use sentinel::{
    Counters, GroupStatusV1, SentinelError, Store, TraceStoreStateV1, TraceSummary, WorkerConfig,
};
use serde_json::{Value, json};

const NOW_NANOS: u64 = 1_789_000_000_500_000_000;
/// What the engine answers, as the SDK and the runtime render it, with no span store.
const SPAN_STORE_DISABLED: &str = "engine::traces::list: remote error \
     (memory_exporter_not_enabled): In-memory span storage is not available. \
     Set exporter: memory or both in config.";

#[derive(Clone, Default)]
struct FakeEngineTelemetry {
    summaries: BTreeMap<String, TraceSummary>,
    trees: BTreeMap<String, Vec<Value>>,
    logs: BTreeMap<String, Vec<Value>>,
    /// Every read of the summaries fails with this.
    read_error: Option<String>,
    /// The next this-many reads time out, then reads answer again.
    failures_left: Arc<AtomicU64>,
    /// A trace a read before this time does not see yet.
    visible_at: BTreeMap<String, tokio::time::Instant>,
    /// A read before this sees nothing: the engine has broadcast the spans and
    /// not stored them yet.
    stored_at: Option<tokio::time::Instant>,
    reads: Arc<AtomicU64>,
}

#[async_trait]
impl Telemetry for FakeEngineTelemetry {
    async fn traces(&self, trace_ids: &[String]) -> Result<Vec<TraceSummary>, SentinelError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        if let Some(message) = &self.read_error {
            return Err(SentinelError::dependency(message));
        }
        if self
            .failures_left
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(1)
            })
            .is_ok()
        {
            return Err(SentinelError::dependency(
                "engine::traces::list: invocation timed out",
            ));
        }
        if self
            .stored_at
            .is_some_and(|at| tokio::time::Instant::now() < at)
        {
            return Ok(Vec::new());
        }
        let now = tokio::time::Instant::now();
        Ok(trace_ids
            .iter()
            .filter(|id| self.visible_at.get(*id).is_none_or(|at| now >= *at))
            .filter_map(|id| self.summaries.get(id).cloned())
            .collect())
    }

    async fn tree(&self, trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        Ok(self.trees.get(trace_id).cloned().unwrap_or_default())
    }

    async fn logs(&self, trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        Ok(self.logs.get(trace_id).cloned().unwrap_or_default())
    }
}

struct FakeRegistry;

#[async_trait]
impl EngineRegistry for FakeRegistry {
    async fn list_functions(&self) -> Result<Vec<FunctionEntry>, SentinelError> {
        Ok(vec![
            FunctionEntry {
                function_id: "state::compare-and-set".into(),
                namespace: "default".into(),
                worker_name: "state".into(),
            },
            FunctionEntry {
                function_id: "queue::deliver".into(),
                namespace: "default".into(),
                worker_name: "queue".into(),
            },
        ])
    }

    async fn list_workers(&self) -> Result<Vec<WorkerEntry>, SentinelError> {
        Ok(vec![
            WorkerEntry {
                name: "state".into(),
                namespace: "default".into(),
                version: Some("0.23.0".into()),
                ..WorkerEntry::default()
            },
            WorkerEntry {
                name: "queue".into(),
                namespace: "default".into(),
                version: Some("0.22.1-dev".into()),
                ..WorkerEntry::default()
            },
        ])
    }
}

struct FakeCheckouts;

#[async_trait]
impl CheckoutVersions for FakeCheckouts {
    async fn version_for(&self, worker: &str) -> Option<String> {
        // Only `queue` reports a development version here.
        (worker == "queue").then(|| "git:4662b0d".to_string())
    }
}

struct Harness {
    ingest: Ingest<TestDb, FakeRegistry>,
    store: Arc<Store<TestDb>>,
    counters: Arc<Counters>,
    ring: Arc<PhantomRing>,
    telemetry: Arc<FakeEngineTelemetry>,
    config: WorkerConfig,
}

async fn harness(telemetry: FakeEngineTelemetry) -> Harness {
    let store = Arc::new(Store::new(db::test_db().await));
    store.migrate().await.expect("migrate");
    let counters = Arc::new(Counters::default());
    let ring = Arc::new(PhantomRing::default());
    let telemetry = Arc::new(telemetry);
    let ingest = Ingest::new(
        store.clone(),
        telemetry.clone(),
        Arc::new(Registry::new(FakeRegistry, Duration::from_secs(60))),
        Arc::new(FakeCheckouts),
        counters.clone(),
        ring.clone(),
    );
    Harness {
        ingest,
        store,
        counters,
        ring,
        telemetry,
        config: WorkerConfig::default(),
    }
}

fn summary(trace_id: &str, service: &str, function: &str, tags: &[(&str, &str)]) -> TraceSummary {
    TraceSummary {
        trace_id: trace_id.into(),
        status: "error".into(),
        error_count: 1,
        service_name: Some(service.into()),
        function_id: Some(function.into()),
        name: Some(format!("execute {function}")),
        span_count: 0,
        trace_tags: tags
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
    }
}

fn span(id: &str, name: &str, service: &str, status: &str, children: Value) -> Value {
    json!({
        "span_id": id,
        "name": name,
        "service_name": service,
        "status": status,
        "start_time_unix_nano": NOW_NANOS,
        "end_time_unix_nano": NOW_NANOS + 500_000,
        "attributes": [],
        "events": [],
        "links": [],
        "children": children,
    })
}

fn with_parent(mut value: Value, parent: &str) -> Value {
    value["parent_span_id"] = json!(parent);
    value
}

/// The failure this worker was built for: a compare-and-set rejected inside a
/// harness turn, with the callee's own span missing so the failing span is
/// the engine's `call` hop.
fn cas_trace() -> (TraceSummary, Vec<Value>) {
    let mut leaf = with_parent(
        span(
            "leaf",
            "call state::compare-and-set",
            "iii",
            "error",
            json!([]),
        ),
        "step",
    );
    leaf["status_description"] = json!("expected version 41, found 42");
    leaf["events"] = json!([{
        "name": "exception",
        "timestamp_unix_nano": NOW_NANOS,
        "attributes": [
            ["exception.type", "CasMismatch"],
            ["exception.message", "expected version 41, found 42"],
        ],
    }]);
    let step = with_parent(
        span(
            "step",
            "harness::turn step",
            "harness",
            "error",
            json!([leaf]),
        ),
        "root",
    );
    let root = span(
        "root",
        "execute harness::send",
        "harness",
        "error",
        json!([step]),
    );
    (
        summary(
            "t1",
            "harness",
            "harness::send",
            &[("iii.session.id", "s_7a1"), ("iii.message.id", "t_12")],
        ),
        vec![root],
    )
}

async fn count(store: &Store<TestDb>, sql: &str) -> i64 {
    store
        .db()
        .query(sql, vec![])
        .await
        .expect("query")
        .first()
        .and_then(|row| row.values().next().cloned())
        .and_then(|value| sentinel::store::integer(&value))
        .unwrap_or(0)
}

async fn one(store: &Store<TestDb>, sql: &str) -> Value {
    store
        .db()
        .query(sql, vec![])
        .await
        .expect("query")
        .first()
        .and_then(|row| row.values().next().cloned())
        .map(db::plain)
        .unwrap_or(Value::Null)
}

fn clean(trace_id: &str) -> TraceSummary {
    TraceSummary {
        trace_id: trace_id.into(),
        status: "ok".into(),
        ..TraceSummary::default()
    }
}

fn ids(trace_ids: &[&str]) -> Vec<String> {
    trace_ids.iter().map(|id| id.to_string()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_tick_of_one_failing_and_two_clean_traces_queues_one_job_that_records_the_group() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    telemetry.summaries.insert("c1".into(), clean("c1"));
    telemetry.summaries.insert("c2".into(), clean("c2"));
    let reads = telemetry.reads.clone();
    let harness = harness(telemetry).await;

    let queued = harness
        .ingest
        .filter_tick(&ids(&["c1", "t1", "c2"]))
        .await
        .0;

    assert_eq!(queued, ids(&["t1"]), "a clean trace must cost no job");
    assert_eq!(reads.load(Ordering::Relaxed), 1, "the tick is one read");
    assert_eq!(harness.counters.trace_store(), TraceStoreStateV1::Memory);
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 0);

    let report = harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: queued[0].clone(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");
    assert_eq!(report.recorded, 1);
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1
    );
}

#[tokio::test(start_paused = true)]
async fn a_tick_keeps_a_trace_by_its_error_count_or_by_its_status_in_any_case() {
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert(
        "counted".into(),
        TraceSummary {
            error_count: 2,
            ..clean("counted")
        },
    );
    telemetry.summaries.insert(
        "tagged".into(),
        TraceSummary {
            status: "ERROR".into(),
            ..clean("tagged")
        },
    );
    let harness = harness(telemetry).await;

    assert_eq!(
        harness
            .ingest
            .filter_tick(&ids(&["counted", "tagged"]))
            .await
            .0,
        ids(&["counted", "tagged"])
    );
}

/// The engine broadcasts a span before it stores it, and the last span of a
/// trace never ticks again: a read on the tick would lose that error for good.
#[tokio::test(start_paused = true)]
async fn a_span_the_engine_stores_just_after_its_tick_is_still_seen() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    telemetry.stored_at = Some(tokio::time::Instant::now() + Duration::from_millis(100));
    let harness = harness(telemetry).await;

    assert_eq!(
        harness.ingest.filter_tick(&ids(&["t1"])).await.0,
        ids(&["t1"])
    );
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 0);
}

#[tokio::test(start_paused = true)]
async fn a_read_failure_queues_nothing_and_reads_the_ids_again_after_a_backoff() {
    let (summary, _) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.summaries.insert("c1".into(), clean("c1"));
    telemetry.summaries.insert("c2".into(), clean("c2"));
    telemetry.failures_left.store(1, Ordering::Relaxed);
    let reads = telemetry.reads.clone();
    let harness = harness(telemetry).await;

    assert!(
        harness
            .ingest
            .filter_tick(&ids(&["t1", "c1"]))
            .await
            .0
            .is_empty(),
        "a failed read must not turn into a job, and a read, per trace"
    );
    assert!(
        harness.ingest.filter_tick(&ids(&["c2"])).await.0.is_empty(),
        "inside the backoff a tick only adds its ids"
    );
    assert_eq!(reads.load(Ordering::Relaxed), 1);

    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(
        harness.ingest.filter_tick(&[]).await.0,
        ids(&["t1"]),
        "one read takes every id that waited, so the error is not lost"
    );
    assert_eq!(reads.load(Ordering::Relaxed), 2);
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 0);
}

#[tokio::test(start_paused = true)]
async fn ticks_that_arrive_during_a_read_join_it_instead_of_starting_their_own() {
    let (summary, _) = cas_trace();
    let mut other = summary.clone();
    other.trace_id = "t2".into();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.summaries.insert("t2".into(), other);
    let reads = telemetry.reads.clone();
    let harness = harness(telemetry).await;

    let (t1, t2) = (ids(&["t1"]), ids(&["t2"]));
    let (first, second) = tokio::join!(
        harness.ingest.filter_tick(&t1),
        harness.ingest.filter_tick(&t2),
    );

    assert_eq!(first.0, ids(&["t1", "t2"]));
    assert!(second.0.is_empty(), "its id rode on the read in flight");
    assert_eq!(reads.load(Ordering::Relaxed), 1);
}

#[tokio::test(start_paused = true)]
async fn a_backlog_past_its_cap_drops_the_oldest_ids_and_counts_them() {
    let telemetry = FakeEngineTelemetry {
        read_error: Some("engine::traces::list: invocation timed out".into()),
        ..FakeEngineTelemetry::default()
    };
    let harness = harness(telemetry).await;
    let many: Vec<String> = (0..TICK_BACKLOG_MAX + 10)
        .map(|n| format!("t{n}"))
        .collect();

    assert!(harness.ingest.filter_tick(&many).await.0.is_empty());
    let counts = harness.counters.ingest_snapshot(0);
    assert_eq!(counts.tick_backlog_dropped, 10);
    assert_eq!(
        counts.lost_before_capture, 0,
        "the engine's ring lost nothing"
    );
}

#[tokio::test(start_paused = true)]
async fn a_trace_that_ticks_again_while_waiting_is_read_one_window_after_its_latest_tick() {
    let (summary, _) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    // A second tick 250 ms in carries t1's error span, stored 100 ms after it.
    telemetry.visible_at.insert(
        "t1".into(),
        tokio::time::Instant::now() + Duration::from_millis(350),
    );
    let harness = harness(telemetry).await;

    let t1 = ids(&["t1"]);
    let (first, second) = tokio::join!(harness.ingest.filter_tick(&t1), async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        harness.ingest.filter_tick(&t1).await
    });

    assert_eq!(first.0, ids(&["t1"]), "read after the second tick's window");
    assert!(second.0.is_empty());
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 0);
}

#[tokio::test(start_paused = true)]
async fn after_a_failed_read_the_backlog_says_when_to_read_it_again() {
    let (summary, _) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.failures_left.store(1, Ordering::Relaxed);
    let harness = harness(telemetry).await;
    assert!(harness.ingest.tick_backlog_due().is_none());

    let started = tokio::time::Instant::now();
    assert!(harness.ingest.filter_tick(&ids(&["t1"])).await.0.is_empty());
    let due = harness
        .ingest
        .tick_backlog_due()
        .expect("the failed id waits for a later read");
    assert!(
        due >= started + Duration::from_millis(1300),
        "not before the backoff that follows the read at 300 ms"
    );

    tokio::time::sleep_until(due).await;
    assert_eq!(
        harness.ingest.filter_tick(&[]).await.0,
        ids(&["t1"]),
        "a read with no new tick drains what waited"
    );
    assert!(harness.ingest.tick_backlog_due().is_none());

    assert!(harness.ingest.claim_tick_drain());
    assert!(
        !harness.ingest.claim_tick_drain(),
        "one scheduled read at a time"
    );
    harness.ingest.release_tick_drain();
    assert!(harness.ingest.claim_tick_drain());
}

#[tokio::test(start_paused = true)]
async fn an_id_that_joins_a_read_in_flight_still_waits_for_the_engine_to_store_its_span() {
    let (summary, _) = cas_trace();
    let mut other = summary.clone();
    other.trace_id = "t2".into();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.summaries.insert("t2".into(), other);
    // t2 ticks 250 ms into t1's read delay; the engine stores its span 100 ms later.
    telemetry.visible_at.insert(
        "t2".into(),
        tokio::time::Instant::now() + Duration::from_millis(350),
    );
    let harness = harness(telemetry).await;

    let (t1, t2) = (ids(&["t1"]), ids(&["t2"]));
    let (first, second) = tokio::join!(harness.ingest.filter_tick(&t1), async {
        tokio::time::sleep(Duration::from_millis(250)).await;
        harness.ingest.filter_tick(&t2).await
    });

    assert_eq!(
        first.0,
        ids(&["t1", "t2"]),
        "t2 is read one window after its own tick, not at t1's"
    );
    assert!(second.0.is_empty());
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 0);
}

#[tokio::test(start_paused = true)]
async fn a_disabled_span_store_queues_nothing_and_says_so() {
    let telemetry = FakeEngineTelemetry {
        read_error: Some(SPAN_STORE_DISABLED.into()),
        ..FakeEngineTelemetry::default()
    };
    let harness = harness(telemetry).await;

    assert!(
        harness
            .ingest
            .filter_tick(&ids(&["t1", "t2"]))
            .await
            .0
            .is_empty()
    );
    assert_eq!(harness.counters.trace_store(), TraceStoreStateV1::Disabled);
}

#[tokio::test(start_paused = true)]
async fn a_trace_gone_from_the_answer_counts_as_lost_at_the_tick() {
    let (summary, _) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    let harness = harness(telemetry).await;

    assert_eq!(
        harness.ingest.filter_tick(&ids(&["t1", "gone"])).await.0,
        ids(&["t1"])
    );
    assert_eq!(harness.counters.ingest_snapshot(0).lost_before_capture, 1);
}

#[tokio::test]
async fn a_log_runs_on_its_own_when_the_engine_has_no_span_store() {
    let telemetry = FakeEngineTelemetry {
        read_error: Some(SPAN_STORE_DISABLED.into()),
        ..FakeEngineTelemetry::default()
    };
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Log {
                trace_id: "t1".into(),
                log: json!({
                    "timestamp_unix_nano": NOW_NANOS,
                    "severity_text": "ERROR",
                    "body": "compare-and-set rejected",
                    "attributes": {},
                    "trace_id": "t1",
                    "span_id": "leaf",
                    "service_name": "harness",
                }),
            },
            &harness.config,
        )
        .await
        .expect("a missing span store is a state, not a failure for the queue to retry");

    assert_eq!(harness.counters.trace_store(), TraceStoreStateV1::Disabled);
    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_occurrences WHERE pending_join = 1"
        )
        .await,
        1
    );
}

/// Whoever wrote the log or carried the span: an error that is an ignored
/// worker's is not recorded, by its name, its alias or its function.
#[tokio::test]
async fn an_ignored_worker_is_ignored_in_the_logs_as_in_the_traces() {
    let occurrences = "SELECT COUNT(*) FROM sentinel_occurrences";
    let log = |service: &str, function: Option<&str>| IngestJob::Log {
        trace_id: "-".into(),
        log: json!({
            "timestamp_unix_nano": NOW_NANOS,
            "severity_text": "ERROR",
            "body": "redelivery exhausted",
            "attributes": function.map_or(json!({}), |id| json!({ "function_id": id })),
            "service_name": service,
        }),
    };
    let in_trace = |job: IngestJob| match job {
        IngestJob::Log { mut log, .. } => {
            log["trace_id"] = json!("t1");
            IngestJob::Log {
                trace_id: "t1".into(),
                log,
            }
        }
        other => other,
    };
    let (summary, tree) = cas_trace();
    let id = summary.trace_id.clone();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.trees.insert(id.clone(), tree);
    telemetry.summaries.insert(id.clone(), summary);
    for (what, job, ignored, kept) in [
        ("its log", log("queue", None), "queue", 0),
        ("its log, by an alias", log("queue-bin", None), "queue", 0),
        (
            "the engine's log about its function",
            log("iii", Some("queue::deliver")),
            "queue",
            0,
        ),
        ("another one's log", log("state", None), "queue", 1),
        (
            "a trace of another one that fails in it",
            IngestJob::Trace {
                trace_id: id.clone(),
            },
            "state",
            0,
        ),
        (
            "a trace that has nothing of it",
            IngestJob::Trace {
                trace_id: id.clone(),
            },
            "queue",
            1,
        ),
        (
            "a trace it began, in which another one fails",
            IngestJob::Trace { trace_id: id },
            "harness",
            1,
        ),
        (
            "another one's log in a trace it began",
            in_trace(log("state", None)),
            "harness",
            1,
        ),
    ] {
        let mut harness = harness(telemetry.clone()).await;
        let alias = ("queue-bin".to_string(), "queue".to_string());
        harness.config.service_aliases = BTreeMap::from([alias]);
        harness.config.ignore_services = vec![ignored.into()];
        let done = harness.ingest.handle(job, &harness.config).await;
        done.expect(what);
        assert_eq!(count(&harness.store, occurrences).await, kept, "{what}");
        let dropped = harness.counters.ingest_snapshot(0).dropped_ignored_service;
        assert_eq!(dropped, u64::from(kept == 0), "{what}");
    }
}

/// Functions that failed, each called by the one before it, and what each says.
fn calls(chain: &[(&str, &str)], more: Vec<Value>) -> Vec<Value> {
    let mut under = more;
    for (at, (function, words)) in chain.iter().enumerate().rev() {
        let worker = function.split("::").next().unwrap();
        let name = format!("execute {function}");
        let mut one = span(function, &name, worker, "error", json!(under));
        if !words.is_empty() {
            one["status_description"] = json!(words);
        }
        under = match at {
            0 => vec![one],
            _ => vec![with_parent(one, chain[at - 1].0)],
        };
    }
    under
}

/// A worker that catches an ignored one's failure, and then breaks for a
/// reason of its own, is heard; one that only hands the failure on is not.
#[tokio::test]
async fn behind_an_ignored_worker_the_caller_that_broke_by_itself_is_recorded() {
    let state = ("state::get", "state is down");
    let api = ("api::post", "");
    let own = ("shop::refund", "refund of 12 has no order");
    let shop = |words: &'static str| vec![api, ("shop::refund", words), state];
    // Beside the call of `state`, under the same caller.
    let beside = |function: &str, words: &str| {
        let one = calls(&[(function, words)], vec![]).remove(0);
        vec![with_parent(one, "shop::refund")]
    };
    let groups = "SELECT COUNT(*) FROM sentinel_groups WHERE service_name = ?";
    let one = || vec!["state"];
    for (what, chain, more, ignored, heard) in [
        ("says nothing", shop(""), vec![], one(), None),
        (
            "hands it on",
            shop("invocation_failed: state is down"),
            vec![],
            one(),
            None,
        ),
        (
            "ends its own words with it",
            shop("refund not read: state is down"),
            vec![],
            one(),
            None,
        ),
        (
            "has it in the middle",
            shop("refund not read: state is down (after 3 tries)"),
            vec![],
            one(),
            Some("shop"),
        ),
        (
            "ends the same, with no colon before",
            shop("nobody says why state is down"),
            vec![],
            one(),
            Some("shop"),
        ),
        (
            "hands on a word or two",
            vec![
                (
                    "shop::refund",
                    "invocation_failed: handler error: not found",
                ),
                ("state::get", "not found"),
            ],
            vec![],
            one(),
            None,
        ),
        (
            "hands two words on behind all that an SDK writes",
            vec![
                ("shop::a", "remote error (timeout): not found"),
                ("shop::b", "shop::c: not found"),
                ("shop::c", "TypeError: not found"),
                ("shop::d", "OrderException: not found"),
                ("state::get", "not found"),
            ],
            vec![],
            one(),
            None,
        ),
        (
            "ends its own words with the same two",
            vec![
                ("shop::refund", "invoice of today: not found"),
                ("state::get", "not found"),
            ],
            vec![],
            one(),
            Some("shop"),
        ),
        (
            "breaks by itself",
            vec![api, own, state],
            vec![],
            one(),
            Some("shop"),
        ),
        (
            "breaks by itself after two of them",
            vec![api, own],
            [
                beside("state::get", "state is down"),
                beside("state::set", "state is down"),
            ]
            .concat(),
            one(),
            Some("shop"),
        ),
        (
            "is ignored too",
            vec![api, own, state],
            vec![],
            vec!["state", "shop"],
            None,
        ),
        (
            "is above two that are ignored too",
            vec![
                ("api::post", "no page for this order"),
                own,
                ("stock::hold", "nothing left to hold"),
                state,
            ],
            vec![],
            vec!["state", "stock", "shop"],
            Some("api"),
        ),
        (
            "is above the engine's own",
            vec![own, ("engine::call", "the channel closed"), state],
            vec![],
            one(),
            Some("shop"),
        ),
        (
            "hands on what another one said",
            vec![
                api,
                ("shop::refund", "invocation_failed: the mailbox is full"),
            ],
            [
                beside("state::get", "state is down"),
                beside("mailer::send", "the mailbox is full"),
            ]
            .concat(),
            one(),
            Some("mailer"),
        ),
    ] {
        let tree = calls(&chain, more);
        let summary = summary("t1", "api", "api::post", &[]);
        let mut telemetry = FakeEngineTelemetry::default();
        telemetry.summaries.insert("t1".into(), summary);
        telemetry.trees.insert("t1".into(), tree);
        let mut harness = harness(telemetry).await;
        harness.config.ignore_services = ignored.into_iter().map(String::from).collect();
        let job = IngestJob::Trace {
            trace_id: "t1".into(),
        };
        let done = harness.ingest.handle(job, &harness.config).await;
        done.expect(what);
        let occurrences = "SELECT COUNT(*) FROM sentinel_occurrences";
        let kept = count(&harness.store, occurrences).await;
        assert_eq!(kept, i64::from(heard.is_some()), "{what}");
        if let Some(worker) = heard {
            let of = harness.store.db().query(groups, vec![json!(worker)]).await;
            let of = of.unwrap()[0]
                .values()
                .next()
                .and_then(sentinel::store::integer);
            assert_eq!(of, Some(1), "{what}");
        }
        // The re-read finds the same span, which is no leaf of the trace.
        settle(&harness.ingest, "t1", &harness.config).await;
        let settled = "SELECT COUNT(*) FROM sentinel_occurrences WHERE settled = 1";
        assert_eq!(count(&harness.store, settled).await, kept, "{what}");
    }
}

#[tokio::test]
async fn a_tick_of_only_this_workers_own_traces_reads_nothing() {
    let telemetry = FakeEngineTelemetry::default();
    let reads = telemetry.reads.clone();
    let harness = harness(telemetry).await;
    harness.ring.remember("own");

    let (queued, phantom_dropped) = harness.ingest.filter_tick(&ids(&["own"])).await;

    assert!(queued.is_empty());
    assert_eq!(phantom_dropped, 1);
    assert_eq!(reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn an_empty_tick_reads_nothing() {
    let telemetry = FakeEngineTelemetry::default();
    let reads = telemetry.reads.clone();
    let harness = harness(telemetry).await;

    assert!(harness.ingest.filter_tick(&[]).await.0.is_empty());
    assert_eq!(reads.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn a_tick_becomes_a_group_attributed_to_the_worker_that_owns_the_function() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;

    let report = harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(report.recorded, 1, "the cascade is one failure, not three");
    assert!(report.events[0].created);
    assert!(
        report
            .follow_up
            .iter()
            .any(|job| matches!(job, IngestJob::Settle { .. })),
        "a settle pass is scheduled to catch ancestors that were still open"
    );

    assert_eq!(
        one(&harness.store, "SELECT service_name FROM sentinel_groups").await,
        json!("state"),
        "the owner of the function, not the `iii` hop that carried the failure"
    );
    assert_eq!(
        one(&harness.store, "SELECT title FROM sentinel_groups").await,
        json!("CasMismatch: expected version <n>, found <n>")
    );
    assert_eq!(
        one(&harness.store, "SELECT last_version FROM sentinel_groups").await,
        json!("0.23.0")
    );
    assert_eq!(
        one(
            &harness.store,
            "SELECT session_id FROM sentinel_occurrences"
        )
        .await,
        json!("s_7a1"),
        "the session comes from the trace tags"
    );
    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_group_sessions"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn the_settle_pass_refreshes_the_trace_without_re_filing_it() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");
    harness
        .ingest
        .handle(
            IngestJob::Settle {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("settle");

    let evidence = one(&harness.store, "SELECT evidence FROM sentinel_occurrences").await;
    let bundle: Value =
        serde_json::from_str(evidence.as_str().expect("stored")).expect("evidence parses");
    assert_eq!(bundle["settled"], json!(true), "the re-read is recorded");
    assert_eq!(
        bundle["worker"]["service_name"],
        json!("state"),
        "a span names the process that emitted it; the bundle keeps the owner \
         the registry resolved"
    );
    assert_eq!(
        one(&harness.store, "SELECT settled FROM sentinel_occurrences").await,
        json!(1)
    );
}

#[tokio::test]
async fn the_same_span_ticking_twice_is_one_occurrence() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;

    // Ticks fire on span open and on span close.
    for _ in 0..2 {
        harness
            .ingest
            .handle(
                IngestJob::Trace {
                    trace_id: "t1".into(),
                },
                &harness.config,
            )
            .await
            .expect("ingest");
    }

    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1
    );
    assert_eq!(
        one(
            &harness.store,
            "SELECT occurrence_count FROM sentinel_groups"
        )
        .await,
        json!(1)
    );
    assert_eq!(harness.counters.ingest_snapshot(0).deduped, 1);
}

#[tokio::test]
async fn a_trace_this_worker_caused_is_never_ingested() {
    let mut telemetry = FakeEngineTelemetry::default();
    // The sentinel's own queue step, whose `database::execute` failed.
    let db = with_parent(
        span(
            "db",
            "execute database::execute",
            "database",
            "error",
            json!([]),
        ),
        "own",
    );
    let own = span(
        "own",
        "execute sentinel::ingest",
        "sentinel",
        "error",
        json!([db]),
    );
    telemetry.summaries.insert(
        "own".into(),
        summary("own", "sentinel", "sentinel::ingest", &[]),
    );
    telemetry.trees.insert("own".into(), vec![own]);
    let harness = harness(telemetry).await;

    let report = harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "own".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(report.recorded, 0);
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        0
    );
    assert_eq!(harness.counters.ingest_snapshot(0).dropped_own_trace, 1);
}

#[tokio::test]
async fn an_investigations_own_trace_is_never_ingested() {
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert(
        "inv".into(),
        summary(
            "inv",
            "ide",
            "coder::read-file",
            &[("iii.session.id", "sentinel-inv-01j8m2")],
        ),
    );
    telemetry.trees.insert(
        "inv".into(),
        vec![span(
            "a",
            "execute coder::read-file",
            "ide",
            "error",
            json!([]),
        )],
    );
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "inv".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        0
    );
    assert_eq!(harness.counters.ingest_snapshot(0).dropped_investigation, 1);
}

#[tokio::test]
async fn a_trace_that_left_the_ring_before_the_job_ran_is_counted_not_guessed() {
    let harness = harness(FakeEngineTelemetry::default()).await;
    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "gone".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        0
    );
    assert_eq!(
        harness.counters.ingest_snapshot(0).lost_before_capture,
        1,
        "the number that tells an operator to raise the engine's span budget"
    );
}

#[tokio::test]
async fn a_secret_in_a_failure_message_never_reaches_the_store() {
    let mut telemetry = FakeEngineTelemetry::default();
    let mut leaf = span(
        "leaf",
        "execute state::compare-and-set",
        "state",
        "error",
        json!([]),
    );
    leaf["status_description"] = json!("could not connect to postgres://admin:hunter2@db:5432/app");
    telemetry.summaries.insert(
        "t1".into(),
        summary("t1", "state", "state::compare-and-set", &[]),
    );
    telemetry.trees.insert("t1".into(), vec![leaf]);
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    let stored = one(&harness.store, "SELECT message FROM sentinel_occurrences").await;
    let evidence = one(&harness.store, "SELECT evidence FROM sentinel_occurrences").await;
    assert!(!stored.to_string().contains("hunter2"), "{stored}");
    assert!(!evidence.to_string().contains("hunter2"), "{evidence}");
    assert!(harness.counters.ingest_snapshot(0).redactions >= 1);
}

#[tokio::test]
async fn a_log_waits_for_the_span_of_its_own_trace_and_then_folds_into_it() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;

    let log = json!({
        "timestamp_unix_nano": NOW_NANOS,
        "severity_text": "ERROR",
        "body": "compare-and-set rejected",
        "attributes": { "code.function": "retry_step" },
        "trace_id": "t1",
        "span_id": "leaf",
        "service_name": "harness",
    });

    // The log is emitted inside the handler; the span closes after it.
    let report = harness
        .ingest
        .handle(
            IngestJob::Log {
                trace_id: "t1".into(),
                log: log.clone(),
            },
            &harness.config,
        )
        .await
        .expect("log");
    // Queued at once, these run ahead of the span job behind this log in the
    // trace's queue.
    for job in report.follow_up {
        harness
            .ingest
            .handle(job, &harness.config)
            .await
            .expect("follow-up");
    }

    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_occurrences WHERE pending_join = 1"
        )
        .await,
        1,
        "an ERROR log never becomes a group on arrival"
    );
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        0
    );

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_occurrences WHERE pending_join = 1"
        )
        .await,
        0,
        "the span explains the log, so the placeholder goes"
    );
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1,
        "one group, from the span — not a second one from the log"
    );
}

#[tokio::test]
async fn a_log_arriving_after_its_span_becomes_evidence_rather_than_a_group() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    harness
        .ingest
        .handle(
            IngestJob::Log {
                trace_id: "t1".into(),
                log: json!({
                    "timestamp_unix_nano": NOW_NANOS + 1,
                    "severity_text": "ERROR",
                    "body": "retrying step 2/3",
                    "attributes": {},
                    "trace_id": "t1",
                    "span_id": "leaf",
                    "service_name": "harness",
                }),
            },
            &harness.config,
        )
        .await
        .expect("log");

    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1
    );
    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_occurrences WHERE pending_join = 1"
        )
        .await,
        0
    );
    let evidence = one(&harness.store, "SELECT evidence FROM sentinel_occurrences").await;
    assert!(
        evidence.to_string().contains("retrying step 2/3"),
        "the log joined the evidence of the failure it belongs to"
    );
}

#[tokio::test]
async fn a_log_whose_span_never_arrives_is_promoted_to_a_group_of_its_own() {
    let mut telemetry = FakeEngineTelemetry::default();
    // The trace exists but never produces an error span: a background loop
    // that logged and carried on.
    telemetry
        .summaries
        .insert("t2".into(), summary("t2", "queue", "queue::deliver", &[]));
    let harness = harness(telemetry).await;

    let arriving = sentinel::ids::now_ms();
    let report = harness
        .ingest
        .handle(
            IngestJob::Log {
                trace_id: "t2".into(),
                log: json!({
                    "timestamp_unix_nano": NOW_NANOS,
                    "severity_text": "ERROR",
                    "body": "redelivery exhausted after 3 attempts",
                    "attributes": { "code.function": "deliver" },
                    "trace_id": "t2",
                    "span_id": "s2",
                    "service_name": "queue",
                }),
            },
            &harness.config,
        )
        .await
        .expect("log");
    let arrived = sentinel::ids::now_ms();

    assert!(
        report.follow_up.is_empty(),
        "nothing promotes the log before its wait runs out"
    );

    let window = harness.config.sources.log.join_window_ms as i64;
    assert!(
        harness
            .store
            .due_pending_logs(arriving + window - 1, 100)
            .await
            .expect("read")
            .is_empty(),
        "the log is still waiting for its span"
    );
    let due = harness
        .store
        .due_pending_logs(arrived + window, 100)
        .await
        .expect("read");
    assert_eq!(due.len(), 1, "the sweep claims it when the wait runs out");

    harness
        .ingest
        .handle(
            IngestJob::Promote {
                trace_id: "t2".into(),
                occurrence_id: due[0].id.clone(),
            },
            &harness.config,
        )
        .await
        .expect("promote");

    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1
    );
    assert_eq!(
        one(&harness.store, "SELECT source FROM sentinel_groups").await,
        json!("log")
    );
    assert_eq!(
        one(&harness.store, "SELECT title FROM sentinel_groups").await,
        json!("deliver: redelivery exhausted after <n> attempts")
    );
    assert_eq!(
        one(&harness.store, "SELECT last_version FROM sentinel_groups").await,
        json!("git:4662b0d"),
        "a development version is replaced by the commit of the mapped checkout"
    );
    assert_eq!(
        count(
            &harness.store,
            "SELECT COUNT(*) FROM sentinel_occurrences WHERE pending_join = 1"
        )
        .await,
        0,
        "promotion attaches the row it was already holding"
    );
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_occurrences").await,
        1,
        "and does not insert a second one"
    );
}

/// Ingests an ERROR log stamped `skew_ms` off the real clock; answers the times around its arrival.
async fn log_stamped_off_by(harness: &Harness, skew_ms: i64) -> (i64, i64) {
    let arriving = sentinel::ids::now_ms();
    harness
        .ingest
        .handle(
            IngestJob::Log {
                trace_id: "t2".into(),
                log: json!({
                    "timestamp_unix_nano": (arriving + skew_ms) as u64 * 1_000_000,
                    "severity_text": "ERROR",
                    "body": "redelivery exhausted after 3 attempts",
                    "attributes": {},
                    "trace_id": "t2",
                    "span_id": "s2",
                    "service_name": "queue",
                }),
            },
            &harness.config,
        )
        .await
        .expect("log");
    (arriving, sentinel::ids::now_ms())
}

#[tokio::test]
async fn a_log_from_a_clock_an_hour_ahead_is_due_when_its_window_ends() {
    let harness = harness(FakeEngineTelemetry::default()).await;
    let (_, arrived) = log_stamped_off_by(&harness, 3_600_000).await;

    let window = harness.config.sources.log.join_window_ms as i64;
    let due = harness
        .store
        .due_pending_logs(arrived + window, 100)
        .await
        .expect("read");
    assert_eq!(
        due.len(),
        1,
        "only the sweep promotes a parked log, so a fast clock would hide it for as long as it is fast"
    );
}

#[tokio::test]
async fn a_log_from_a_clock_five_seconds_behind_still_waits_its_window() {
    let harness = harness(FakeEngineTelemetry::default()).await;
    let (arriving, _) = log_stamped_off_by(&harness, -5_000).await;

    let window = harness.config.sources.log.join_window_ms as i64;
    assert!(
        harness
            .store
            .due_pending_logs(arriving + window - 1, 100)
            .await
            .expect("read")
            .is_empty(),
        "a promotion queued now would run ahead of the span job the wait is for"
    );
}

#[tokio::test]
async fn a_second_occurrence_of_a_resolved_group_reopens_it_as_a_regression() {
    let (summary, tree) = cas_trace();
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary.clone());
    telemetry.trees.insert("t1".into(), tree.clone());
    // The same failure in a second trace.
    let mut later = summary;
    later.trace_id = "t9".into();
    telemetry.summaries.insert("t9".into(), later);
    let mut second_tree = tree;
    rename_spans(&mut second_tree[0]);
    telemetry.trees.insert("t9".into(), second_tree);
    let harness = harness(telemetry).await;

    harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t1".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");
    harness
        .store
        .db()
        .execute(
            "UPDATE sentinel_groups SET status = 'resolved', resolved_version = '0.23.0'",
            vec![],
        )
        .await
        .expect("resolve");

    let report = harness
        .ingest
        .handle(
            IngestJob::Trace {
                trace_id: "t9".into(),
            },
            &harness.config,
        )
        .await
        .expect("ingest");

    assert_eq!(report.events[0].status, GroupStatusV1::Regressed);
    assert_eq!(
        count(&harness.store, "SELECT COUNT(*) FROM sentinel_groups").await,
        1,
        "the same failure is the same group"
    );
}

/// Give a tree fresh span ids so it reads as a second occurrence.
fn rename_spans(node: &mut Value) {
    if let Some(span_id) = node.get("span_id").and_then(Value::as_str) {
        node["span_id"] = json!(format!("{span_id}b"));
    }
    if let Some(parent) = node.get("parent_span_id").and_then(Value::as_str) {
        node["parent_span_id"] = json!(format!("{parent}b"));
    }
    if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
        for child in children {
            rename_spans(child);
        }
    }
}

/// A trace of its own for each failure, all of one problem.
fn failing(telemetry: &mut FakeEngineTelemetry, n: usize) -> IngestJob {
    let (mut summary, tree) = cas_trace();
    summary.trace_id = format!("t{n}");
    telemetry
        .summaries
        .insert(summary.trace_id.clone(), summary);
    telemetry.trees.insert(format!("t{n}"), tree);
    IngestJob::Trace {
        trace_id: format!("t{n}"),
    }
}

async fn settle(ingest: &Ingest<TestDb, impl EngineRegistry>, trace: &str, config: &WorkerConfig) {
    let job = IngestJob::Settle {
        trace_id: trace.into(),
    };
    ingest.handle(job, config).await.expect("settle");
}

#[tokio::test]
async fn a_problem_that_fails_without_end_is_pruned_as_it_comes_in() {
    let mut telemetry = FakeEngineTelemetry::default();
    let jobs: Vec<_> = (0..120).map(|n| failing(&mut telemetry, n)).collect();
    let mut harness = harness(telemetry).await;
    harness.config.retention.evidence_per_group = 5;
    for job in jobs {
        harness.ingest.handle(job, &harness.config).await.unwrap();
    }
    let bundles = "SELECT COUNT(*) FROM sentinel_occurrences WHERE evidence IS NOT NULL";
    let kept = count(&harness.store, bundles).await;
    assert!(kept <= 30, "{kept} of 120, long before the daily pass");
    // The re-read of each trace comes seconds later.
    for n in 0..120 {
        settle(&harness.ingest, &format!("t{n}"), &harness.config).await;
    }
    assert_eq!(count(&harness.store, bundles).await, kept, "gone is gone");
    let settled = "SELECT COUNT(*) FROM sentinel_occurrences WHERE settled = 1";
    assert_eq!(count(&harness.store, settled).await, kept);
    assert_eq!(
        count(
            &harness.store,
            "SELECT occurrence_count FROM sentinel_groups"
        )
        .await,
        120
    );
}

#[tokio::test]
async fn a_full_day_keeps_counting_and_keeps_the_evidence_of_what_is_new() {
    let mut telemetry = FakeEngineTelemetry::default();
    let jobs: Vec<_> = (0..30).map(|n| failing(&mut telemetry, n)).collect();
    let (mut other, mut tree) = cas_trace();
    other.trace_id = "other".into();
    let raised = json!([
        ["exception.type", "Timeout"],
        ["exception.message", "no answer in time"],
    ]);
    tree[0]["children"][0]["children"][0]["events"][0]["attributes"] = raised;
    telemetry.summaries.insert("other".into(), other);
    telemetry.trees.insert("other".into(), tree);
    let mut harness = harness(telemetry).await;
    harness.config.retention.evidence_mb_per_day = 1;
    harness.config.retention.evidence_per_group = 1_000;
    // Somebody else's megabyte of today.
    harness
        .ingest
        .handle(jobs[0].clone(), &harness.config)
        .await
        .unwrap();
    harness
        .store
        .db()
        .execute(
            "UPDATE sentinel_occurrences SET evidence_bytes = 1048576, at_ms = ?",
            vec![json!(sentinel::ids::now_ms())],
        )
        .await
        .unwrap();
    // Counted when the store is asked again, at most a minute later.
    let ingest = Ingest::new(
        harness.store.clone(),
        harness.telemetry.clone(),
        Arc::new(Registry::new(FakeRegistry, Duration::from_secs(60))),
        Arc::new(FakeCheckouts),
        harness.counters.clone(),
        harness.ring.clone(),
    );
    for job in &jobs[1..] {
        let report = ingest.handle(job.clone(), &harness.config).await.unwrap();
        assert_eq!(report.follow_up, [], "nothing is there to read again");
    }
    for n in 1..30 {
        settle(&ingest, &format!("t{n}"), &harness.config).await;
    }
    let bundles = "SELECT COUNT(*) FROM sentinel_occurrences WHERE evidence IS NOT NULL";
    assert_eq!(count(&harness.store, bundles).await, 1);
    assert_eq!(harness.counters.ingest_snapshot(0).evidence_left_out, 29);
    assert_eq!(
        count(
            &harness.store,
            "SELECT occurrence_count FROM sentinel_groups"
        )
        .await,
        30
    );
    ingest
        .handle(
            IngestJob::Trace {
                trace_id: "other".into(),
            },
            &harness.config,
        )
        .await
        .unwrap();
    assert_eq!(
        count(&harness.store, bundles).await,
        2,
        "a new one is worth it"
    );
}

/// The first evidence of a problem nobody has seen is kept in any case, and
/// takes room from the day like the rest.
#[tokio::test]
async fn the_first_evidence_of_new_problems_counts_for_the_day() {
    let mut telemetry = FakeEngineTelemetry::default();
    let jobs: Vec<_> = ["one", "two", "one again"]
        .into_iter()
        .map(|trace| {
            let (mut summary, mut tree) = cas_trace();
            summary.trace_id = trace.into();
            let kind = trace.trim_end_matches(" again");
            tree[0]["children"][0]["children"][0]["events"][0]["attributes"] = json!([
                ["exception.type", format!("Failure {kind}")],
                ["exception.message", kind],
            ]);
            let logs = (0..200).map(|n| {
                json!({
                    "timestamp_unix_nano": NOW_NANOS + n,
                    "severity_text": "WARN",
                    "body": "x".repeat(4_000),
                    "attributes": {},
                    "trace_id": trace,
                    "span_id": "leaf",
                    "service_name": "harness",
                })
            });
            telemetry.logs.insert(trace.into(), logs.collect());
            telemetry.summaries.insert(trace.into(), summary);
            telemetry.trees.insert(trace.into(), tree);
            IngestJob::Trace {
                trace_id: trace.into(),
            }
        })
        .collect();
    let mut harness = harness(telemetry).await;
    harness.config.retention.evidence_mb_per_day = 1;
    for job in &jobs[..2] {
        harness
            .ingest
            .handle(job.clone(), &harness.config)
            .await
            .unwrap();
        let now = vec![json!(sentinel::ids::now_ms())];
        let today = "UPDATE sentinel_occurrences SET at_ms = ?";
        harness.store.db().execute(today, now).await.unwrap();
    }
    let groups = "SELECT COUNT(*) FROM sentinel_groups";
    assert_eq!(count(&harness.store, groups).await, 2);
    let bytes = "SELECT CAST(SUM(evidence_bytes) AS BIGINT) FROM sentinel_occurrences";
    assert!(count(&harness.store, bytes).await > 1024 * 1024);
    let last = harness.ingest.handle(jobs[2].clone(), &harness.config);
    last.await.unwrap();
    assert_eq!(count(&harness.store, groups).await, 2);
    assert_eq!(harness.counters.ingest_snapshot(0).evidence_left_out, 1);
}

/// The queue's step: nothing before the store is claimed, nothing beside the
/// pass over the stored groups, and then with the settings of that moment.
#[tokio::test]
async fn a_job_waits_for_the_stored_groups_and_takes_the_settings_of_then() {
    let mut telemetry = FakeEngineTelemetry::default();
    let [job, again] = [0, 1].map(|n| failing(&mut telemetry, n));
    let harness = harness(telemetry).await;
    let config: sentinel::ConfigCell =
        Arc::new(tokio::sync::RwLock::new(Arc::new(harness.config.clone())));
    let refused = harness.ingest.take(job.clone(), &config).await;
    assert!(
        matches!(refused, Err(SentinelError::NotReady(_))),
        "{refused:?}"
    );
    assert_eq!(harness.counters.ingest_snapshot(0).dropped_not_ready, 1);

    harness.counters.mark_ready();
    let groups = "SELECT COUNT(*) FROM sentinel_groups";
    let mut taken = std::pin::pin!(harness.ingest.take(job, &config));
    let early = tokio::time::timeout(Duration::from_millis(100), &mut taken).await;
    assert!(early.is_err(), "it waits");
    assert_eq!(count(&harness.store, groups).await, 0);

    let mut without = harness.config.clone();
    without.ignore_services = vec!["state".into()];
    *config.write().await = Arc::new(without);
    harness.counters.let_jobs_go();
    let report = tokio::time::timeout(Duration::from_secs(10), taken).await;
    assert_eq!(report.expect("it goes on").unwrap().recorded, 0);
    assert_eq!(count(&harness.store, groups).await, 0, "as set by now");

    *config.write().await = Arc::new(harness.config.clone());
    let report = harness.ingest.take(again, &config).await.unwrap();
    assert_eq!(report.recorded, 1, "with nothing to wait for");
}

/// What a re-read adds to the evidence is the day's too.
#[tokio::test]
async fn evidence_that_grows_takes_room_from_the_day() {
    let mut telemetry = FakeEngineTelemetry::default();
    let jobs = [0, 1, 2].map(|n| failing(&mut telemetry, n));
    let said = "x".repeat(4_000);
    for trace in ["t0", "t1"] {
        let logs = (0..200).map(|n| {
            json!({
                "timestamp_unix_nano": NOW_NANOS + n,
                "severity_text": "WARN",
                "body": said,
                "attributes": {},
                "trace_id": trace,
                "span_id": "leaf",
                "service_name": "harness",
            })
        });
        telemetry.logs.insert(trace.into(), logs.collect());
    }
    let mut harness = harness(telemetry).await;
    harness.config.retention.evidence_mb_per_day = 1;
    let mut small = harness.config.clone();
    small.evidence.max_bytes = 16 * 1024;
    for job in &jobs[..2] {
        harness.ingest.handle(job.clone(), &small).await.unwrap();
    }
    let today = "UPDATE sentinel_occurrences SET at_ms = ?";
    let now = vec![json!(sentinel::ids::now_ms())];
    harness.store.db().execute(today, now).await.unwrap();

    for trace in ["t0", "t1"] {
        settle(&harness.ingest, trace, &harness.config).await;
    }
    let bytes = "SELECT CAST(SUM(evidence_bytes) AS BIGINT) FROM sentinel_occurrences";
    assert!(count(&harness.store, bytes).await > 1024 * 1024);
    let last = harness.ingest.handle(jobs[2].clone(), &harness.config);
    assert_eq!(last.await.unwrap().follow_up, []);
    assert_eq!(harness.counters.ingest_snapshot(0).evidence_left_out, 1);
}

/// Two failures of one trace: the re-read is of the one whose evidence it is.
#[tokio::test]
async fn a_re_read_stays_with_its_own_failure() {
    let (summary, mut tree) = cas_trace();
    let mut other = tree[0]["children"][0]["children"][0].clone();
    other["span_id"] = json!("later");
    other["events"][0]["timestamp_unix_nano"] = json!(NOW_NANOS + 1_000_000_000);
    other["events"][0]["attributes"] = json!([
        ["exception.type", "Timeout"],
        ["exception.message", "no answer in time"],
    ]);
    tree[0]["children"][0]["children"]
        .as_array_mut()
        .unwrap()
        .push(other);
    let mut telemetry = FakeEngineTelemetry::default();
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;
    let job = IngestJob::Trace {
        trace_id: "t1".into(),
    };
    harness.ingest.handle(job, &harness.config).await.unwrap();
    settle(&harness.ingest, "t1", &harness.config).await;

    let settled = "SELECT span_id FROM sentinel_occurrences WHERE settled = 1";
    assert_eq!(one(&harness.store, settled).await, json!("later"));
    let evidence = "SELECT evidence FROM sentinel_occurrences WHERE settled = 1";
    let evidence = one(&harness.store, evidence).await;
    let evidence: Value = serde_json::from_str(evidence.as_str().unwrap()).unwrap();
    assert_eq!(evidence["origin_span_id"], "later");

    // One of them has none any more: the other is what is left to read again.
    let pruned = "UPDATE sentinel_occurrences SET evidence = NULL, settled = 0 WHERE settled = 1";
    harness.store.db().execute(pruned, vec![]).await.unwrap();
    settle(&harness.ingest, "t1", &harness.config).await;
    assert_eq!(one(&harness.store, settled).await, json!("leaf"));
}

/// Of a trace too big to read whole the engine hands over its first errors.
#[tokio::test]
async fn what_a_big_trace_leaves_out_is_counted_once_and_its_evidence_kept_once() {
    let mut telemetry = FakeEngineTelemetry::default();
    let (mut summary, mut tree) = cas_trace();
    let leaf = tree[0]["children"][0]["children"][0].clone();
    let leaves: Vec<Value> = (0..200)
        .map(|n| {
            let mut one = leaf.clone();
            one["span_id"] = json!(format!("leaf{n}"));
            one["end_time_unix_nano"] = json!(NOW_NANOS + n * 1_000_000);
            one
        })
        .collect();
    tree[0]["children"][0]["children"] = json!(leaves);
    summary.span_count = 6_010;
    summary.error_count = 6_002;
    telemetry.summaries.insert("t1".into(), summary);
    telemetry.trees.insert("t1".into(), tree);
    let harness = harness(telemetry).await;
    // A trace ticks each time it grows, and is read again.
    for _ in 0..3 {
        harness
            .ingest
            .handle(
                IngestJob::Trace {
                    trace_id: "t1".into(),
                },
                &harness.config,
            )
            .await
            .unwrap();
    }
    let seen = harness.counters.ingest_snapshot(0);
    assert_eq!((seen.cut_from_traces, seen.lost_total), (5_800, 5_800));
    assert!(seen.lost_since_ms.is_some());
    assert_eq!(
        count(
            &harness.store,
            "SELECT occurrence_count FROM sentinel_groups"
        )
        .await,
        200
    );
    let bundles = "SELECT COUNT(*) FROM sentinel_occurrences WHERE evidence IS NOT NULL";
    assert_eq!(count(&harness.store, bundles).await, 1);
    assert_eq!(
        one(
            &harness.store,
            "SELECT span_id FROM sentinel_occurrences WHERE evidence IS NOT NULL"
        )
        .await,
        json!("leaf199"),
        "the last one, which the page shows"
    );

    // What was left out stays left out when it is read again.
    let evidence = "SELECT evidence FROM sentinel_occurrences WHERE evidence IS NOT NULL";
    let mut said = Vec::new();
    for settled in [false, true] {
        let kept = one(&harness.store, evidence).await;
        let kept: Value = serde_json::from_str(kept.as_str().unwrap()).unwrap();
        assert_eq!(kept["settled"], json!(settled));
        let left = kept["truncated"]["spans"].as_u64().unwrap();
        // Each span is kept, or counted as left out.
        assert_eq!(kept["spans"].as_array().unwrap().len() as u64 + left, 6_010);
        said.push(left);
        settle(&harness.ingest, "t1", &harness.config).await;
    }
    assert_eq!(said[0], said[1]);
}

/// Two spans that name each other as parent, and what failed under them: read,
/// kept, read again, and over.
#[test]
fn a_trace_whose_spans_form_a_loop_is_recorded_once_and_done_with() {
    let (done, over) = std::sync::mpsc::channel();
    // On a thread of its own: a walk without an end fails the test before it
    // fills the memory.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let kept = |ignored: Vec<String>| async {
            let part = |id: &str, name: &str, parent: &str| {
                with_parent(span(id, name, "state", "error", json!([])), parent)
            };
            let mut telemetry = FakeEngineTelemetry::default();
            let summary = summary("t1", "harness", "harness::send", &[]);
            telemetry.summaries.insert("t1".into(), summary);
            let spans = vec![
                part("a", "call a", "b"),
                part("b", "call b", "a"),
                part("leaf", "execute state::compare-and-set", "a"),
            ];
            telemetry.trees.insert("t1".into(), spans);
            let mut harness = harness(telemetry).await;
            harness.config.ignore_services = ignored;
            let job = IngestJob::Trace {
                trace_id: "t1".into(),
            };
            harness.ingest.handle(job, &harness.config).await.unwrap();
            settle(&harness.ingest, "t1", &harness.config).await;
            let all = "SELECT COUNT(*) FROM sentinel_occurrences";
            let settled = "SELECT COUNT(*) FROM sentinel_occurrences WHERE settled = 1";
            let kept = count(&harness.store, all).await;
            assert_eq!(count(&harness.store, settled).await, kept);
            kept
        };
        let kept = runtime.block_on(async {
            // With its worker ignored, the way up looks for a caller to blame.
            (kept(vec![]).await, kept(vec!["state".into()]).await)
        });
        done.send(kept)
    });
    let kept = over.recv_timeout(Duration::from_secs(10));
    assert_eq!(kept.expect("the trace is done with"), (1, 0));
}

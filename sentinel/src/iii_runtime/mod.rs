//! The engine-facing side: the same traits the pipeline is written against,
//! implemented over real iii calls.
//!
//! Every outbound call this worker makes is tagged `iii.tag.hidden` so its
//! own plumbing does not clutter the trace views it exists to serve, and
//! every one of them remembers its trace id in the phantom ring — the calls
//! *are* the traces that would otherwise tick `observability::on-span`, the
//! source that feeds this worker.

pub mod harness;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use iii_helpers::observability::{current_trace_id, run_with_baggage};
use iii_sdk::{CallAction, CallRequest, IIIClient};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

use crate::asker::{self, Gate, Verdict};
use crate::handover::{JobQueue, QueueDepth};
use crate::ingest::{CheckoutVersions, IngestJob, Telemetry, TraceSummary, ring::PhantomRing};
use crate::registry::{EngineRegistry, FunctionEntry, WorkerEntry};
use crate::service::TraceAvailability;
use crate::store::{self, Db, NamedRow, Statement, StepResult};
use crate::triage::{self, Judge};
use crate::{SentinelError, WorkerConfig};

/// The tag that keeps this worker's own calls out of the trace views.
const HIDDEN_TAG: (&str, &str) = ("iii.tag.hidden", "sentinel store");
const CALL_TIMEOUT_MS: u64 = 15_000;
const QUEUE_NAME: &str = "sentinel-ingest";
/// Logs at WARN and above ride along with a trace's evidence.
const LOG_SEVERITY_MIN: i32 = 13;
const LOG_LIMIT: usize = 200;
/// Waits before retrying a call the engine answered busy: 1, 2 then 4 s.
const BUSY_RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(1);
const BUSY_RETRY_LAST: std::time::Duration = std::time::Duration::from_secs(4);

/// The engine's answer when every trace-query slot stayed taken.
fn is_busy(error: &SentinelError) -> bool {
    error.to_string().contains("observability_busy")
}

/// Shared call machinery.
#[derive(Clone)]
pub struct Runtime {
    iii: Arc<IIIClient>,
    ring: Arc<PhantomRing>,
}

impl Runtime {
    pub fn new(iii: Arc<IIIClient>, ring: Arc<PhantomRing>) -> Self {
        Self { iii, ring }
    }

    /// Call a function with this worker's own traffic marked hidden, and the
    /// resulting trace remembered so its tick is dropped rather than ingested.
    async fn call(&self, function_id: &str, payload: Value) -> Result<Value, SentinelError> {
        self.call_within(function_id, payload, CALL_TIMEOUT_MS)
            .await
    }

    /// Whether a function is registered. The engine writes a call to one that
    /// is not down as an error, and this worker would read its own question
    /// back as a problem; asking writes nothing.
    async fn is_there(&self, function_id: &str) -> Result<bool, SentinelError> {
        let asked = json!({ "function_id": function_id });
        match self.call("engine::functions::info", asked).await {
            Ok(_) => Ok(true),
            Err(error) if error.to_string().to_lowercase().contains("not_found") => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// [`Self::call`] of a worker that need not be there: `None` when it is
    /// not.
    async fn call_if_there(
        &self,
        function_id: &str,
        payload: Value,
    ) -> Result<Option<Value>, SentinelError> {
        if !self.is_there(function_id).await? {
            return Ok(None);
        }
        self.call(function_id, payload).await.map(Some)
    }

    /// [`Self::call`] for an ingest job's trace reads. The engine answers
    /// `observability_busy` when its trace queries are all taken; that is a
    /// wait, not a failure, so it is retried here rather than spending the
    /// queue's retries and dead-lettering the error. The tick read does not
    /// use this: its backlog already backs off.
    async fn call_patiently(
        &self,
        function_id: &str,
        payload: Value,
    ) -> Result<Value, SentinelError> {
        let mut wait = BUSY_RETRY_FIRST;
        loop {
            match self
                .call_within(function_id, payload.clone(), CALL_TIMEOUT_MS)
                .await
            {
                Err(error) if wait <= BUSY_RETRY_LAST && is_busy(&error) => {
                    tokio::time::sleep(wait).await;
                    wait *= 2;
                }
                answer => return answer,
            }
        }
    }

    async fn call_within(
        &self,
        function_id: &str,
        payload: Value,
        timeout_ms: u64,
    ) -> Result<Value, SentinelError> {
        let iii = self.iii.clone();
        let ring = self.ring.clone();
        let function = function_id.to_string();
        run_with_baggage(&[HIDDEN_TAG], async move {
            if let Some(trace_id) = current_trace_id() {
                ring.remember(&trace_id);
            }
            iii.call(CallRequest {
                function_id: function.clone(),
                payload,
                action: None,
                timeout_ms: Some(timeout_ms),
            })
            .await
            .map_err(|error| SentinelError::dependency(format!("{function}: {error}")))
        })
        .await
    }
}

/// `judge::evaluate`, through the hub: the provider is the hub's choice unless
/// `triage.provider` names one.
pub struct IiiJudge {
    runtime: Runtime,
}

impl IiiJudge {
    pub fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Judge for IiiJudge {
    async fn evaluate(&self, request: Value) -> Result<Value, SentinelError> {
        self.runtime
            .call_within(triage::JUDGE_FUNCTION_ID, request, triage::JUDGE_WAIT_MS)
            .await
    }
}

/// `database::*`.
pub struct IiiDb {
    runtime: Runtime,
    database: String,
    /// Whether the connection is Postgres, asked once: the name cannot point
    /// elsewhere without a restart.
    postgres: OnceCell<bool>,
}

impl IiiDb {
    pub fn new(runtime: Runtime, database: impl Into<String>) -> Self {
        Self {
            runtime,
            database: database.into(),
            postgres: OnceCell::new(),
        }
    }

    async fn is_postgres(&self) -> Result<bool, SentinelError> {
        self.postgres
            .get_or_try_init(|| async {
                let reply = self
                    .runtime
                    .call("database::listDatabases", json!({}))
                    .await?;
                let driver = reply["databases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|entry| entry["name"] == self.database.as_str())
                    .and_then(|entry| entry["driver"].as_str());
                // An error is not kept: the connection may be added later.
                match driver {
                    Some("sqlite") => Ok(false),
                    Some("postgres") => Ok(true),
                    Some(other) => Err(SentinelError::dependency(format!(
                        "database {} is {other}; sentinel runs on sqlite or postgres",
                        self.database
                    ))),
                    None => Err(SentinelError::dependency(format!(
                        "database {} is not configured in the database worker",
                        self.database
                    ))),
                }
            })
            .await
            .copied()
    }

    /// The statement as this connection's driver reads it.
    async fn dialect<'a>(&self, sql: &'a str) -> Result<Cow<'a, str>, SentinelError> {
        Ok(if self.is_postgres().await? {
            Cow::Owned(store::numbered_placeholders(sql))
        } else {
            Cow::Borrowed(sql)
        })
    }
}

#[async_trait]
impl Db for IiiDb {
    async fn is_sqlite(&self) -> Result<bool, SentinelError> {
        Ok(!self.is_postgres().await?)
    }

    async fn query(&self, sql: &str, params: Vec<Value>) -> Result<Vec<NamedRow>, SentinelError> {
        let sql = self.dialect(sql).await?;
        let response = self
            .runtime
            .call(
                "database::query",
                json!({ "db": self.database, "sql": sql, "params": params }),
            )
            .await?;
        Ok(response
            .get("rows")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.as_object().cloned())
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn execute(&self, sql: &str, params: Vec<Value>) -> Result<u64, SentinelError> {
        let sql = self.dialect(sql).await?;
        let response = self
            .runtime
            .call(
                "database::execute",
                json!({ "db": self.database, "sql": sql, "params": params }),
            )
            .await?;
        Ok(response
            .get("affected_rows")
            .and_then(Value::as_u64)
            .unwrap_or(0))
    }

    async fn transaction(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<StepResult>, SentinelError> {
        let mut steps = Vec::with_capacity(statements.len());
        for statement in statements {
            let sql = self.dialect(&statement.sql).await?;
            steps.push(json!({ "sql": sql, "params": statement.params }));
        }
        let payload = json!({ "db": self.database, "statements": steps });
        let response = self.runtime.call("database::transaction", payload).await?;
        // A rolled-back transaction answers with `committed: false` rather
        // than an error, and names the step that failed.
        if response.get("committed").and_then(Value::as_bool) != Some(true) {
            let failed = response
                .get("failed_index")
                .and_then(Value::as_u64)
                .map(|index| format!(" at statement {index}"))
                .unwrap_or_default();
            let detail = response
                .get("error")
                .map(|error| error.to_string())
                .unwrap_or_else(|| "no detail".into());
            return Err(SentinelError::dependency(format!(
                "transaction rolled back{failed}: {detail}"
            )));
        }
        Ok(response
            .get("results")
            .and_then(Value::as_array)
            .map(|steps| {
                steps
                    .iter()
                    .map(|step| StepResult {
                        affected_rows: step
                            .get("affected_rows")
                            .and_then(Value::as_u64)
                            .unwrap_or(0),
                        rows: step
                            .get("rows")
                            .and_then(Value::as_array)
                            .map(|rows| {
                                rows.iter()
                                    .map(|row| {
                                        row.as_array().cloned().unwrap_or_else(|| vec![row.clone()])
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
}

/// `engine::traces::*` and `engine::logs::list`.
pub struct IiiTelemetry {
    runtime: Runtime,
}

impl IiiTelemetry {
    pub fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }
}

fn summaries_of(response: &Value) -> Vec<TraceSummary> {
    response
        .get("traces")
        .and_then(Value::as_array)
        .map(|traces| traces.iter().map(summary_of).collect())
        .unwrap_or_default()
}

#[async_trait]
impl Telemetry for IiiTelemetry {
    async fn traces(&self, trace_ids: &[String]) -> Result<Vec<TraceSummary>, SentinelError> {
        let response = self
            .runtime
            .call(
                "engine::traces::list",
                json!({ "trace_ids": trace_ids, "limit": trace_ids.len().max(1) }),
            )
            .await?;
        Ok(summaries_of(&response))
    }

    async fn traces_patiently(
        &self,
        trace_ids: &[String],
    ) -> Result<Vec<TraceSummary>, SentinelError> {
        let response = self
            .runtime
            .call_patiently(
                "engine::traces::list",
                json!({ "trace_ids": trace_ids, "limit": trace_ids.len().max(1) }),
            )
            .await?;
        Ok(summaries_of(&response))
    }

    async fn tree(&self, trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        bounded_tree(&self.runtime, trace_id).await
    }

    async fn logs(&self, trace_id: &str) -> Result<Vec<Value>, SentinelError> {
        let response = self
            .runtime
            .call(
                "engine::logs::list",
                json!({
                    "trace_id": trace_id,
                    "severity_min": LOG_SEVERITY_MIN,
                    "limit": LOG_LIMIT,
                }),
            )
            .await?;
        Ok(response
            .get("logs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }
}

#[async_trait]
impl TraceAvailability for IiiTelemetry {
    async fn trace_exists(&self, trace_id: &str) -> bool {
        self.traces(&[trace_id.to_string()])
            .await
            .map(|traces| !traces.is_empty())
            .unwrap_or(false)
    }
}

/// Spans a trace may have and still be read whole, as one `traces::tree`.
///
/// The SDK refuses a frame over 16 MiB and drops the connection with it —
/// every call in flight fails, the console loses the page, and the ingest job
/// that asked is redelivered to ask again. A long harness turn carries each
/// prompt and reply as a payload event: 2 428 spans came to 80 MiB.
const TREE_SPANS_MAX: u64 = 300;
/// Error spans read per page, and in all, from a trace too big for its tree.
const ERROR_SPANS_PAGE: usize = 25;
const ERROR_SPANS_MAX: usize = 200;

/// A trace's tree, or — past [`TREE_SPANS_MAX`] — its error spans only,
/// read a page at a time and nested by their own parent links. The error
/// spans are what grouping and evidence need: the failure, and the chain it
/// propagated up.
pub(crate) async fn bounded_tree(
    runtime: &Runtime,
    trace_id: &str,
) -> Result<Vec<Value>, SentinelError> {
    let span_count = runtime
        .call_patiently(
            "engine::traces::list",
            json!({ "trace_ids": [trace_id], "limit": 1 }),
        )
        .await?
        .get("traces")
        .and_then(Value::as_array)
        .and_then(|traces| traces.first())
        .and_then(|trace| trace.get("span_count"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if span_count <= TREE_SPANS_MAX {
        let response = runtime
            .call_patiently("engine::traces::tree", json!({ "trace_id": trace_id }))
            .await?;
        return Ok(response
            .get("roots")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default());
    }
    let mut spans = Vec::new();
    while spans.len() < ERROR_SPANS_MAX {
        let page = runtime
            .call_patiently(
                "engine::traces::spans",
                json!({
                    "trace_id": trace_id,
                    "status": "error",
                    "search_all_spans": true,
                    "limit": ERROR_SPANS_PAGE,
                    "offset": spans.len(),
                }),
            )
            .await?
            .get("spans")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let last = page.len() < ERROR_SPANS_PAGE;
        spans.extend(page);
        if last {
            break;
        }
    }
    Ok(nest(spans))
}

/// Flat spans into the shape `traces::tree` answers with: each span under
/// its parent when the parent is among them, a root otherwise. A span whose
/// parent chain loops is kept as a root rather than lost.
fn nest(spans: Vec<Value>) -> Vec<Value> {
    use std::collections::{HashMap, HashSet};
    let id_of = |span: &Value| {
        span.get("span_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let ids: HashSet<String> = spans.iter().map(id_of).collect();
    let mut children: HashMap<String, Vec<Value>> = HashMap::new();
    let mut roots = Vec::new();
    for span in spans {
        match span.get("parent_span_id").and_then(Value::as_str) {
            Some(parent) if ids.contains(parent) && parent != id_of(&span) => {
                children.entry(parent.to_string()).or_default().push(span)
            }
            _ => roots.push(span),
        }
    }
    fn attach(mut node: Value, children: &mut HashMap<String, Vec<Value>>) -> Value {
        let id = node
            .get("span_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let kids = children.remove(&id).unwrap_or_default();
        let kids: Vec<Value> = kids.into_iter().map(|kid| attach(kid, children)).collect();
        if let Some(object) = node.as_object_mut() {
            object.insert("children".into(), Value::Array(kids));
        }
        node
    }
    let mut tree: Vec<Value> = roots
        .into_iter()
        .map(|root| attach(root, &mut children))
        .collect();
    // Whatever no root reached sat on a loop; it stays, flat.
    let rest: Vec<Value> = children.drain().flat_map(|(_, kids)| kids).collect();
    tree.extend(
        rest.into_iter()
            .map(|span| attach(span, &mut HashMap::new())),
    );
    tree
}

fn summary_of(value: &Value) -> TraceSummary {
    TraceSummary {
        trace_id: value
            .get("trace_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        status: value
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        error_count: value
            .get("error_count")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        service_name: value
            .get("service_name")
            .and_then(Value::as_str)
            .map(str::to_string),
        function_id: value
            .get("function_id")
            .and_then(Value::as_str)
            .map(str::to_string),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        span_count: value.get("span_count").and_then(Value::as_u64).unwrap_or(0),
        trace_tags: value
            .get("trace_tags")
            .and_then(Value::as_object)
            .map(|tags| {
                tags.iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// `engine::functions::list` and `engine::workers::list`.
pub struct IiiRegistry {
    runtime: Runtime,
}

impl IiiRegistry {
    pub fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl EngineRegistry for IiiRegistry {
    async fn list_functions(&self) -> Result<Vec<FunctionEntry>, SentinelError> {
        let response = self
            .runtime
            .call(
                "engine::functions::list",
                // Internal handlers own functions too, and a failure inside
                // one still belongs to its worker.
                json!({ "include_internal": true }),
            )
            .await?;
        Ok(response
            .get("functions")
            .and_then(Value::as_array)
            .map(|functions| {
                functions
                    .iter()
                    .filter_map(|entry| {
                        Some(FunctionEntry {
                            function_id: entry.get("function_id")?.as_str()?.to_string(),
                            namespace: entry
                                .get("namespace")
                                .and_then(Value::as_str)
                                .unwrap_or("default")
                                .to_string(),
                            worker_name: entry.get("worker_name")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn list_workers(&self) -> Result<Vec<WorkerEntry>, SentinelError> {
        let response = self
            .runtime
            .call("engine::workers::list", json!({}))
            .await?;
        Ok(response
            .get("workers")
            .and_then(Value::as_array)
            .map(|workers| {
                workers
                    .iter()
                    .filter_map(|entry| {
                        Some(WorkerEntry {
                            name: entry.get("name")?.as_str()?.to_string(),
                            namespace: entry
                                .get("namespace")
                                .and_then(Value::as_str)
                                .unwrap_or("default")
                                .to_string(),
                            version: word(entry, "version"),
                            runtime: word(entry, "runtime"),
                            os: word(entry, "os"),
                            connected_at_ms: entry.get("connected_at_ms").and_then(Value::as_i64),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
}

fn word(entry: &Value, key: &str) -> Option<String> {
    entry.get(key)?.as_str().map(str::to_string)
}

/// The durable ingest queue.
pub struct IngestQueue {
    runtime: Runtime,
    concurrency: u32,
}

impl IngestQueue {
    pub fn new(runtime: Runtime, concurrency: u32) -> Self {
        Self {
            runtime,
            concurrency,
        }
    }

    /// Define the queue. One attempt: how long to keep trying is the
    /// caller's call, because "the queue worker is not up yet" is a boot
    /// condition rather than an error.
    pub async fn ensure(&self) -> Result<(), SentinelError> {
        let concurrency = self.concurrency;
        let definition = json!({
            "queue": QUEUE_NAME,
            "config": {
                "type": "fifo",
                // One trace's spans and logs are handled in order, so the
                // join window is a wait rather than a race.
                "message_group_field": "trace_id",
                "concurrency": concurrency,
                "max_retries": 3,
                "backoff_ms": 1_000,
                "redeliver_on_engine_restart": true,
            },
        });
        match self.runtime.call("queue::define", definition.clone()).await {
            Ok(_) => Ok(()),
            Err(error) => {
                // An older queue worker rejects the redelivery flag; the queue
                // without it is still correct, just less durable across an
                // engine restart.
                let message = error.to_string();
                if message.contains("redeliver_on_engine_restart") {
                    let mut fallback = definition;
                    if let Some(config) = fallback.get_mut("config").and_then(Value::as_object_mut)
                    {
                        config.remove("redeliver_on_engine_restart");
                    }
                    if self.runtime.call("queue::define", fallback).await.is_ok() {
                        tracing::warn!(
                            "the queue worker does not support redelivery on engine restart"
                        );
                        return Ok(());
                    }
                }
                Err(SentinelError::dependency(format!(
                    "could not define the {QUEUE_NAME} queue: {message}"
                )))
            }
        }
    }
}

#[async_trait]
impl JobQueue for IngestQueue {
    async fn depth(&self) -> Result<Option<QueueDepth>, SentinelError> {
        let answer = self
            .runtime
            .call_if_there("engine::queue::topic_stats", json!({ "queue": QUEUE_NAME }))
            .await;
        match answer {
            Ok(Some(stats)) => Ok(stats["depth"].as_u64().map(|waiting| QueueDepth {
                waiting,
                failed: stats["dlq_depth"].as_u64().unwrap_or(0),
            })),
            // No queue worker, or one that does not count: defining the queue
            // again tells them apart, and changes nothing where it is.
            Ok(None) | Err(_) => {
                if !self.runtime.is_there("queue::define").await? {
                    return Err(SentinelError::dependency("no queue worker runs"));
                }
                self.ensure().await.map(|()| None)
            }
        }
    }

    /// Hand a job to the queue rather than running it inline.
    async fn enqueue(&self, job: &IngestJob) -> Result<(), SentinelError> {
        let payload = serde_json::to_value(job)
            .map_err(|error| SentinelError::dependency(error.to_string()))?;
        let iii = self.runtime.iii.clone();
        let ring = self.runtime.ring.clone();
        run_with_baggage(&[HIDDEN_TAG], async move {
            if let Some(trace_id) = current_trace_id() {
                ring.remember(&trace_id);
            }
            iii.call(CallRequest {
                function_id: crate::functions::INGEST_ID.to_string(),
                payload,
                action: Some(CallAction::Enqueue {
                    queue: QUEUE_NAME.to_string(),
                }),
                timeout_ms: Some(CALL_TIMEOUT_MS),
            })
            .await
            .map_err(|error| SentinelError::dependency(format!("enqueue: {error}")))
        })
        .await?;
        Ok(())
    }
}

/// approval-gate, asked about a call without making it.
pub struct IiiGate {
    runtime: Runtime,
}

impl IiiGate {
    pub fn new(runtime: Runtime) -> Self {
        Self { runtime }
    }
}

#[async_trait]
impl Gate for IiiGate {
    async fn verdict(
        &self,
        session_id: &str,
        function_id: &str,
        arguments: &Value,
    ) -> Result<Option<Verdict>, SentinelError> {
        let question = asker::question(session_id, function_id, arguments);
        let answer = self
            .runtime
            .call_if_there("approval::evaluate", question)
            .await?;
        answer
            .map(|answer| {
                asker::verdict_of(&answer)
                    .ok_or_else(|| SentinelError::dependency("approval::evaluate: no verdict"))
            })
            .transpose()
    }
}

/// The commit a mapped checkout is on, for workers whose self-reported
/// version is too indistinct to detect a regression.
pub struct Checkouts {
    config: crate::ConfigCell,
    /// `(path, worker)` → when it connected, and the commit its checkout was
    /// on then.
    started: Mutex<HashMap<(String, String), BTreeMap<i64, String>>>,
}

/// Starts of one worker kept: a failure is read soon after it happened.
const KEPT_STARTS: usize = 16;

impl Checkouts {
    pub fn new(config: crate::ConfigCell) -> Self {
        Self {
            config,
            started: Mutex::default(),
        }
    }

    async fn path_of(&self, worker: &str) -> Option<String> {
        let config = self.config.read().await.clone();
        Some(config.repository_for_worker(worker)?.path.clone())
    }

    fn started(&self) -> MutexGuard<'_, HashMap<(String, String), BTreeMap<i64, String>>> {
        self.started
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[async_trait]
impl CheckoutVersions for Checkouts {
    async fn version_for(&self, worker: &str) -> Option<String> {
        head_commit(&self.path_of(worker).await?).await
    }

    async fn running_version(
        &self,
        worker: &str,
        connected_ms: Option<i64>,
        at_ms: i64,
    ) -> Option<String> {
        let path = self.path_of(worker).await?;
        let key = (path.clone(), worker.to_string());
        if let Some(since) = connected_ms
            && !self
                .started()
                .get(&key)
                .is_some_and(|starts| starts.contains_key(&since))
        {
            // Without a reflog the commit of its first failure is the closest.
            let commit = match commit_at(&path, since).await {
                Some(commit) => commit,
                None => head_commit(&path).await?,
            };
            let mut started = self.started();
            let starts = started.entry(key.clone()).or_default();
            starts.insert(since, commit);
            if starts.len() > KEPT_STARTS {
                starts.pop_first();
            }
        }
        // It may have failed before the worker started again, or be gone.
        let known = self.started().get(&key).and_then(|starts| {
            let of_then = starts.range(..=at_ms).next_back();
            of_then
                .or_else(|| starts.first_key_value())
                .map(|(_, commit)| commit.clone())
        });
        match known {
            Some(commit) => Some(commit),
            None => head_commit(&path).await,
        }
    }
}

/// The commit a checkout is on. A missing or non-git path is normal — it just
/// means this worker has no version to compare against.
pub async fn head_commit(path: &str) -> Option<String> {
    commit_of(path, "HEAD").await
}

/// The commit a checkout was on at `at_ms`, from its reflog.
async fn commit_at(path: &str, at_ms: i64) -> Option<String> {
    commit_of(path, &format!("HEAD@{{{}}}", at_ms.div_euclid(1000))).await
}

/// `git rev-parse --short <revision>`, or nothing.
async fn commit_of(path: &str, revision: &str) -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("git")
            .args(["-C", path, "rev-parse", "--short", revision])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!commit.is_empty()).then(|| format!("git:{commit}"))
}

/// Where the ingest reads its settings from at the moment a job runs.
pub async fn snapshot(config: &crate::ConfigCell) -> Arc<WorkerConfig> {
    config.read().await.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_path_that_is_not_a_checkout_has_no_version_to_report() {
        assert_eq!(head_commit("/nonexistent/checkout").await, None);
    }

    #[tokio::test]
    async fn this_repository_reports_its_commit_with_a_prefix() {
        // The crate lives in a git checkout, so this is the real path.
        let commit = head_commit(env!("CARGO_MANIFEST_DIR")).await;
        assert!(
            commit
                .as_deref()
                .is_some_and(|value| value.starts_with("git:")),
            "{commit:?}"
        );
    }
}

#[cfg(test)]
pub(crate) mod nest_tests {
    use super::nest;
    use crate::adapters::trace::{SpanNode, flatten, leaf_errors, propagated_through};
    use serde_json::{Value, json};
    use std::{sync::mpsc, thread, time::Duration};

    /// What `walk` answers. One that never ends fails its test and leaves the
    /// others to run.
    pub(crate) fn ended<T: Send + 'static>(walk: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, answer) = mpsc::channel();
        thread::spawn(move || done.send(walk()));
        answer
            .recv_timeout(Duration::from_secs(10))
            .expect("the walk ends")
    }

    /// `failed` under two spans that name each other, `own` under one that
    /// names itself, and one of a pair whose other half did not fail.
    fn looped() -> Vec<Value> {
        [
            ("failed", "a", "error"),
            ("a", "b", "error"),
            ("b", "a", "error"),
            ("own", "self", "error"),
            ("self", "self", "error"),
            ("half", "well", "error"),
            ("well", "half", "ok"),
        ]
        .map(|(id, parent, status)| {
            json!({ "span_id": id, "parent_span_id": parent, "name": id, "status": status })
        })
        .into()
    }

    fn ids<'a>(spans: impl IntoIterator<Item = &'a SpanNode>) -> Vec<String> {
        spans.into_iter().map(|span| span.span_id.clone()).collect()
    }

    #[test]
    fn the_way_down_a_loop_meets_each_span_once() {
        let mut met = ended(|| ids(&flatten(&nest(looped()))));
        met.sort();
        assert_eq!(met, ["a", "b", "failed", "half", "own", "self", "well"]);
    }

    #[test]
    fn the_way_up_a_loop_meets_each_span_once() {
        let ways = ended(|| {
            let spans = flatten(&nest(looped()));
            let mut ways: Vec<_> = leaf_errors(&spans)
                .into_iter()
                .map(|leaf| (leaf.span_id.clone(), ids(propagated_through(&spans, leaf))))
                .collect();
            ways.sort();
            ways
        });
        let way = |id: &str, up: &[&str]| (id.into(), up.iter().map(|id| id.to_string()).collect());
        assert_eq!(
            ways,
            [
                way("failed", &["a", "b"]),
                way("half", &[]),
                way("own", &["self"])
            ]
        );
    }

    #[test]
    fn error_spans_nest_under_the_parents_among_them_and_loops_are_kept() {
        let spans = vec![
            json!({ "span_id": "leaf", "parent_span_id": "mid" }),
            json!({ "span_id": "mid", "parent_span_id": "root" }),
            json!({ "span_id": "root", "parent_span_id": "absent" }),
            json!({ "span_id": "a", "parent_span_id": "b" }),
            json!({ "span_id": "b", "parent_span_id": "a" }),
        ];
        let tree = nest(spans);
        let root = tree
            .iter()
            .find(|node| node["span_id"] == "root")
            .expect("the chain has its root");
        assert_eq!(root["children"][0]["span_id"], "mid");
        assert_eq!(root["children"][0]["children"][0]["span_id"], "leaf");
        let count = |id: &str| tree.iter().filter(|node| node["span_id"] == id).count();
        assert_eq!(
            count("a") + count("b"),
            2,
            "a loop is kept, not lost and not repeated"
        );
    }
}

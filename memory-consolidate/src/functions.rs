//! `memory-consolidate::*` — the manual run surface, status, and the
//! schedule bookkeeping (last run + the last 30 pass reports persisted in
//! the state worker so catch-up-on-boot survives restarts).

use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::RwLock;

use crate::config::WorkerConfig;
use crate::consolidate::{self, BankReport, ConsolidationTransport};

pub type ConfigCell = Arc<RwLock<Arc<WorkerConfig>>>;

pub const RUN_ID: &str = "memory-consolidate::run";
pub const RUN_DESC: &str = "Run one consolidation pass now (all configured banks, or one bank). Deterministic \
     near-duplicate dedup, entity-handle alias merge (a spelling variant retagged through \
     memory::update, a near spelling only once a judge confirms it), plus the optional LLM \
     tiers when enabled (reorder judge; semantic merge/supersede of new memories, each with a \
     reason; promotion of a decision written with a ticket key, rewritten without the key, which \
     moves to its entities; verify of notes against their source transcript, replacing a \
     contradicted one), applied strictly through memory::supersede, memory::update and \
     memory::correct; pinned memories are untouchable. dry_run plans without writing.";

pub const STATUS_ID: &str = "memory-consolidate::status";
pub const STATUS_DESC: &str = "Check the consolidation schedule and last pass: enabled, interval, last run, due, and \
     the reports of the last 30 passes (newest first), each with per-bank results and LLM \
     calls, tokens and cost; only the newest lists its groups, alias pairs and semantic \
     actions.";

pub const ALIAS_UNDO_ID: &str = "memory-consolidate::alias-undo";
pub const ALIAS_UNDO_DESC: &str = "Undo an entity-handle alias merge: every memory the merge retagged \
     that is live, unpinned, still carries the canonical handle and does not already carry \
     `from` gets it back through memory::update, and the pair is recorded as distinct so no pass merges it again.";

pub const TICK_ID: &str = "memory-consolidate::on-tick";
pub const TICK_DESC: &str = "Internal: schedule heartbeat (observer of cron::on-tick + boot catch-up backstop). Runs a \
     pass only when interval_hours have elapsed since the last one.";

const STATE_SCOPE: &str = "memory_consolidate";
const STATE_LAST_RUN: &str = "last_run";
const STATE_REPORTS: &str = "reports";
const REPORTS_KEPT: usize = 30;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct RunRequest {
    /// Consolidate only this bank (must be in the configured allowlist,
    /// when one is set).
    #[serde(default)]
    pub bank: Option<String>,
    /// Override the configured dry_run for this call.
    #[serde(default)]
    pub dry_run: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RunResponse {
    pub dry_run: bool,
    pub banks: Vec<BankReport>,
    /// Total supersedes applied across banks this pass.
    pub superseded: usize,
    /// The pass completed cleanly AND its last-run checkpoint persisted.
    /// False = the schedule will retry the pass next check.
    pub checkpointed: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct StatusRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    pub enabled: bool,
    pub interval_hours: u64,
    pub dry_run: bool,
    /// Milliseconds since epoch of the last completed pass; 0 = never.
    pub last_run: u64,
    /// A scheduled pass is overdue right now.
    pub due: bool,
    /// The last 30 passes, newest first: `{ ms, dry_run, banks }`. Older
    /// passes' banks leave out `groups`, `aliases` and `semantic`.
    pub reports: Vec<Value>,
}

pub struct Deps {
    pub iii: Arc<IIIClient>,
    pub config: ConfigCell,
    /// Serializes passes: the cron heartbeat and the catch-up backstop can
    /// fire close together; the gate plus a due re-check under it makes
    /// that a no-op instead of a double run.
    pub run_gate: tokio::sync::Mutex<()>,
}

impl Deps {
    pub async fn config(&self) -> Arc<WorkerConfig> {
        self.config.read().await.clone()
    }
}

/// Schedule policy, pure for testability: a pass is due when
/// `interval_hours` have elapsed since the last one, with a small slack
/// (5 min, capped at a tenth of the interval) so an hourly heartbeat that
/// lands minutes early does not postpone the pass a whole extra hour.
pub(crate) fn is_due(now_ms: u64, last_run_ms: u64, interval_hours: u64) -> bool {
    let interval_ms = interval_hours.saturating_mul(3_600_000);
    let slack_ms = 300_000u64.min(interval_ms / 10);
    now_ms.saturating_sub(last_run_ms) + slack_ms >= interval_ms
}

/// The ring with `report` in front, at most [`REPORTS_KEPT`]. Only the newest
/// keeps its banks' `groups`, `aliases` and `semantic` lists, which repeat
/// memory texts and ids, so 30 passes stay about the size of one.
pub(crate) fn with_report(ring: Option<Value>, report: Value) -> Vec<Value> {
    let mut reports = vec![report];
    if let Some(Value::Array(older)) = ring {
        reports.extend(older);
    }
    reports.truncate(REPORTS_KEPT);
    for bank in reports[1..]
        .iter_mut()
        .filter_map(|r| r.get_mut("banks").and_then(Value::as_array_mut))
        .flatten()
        .filter_map(Value::as_object_mut)
    {
        bank.remove("groups");
        bank.remove("aliases");
        bank.remove("semantic");
    }
    reports
}

/// Checkpoint policy: only a pass with zero bank errors advances
/// `last_run` — an errored pass must stay due so the schedule retries it.
pub(crate) fn should_checkpoint(reports: &[BankReport]) -> bool {
    reports.iter().all(|r| r.errors.is_empty())
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) async fn state_get<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    key: &str,
) -> Option<Value> {
    state_try_get(iii, key).await.ok().flatten()
}

/// `state_get` that tells a failed read (`Err`) from an absent value
/// (`Ok(None)`), for state whose loss must not read as "start over".
pub(crate) async fn state_try_get<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    key: &str,
) -> Result<Option<Value>, String> {
    consolidate::call(
        iii,
        "state::get",
        json!({ "scope": STATE_SCOPE, "key": key }),
    )
    .await
    .map(|v| Some(v.get("value").cloned().unwrap_or(v)).filter(|v| !v.is_null()))
    .map_err(|e| format!("state::get {key}: {e}"))
}

pub(crate) async fn state_set<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    key: &str,
    value: Value,
) -> Result<(), String> {
    consolidate::call(
        iii,
        "state::set",
        json!({ "scope": STATE_SCOPE, "key": key, "value": value }),
    )
    .await
    .map(|_| ())
    .map_err(|e| format!("state::set {key}: {e}"))
}

pub async fn last_run_ms(iii: &IIIClient) -> u64 {
    state_get(iii, STATE_LAST_RUN)
        .await
        .and_then(|v| v.get("ms").and_then(Value::as_u64))
        .unwrap_or(0)
}

/// Run one full pass and persist schedule state (the public
/// `memory-consolidate::run`). Serialized behind the run gate with the
/// scheduled tick: a manual run and a heartbeat pass must never
/// interleave their writes.
pub async fn run(deps: &Deps, req: RunRequest) -> Result<RunResponse, Error> {
    run_with_transport(deps, req, deps.iii.as_ref()).await
}

/// The public handler body with its existing IO boundary supplied by the
/// caller. It shares the production gate, planning, validation and writes;
/// it does not introduce a second consolidation implementation.
pub async fn run_with_transport<T: ConsolidationTransport + ?Sized>(
    deps: &Deps,
    req: RunRequest,
    transport: &T,
) -> Result<RunResponse, Error> {
    let _gate = deps.run_gate.lock().await;
    run_locked(deps, req, transport).await
}

/// Pass body; caller MUST hold the run gate (tokio mutexes are not
/// reentrant, so gate-holding paths call this directly).
async fn run_locked<T: ConsolidationTransport + ?Sized>(
    deps: &Deps,
    req: RunRequest,
    transport: &T,
) -> Result<RunResponse, Error> {
    let cfg = deps.config().await;
    let dry_run = req.dry_run.unwrap_or(cfg.dry_run);
    let banks = match &req.bank {
        Some(bank) => {
            if !cfg.banks.is_empty() && !cfg.banks.iter().any(|b| b == bank) {
                return Err(Error::Handler(format!(
                    "bank `{bank}` is outside the configured allowlist"
                )));
            }
            vec![bank.clone()]
        }
        None => consolidate::list_banks(transport, &cfg.banks)
            .await
            .map_err(Error::Handler)?,
    };

    let mut budget = cfg.max_supersedes_per_run;
    let mut llm_calls_left = cfg.max_llm_calls_per_run;
    let mut reports = Vec::new();
    for bank in &banks {
        let (mut report, mut rows) =
            consolidate::run_bank(transport, bank, dry_run, &mut budget).await;
        // Before the judge tier: a retag replaces its row, so a reorder merge
        // after it is guarded with the record as retagged.
        if cfg.alias_merge_enabled {
            let opts = crate::alias::AliasOptions {
                model: cfg.llm_model.clone(),
                max_llm_calls: llm_calls_left,
                dry_run,
            };
            crate::alias::run_alias_tier(
                transport,
                bank,
                &mut rows,
                &mut report,
                &mut budget,
                &opts,
            )
            .await;
        }
        if cfg.llm_assist_enabled && !dry_run {
            let opts = consolidate::LlmOptions {
                model: cfg.llm_model.clone(),
                promote_threshold: cfg.promote_corroboration_threshold,
                max_llm_calls: llm_calls_left,
            };
            consolidate::run_llm_tier(transport, bank, &rows, &mut report, &mut budget, &opts)
                .await;
        }
        // LAST, on its own fresh fetch: it must never see (or re-judge)
        // records the tiers above retired in this pass. A dry run returns
        // deterministic candidates only, never an inferred semantic plan.
        if dry_run && (cfg.semantic_enabled || cfg.llm_assist_enabled || cfg.verify_enabled) {
            report.notes.push(
                "dry-run: optional judge and semantic tiers unevaluated; no recall, embedding, model or rule calls".into(),
            );
        }
        if cfg.semantic_enabled && !dry_run {
            let opts = crate::semantic::SemanticOptions {
                model: cfg.llm_model.clone(),
                batch: cfg.semantic_batch,
                candidates: cfg.semantic_candidates,
                max_per_run: cfg.semantic_max_per_run,
                max_llm_calls: llm_calls_left,
            };
            crate::semantic::run_semantic_tier(transport, bank, &opts, &mut budget, &mut report)
                .await;
        }
        if cfg.promote_decisions_enabled && dry_run {
            let named = rows.iter().filter(|r| crate::promote::candidate(r)).count();
            report.notes.push(format!(
                "dry-run: promote tier unevaluated; {named} unpinned memories name a ticket key"
            ));
        }
        if cfg.promote_decisions_enabled && !dry_run {
            let opts = crate::promote::PromoteOptions {
                model: cfg.llm_model.clone(),
                max_llm_calls: llm_calls_left,
            };
            crate::promote::run_promote_tier(transport, bank, &opts, &mut budget, &mut report)
                .await;
        }
        if cfg.verify_enabled && !dry_run {
            let opts = crate::verify::VerifyOptions {
                model: cfg.llm_model.clone(),
                max_per_run: cfg.verify_max_per_run,
                max_llm_calls: llm_calls_left,
            };
            crate::verify::run_verify_tier(transport, bank, &opts, &mut budget, &mut report).await;
        }
        llm_calls_left = llm_calls_left.saturating_sub(report.llm_calls);
        reports.push(report);
    }
    let superseded = reports.iter().map(|r| r.superseded).sum();

    // The report is best-effort telemetry; the CHECKPOINT is not. Only a
    // clean pass (no bank errors) advances last_run — an errored or
    // checkpoint-failed pass stays due, so the schedule retries it
    // instead of silently waiting out a full interval. A configured dry run
    // counts: the operator chose planning mode, and its plan must show up in
    // `status`. Only an explicit `dry_run: true` call is purely
    // observational: its response IS the report.
    if req.dry_run == Some(true) {
        return Ok(RunResponse {
            dry_run,
            banks: reports,
            superseded,
            checkpointed: false,
        });
    }
    let report_json = serde_json::to_value(&reports).unwrap_or(Value::Null);
    let report = json!({ "ms": now_ms(), "dry_run": dry_run, "banks": report_json });
    // A failed read skips the write: it must never erase the older reports.
    match state_try_get(transport, STATE_REPORTS).await {
        Ok(ring) => {
            if let Err(e) =
                state_set(transport, STATE_REPORTS, json!(with_report(ring, report))).await
            {
                tracing::warn!(error = %e, "pass report write failed");
            }
        }
        Err(e) => tracing::warn!(error = %e, "pass reports unreadable; this report not kept"),
    }
    let clean = should_checkpoint(&reports);
    let checkpointed = if clean {
        match state_set(transport, STATE_LAST_RUN, json!({ "ms": now_ms() })).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = %e, "last-run checkpoint failed; pass stays due");
                false
            }
        }
    } else {
        tracing::warn!("pass finished with bank errors; not checkpointed, stays due");
        false
    };

    tracing::info!(
        banks = banks.len(),
        superseded,
        dry_run,
        checkpointed,
        "consolidation pass complete"
    );
    Ok(RunResponse {
        dry_run,
        banks: reports,
        superseded,
        checkpointed,
    })
}

/// `memory-consolidate::alias-undo`, behind the run gate: a pass and an undo
/// must never interleave their ledger writes.
pub async fn alias_undo(
    deps: &Deps,
    req: crate::alias::UndoRequest,
) -> Result<crate::alias::UndoResponse, Error> {
    alias_undo_with_transport(deps, req, deps.iii.as_ref()).await
}

pub async fn alias_undo_with_transport<T: ConsolidationTransport + ?Sized>(
    deps: &Deps,
    req: crate::alias::UndoRequest,
    transport: &T,
) -> Result<crate::alias::UndoResponse, Error> {
    let _gate = deps.run_gate.lock().await;
    crate::alias::undo(transport, req)
        .await
        .map_err(Error::Handler)
}

pub async fn status(deps: &Deps, _req: StatusRequest) -> Result<StatusResponse, Error> {
    let cfg = deps.config().await;
    let last_run = last_run_ms(&deps.iii).await;
    let due = cfg.enabled
        && now_ms().saturating_sub(last_run) >= cfg.interval_hours.saturating_mul(3_600_000);
    Ok(StatusResponse {
        enabled: cfg.enabled,
        interval_hours: cfg.interval_hours,
        dry_run: cfg.dry_run,
        last_run,
        due,
        reports: match state_get(deps.iii.as_ref(), STATE_REPORTS).await {
            Some(Value::Array(reports)) => reports,
            _ => Vec::new(),
        },
    })
}

/// The `cron::on-tick` event (all advisory; the handler re-derives
/// due-ness from persisted state). Typed so the published interface
/// carries a real schema.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TickInput {
    #[serde(default)]
    pub expression: Option<String>,
    #[serde(default)]
    pub scheduled_time: Option<String>,
    #[serde(default)]
    pub actual_time: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TickResponse {
    /// A pass actually ran (false = not due yet or disabled).
    pub ran: bool,
}

/// Heartbeat body shared by the cron observer and the backstop loop: run a
/// pass only when due, serialized behind the run gate.
pub async fn tick(deps: &Deps) -> Result<TickResponse, Error> {
    let cfg = deps.config().await;
    if !cfg.enabled {
        return Ok(TickResponse { ran: false });
    }
    let _gate = deps.run_gate.lock().await;
    let last = last_run_ms(&deps.iii).await;
    if !is_due(now_ms(), last, cfg.interval_hours) {
        return Ok(TickResponse { ran: false });
    }
    tracing::info!(
        last_run_ms = last,
        interval_hours = cfg.interval_hours,
        "scheduled consolidation pass due"
    );
    let res = run_locked(deps, RunRequest::default(), deps.iii.as_ref()).await?;
    tracing::info!(
        superseded = res.superseded,
        dry_run = res.dry_run,
        "scheduled pass complete"
    );
    Ok(TickResponse { ran: true })
}

/// One registered function's wire pin (mirrors the memory worker's
/// catalog pattern; golden-tested).
pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: schemars::schema::RootSchema,
    pub response_schema: schemars::schema::RootSchema,
}

/// Same generator settings iii-sdk uses at registration
/// (`SchemaSettings::draft07()`), so the catalog pins exactly what
/// registration emits.
fn schema_of<T: JsonSchema>() -> schemars::schema::RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req: JsonSchema, Resp: JsonSchema>(
    function_id: &'static str,
    description: &'static str,
) -> FunctionSpec {
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<RunRequest, RunResponse>(RUN_ID, RUN_DESC),
        spec::<StatusRequest, StatusResponse>(STATUS_ID, STATUS_DESC),
        spec::<crate::alias::UndoRequest, crate::alias::UndoResponse>(
            ALIAS_UNDO_ID,
            ALIAS_UNDO_DESC,
        ),
    ]
}

fn register<Req, Resp, F, Fut>(
    iii: &IIIClient,
    deps: &Arc<Deps>,
    id: &'static str,
    desc: &'static str,
    f: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Deps>, Req) -> Fut + Send + Sync + Clone + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    let deps = deps.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let deps = deps.clone();
            let f = f.clone();
            async move { f(deps, req).await }
        })
        .description(desc),
    );
}

pub fn register_all(iii: &IIIClient, deps: &Arc<Deps>) {
    register::<RunRequest, RunResponse, _, _>(iii, deps, RUN_ID, RUN_DESC, |d, r| async move {
        run(&d, r).await
    });
    register::<StatusRequest, StatusResponse, _, _>(
        iii,
        deps,
        STATUS_ID,
        STATUS_DESC,
        |d, r| async move { status(&d, r).await },
    );
    register::<crate::alias::UndoRequest, crate::alias::UndoResponse, _, _>(
        iii,
        deps,
        ALIAS_UNDO_ID,
        ALIAS_UNDO_DESC,
        |d, r| async move { alias_undo(&d, r).await },
    );
    tracing::info!("all memory-consolidate::* functions registered");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_keeps_the_last_30_reports_newest_first() {
        let stored = json!((0..30).map(|n| json!({ "n": n })).collect::<Vec<_>>());
        let ring = with_report(Some(stored), json!({ "n": "new" }));
        assert_eq!(ring.len(), 30);
        assert_eq!(ring[0], json!({ "n": "new" }));
        assert_eq!(ring[1], json!({ "n": 0 }));
        assert_eq!(ring[29], json!({ "n": 28 }), "the oldest goes");

        assert_eq!(with_report(None, json!(1)), vec![json!(1)]);
        assert_eq!(
            with_report(Some(json!({ "n": 0 })), json!(1)),
            vec![json!(1)]
        );

        // Only the newest keeps the lists that repeat memory texts.
        let pass = |n: usize| {
            json!({ "n": n, "banks": [{ "bank": "b", "superseded": 1,
                "groups": [{ "texts": ["a long memory"] }], "semantic": [{ "reason": "same" }],
                "aliases": [{ "from": "dentista", "to": "dentist", "ids": ["fp1"] }] }] })
        };
        let ring = with_report(Some(json!([pass(1)])), pass(0));
        assert_eq!(ring[0], pass(0));
        assert_eq!(
            ring[1],
            json!({ "n": 1, "banks": [{ "bank": "b", "superseded": 1 }] })
        );
    }

    #[test]
    fn never_run_is_due_on_any_realistic_clock() {
        // last_run = 0 (never): elapsed = the full epoch, always past any
        // interval. This is exactly the catch-up-on-boot path.
        assert!(is_due(1_784_000_000_000, 0, 24));
        assert!(is_due(1_784_000_000_000, 0, 1));
    }

    #[test]
    fn due_flips_at_the_interval_minus_slack() {
        let h = 3_600_000u64;
        let last = 1_000_000;
        // 24h interval, 5 min slack: due from 23h55m onward.
        assert!(!is_due(last + 23 * h + 54 * 60_000, last, 24));
        assert!(is_due(last + 23 * h + 55 * 60_000, last, 24));
        assert!(is_due(last + 24 * h, last, 24));
    }

    #[test]
    fn slack_caps_at_a_tenth_of_short_intervals() {
        let last = 0u64;
        // 1h interval: slack = min(5min, 6min) = 5min -> due at 55m.
        assert!(!is_due(54 * 60_000, last, 1));
        assert!(is_due(55 * 60_000, last, 1));
    }

    #[test]
    fn clock_regression_is_not_due_immediately() {
        // now < last_run (clock skew): saturating math keeps it quiet
        // instead of underflowing into "due".
        assert!(!is_due(1_000, 2_000_000, 24));
    }

    #[test]
    fn checkpoint_requires_every_bank_clean() {
        let clean = crate::consolidate::BankReport {
            bank: "a".into(),
            ..Default::default()
        };
        let mut dirty = crate::consolidate::BankReport {
            bank: "b".into(),
            ..Default::default()
        };
        dirty.errors.push("memory::list: timeout".into());
        assert!(should_checkpoint(std::slice::from_ref(&clean)));
        assert!(should_checkpoint(&[]));
        assert!(!should_checkpoint(&[clean, dirty]));
    }

    #[test]
    fn notes_never_block_the_checkpoint() {
        // Pins only the checkpoint POLICY: notes are telemetry, errors block.
        // Transport routing is exercised by the offline boundary tests.
        let mut noted = crate::consolidate::BankReport {
            bank: "a".into(),
            ..Default::default()
        };
        noted.notes.push("llm tier skipped: router absent".into());
        assert!(should_checkpoint(&[noted]));
    }
}

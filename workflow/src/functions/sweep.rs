//! `workflow::sweep` — the node-timeout sweep, run by a `cron::on-tick` observer.
//!
//! Scans all `AwaitingNodes` runs. For each, re-runs reconciliation (to pick up
//! any newly-completed nodes) and times out any `Running` checkpoint past its
//! `pending_at + timeout_ms` deadline (`timeout::node_limits`); one whose result
//! `workflow-result::submit` already accepted settles as done with it. A node
//! whose session has a call held by approval-gate (`approval::list-pending`,
//! read once per pass) is not timed out, and its held time extends its deadline.
//! Then re-enqueues a tick so the run can advance.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{
    error::WorkflowError,
    functions::Deps,
    reconcile, state,
    types::{NodeState, WorkflowRunRecord},
};

use super::start;

pub const SWEEP_ID: &str = "workflow::sweep";
pub const SWEEP_DESC: &str = "Internal cron sweep: reconcile AwaitingNodes runs and time out nodes past their deadline. \
     Not called directly.";

/// The `cron::on-tick` event, delivered as output. Informational only: the
/// sweep scans every run record whatever the tick says.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct SweepEvent {
    /// The expression that fired.
    #[serde(default)]
    pub expression: Option<String>,
    /// RFC 3339, UTC.
    #[serde(default)]
    pub scheduled_time: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SweepResponse {
    pub ok: bool,
    /// Number of runs touched (reconciled and/or timed out) this sweep.
    pub swept: u64,
}

/// How long a terminal run's records are retained before the sweep GCs them.
/// `workflow::status` / `workflow::node-result` return null for a run after this
/// window. ponytail: fixed 24h; lift to a WorkerConfig knob if operators ever need
/// to tune run-history retention.
pub(crate) const TERMINAL_RETENTION_MS: i64 = 24 * 60 * 60 * 1000;

pub async fn handle(deps: &Deps, _event: SweepEvent) -> Result<SweepResponse, WorkflowError> {
    let runs = state::list_runs(&deps.iii).await?;
    let active = runs.iter().filter(|r| !r.status.is_terminal()).count() as u64;
    crate::telemetry::set_active_runs(active);
    let mut swept = 0u64;

    let cfg = deps.cfg().await;
    let now = deps.now_ms();

    // One approval-hold read per pass, outside any run lock, and none with nothing running.
    let holds = if runs
        .iter()
        .any(|r| !r.status.is_terminal() && r.nodes.values().any(|c| c.state == NodeState::Running))
    {
        crate::holds::fetch(&deps.iii, cfg.dispatch_timeout_ms).await
    } else {
        None
    };

    for run in runs.iter().filter(|r| !r.status.is_terminal()) {
        // Isolate each run: one failing run must not starve the rest of the
        // cycle of timeout handling. Log and continue on error.
        match sweep_one_run(deps, &run.run_id, &cfg, holds.as_ref()).await {
            Ok(true) => swept += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(run_id = %run.run_id, error = %e, "sweep: run failed; skipping")
            }
        }
    }

    // GC terminal runs past the retention window so `list_runs` doesn't deserialize
    // unbounded history every cycle (terminal runs are otherwise never deleted). Uses
    // the snapshot taken above, so a run that finalized THIS cycle (updated_at ~= now)
    // is never reaped here. Best-effort; a failed delete is retried next sweep.
    let cutoff = now - TERMINAL_RETENTION_MS;
    for run in runs
        .iter()
        .filter(|r| r.status.is_terminal() && r.updated_at < cutoff)
    {
        match gc_run(deps, run).await {
            Ok(()) => swept += 1,
            Err(e) => {
                tracing::warn!(run_id = %run.run_id, error = %e, "sweep: GC delete failed")
            }
        }
    }

    Ok(SweepResponse { ok: true, swept })
}

/// Delete a terminal run, and its idempotency key while the key still names it.
async fn gc_run(deps: &Deps, run: &WorkflowRunRecord) -> Result<(), WorkflowError> {
    // First, so a failed ledger delete keeps the idempotency key with its run.
    if run.budget.is_some() {
        crate::budget::delete(deps, run).await?;
    }
    if let Some(key) = &run.idem_key {
        let _g = deps.locks.guard(start::IDEM_LOCK).await;
        let stored = state::get_idem(&deps.iii, key).await?;
        if state::idem_points_at(stored.as_deref(), &run.run_id) {
            state::delete_idem(&deps.iii, key).await?;
        }
    }
    state::delete_run(&deps.iii, run).await
}

/// Reconcile + timeout-sweep a single run. Returns `Ok(true)` if the run was
/// touched (reconciled and/or timed out), `Ok(false)` if it was skipped
/// (vanished / orphaned / already terminal under the lock).
async fn sweep_one_run(
    deps: &Deps,
    run_id: &str,
    cfg: &crate::config::WorkerConfig,
    holds: Option<&crate::holds::Holds>,
) -> Result<bool, WorkflowError> {
    // Acquire per-run lock to serialize against concurrent tick deliveries.
    let _g = deps.locks.guard(run_id).await;

    // Re-read after acquiring the lock — state may have changed.
    let Some(mut record) = state::get_run(&deps.iii, run_id).await? else {
        return Ok(false);
    };
    if record.status.is_terminal() {
        return Ok(false);
    }

    // Fetch the workflow definition — skip if missing (orphaned record).
    let Some(mut def) = state::get_def(&deps.iii, &record.run_id).await? else {
        return Ok(false);
    };
    deps.accepted.restore(run_id, &mut def, &mut record.input);

    // Poll running nodes for completion.
    reconcile::reconcile_run(deps, &def, &mut record).await?;

    // Timeout sweep: apply timeout_action to each Running checkpoint. Loading the
    // results still fails a Done node whose stored result went missing.
    state::load_done_results(&deps.iii, &mut record).await?;
    // Read after the confirm (and after earlier runs' confirms in this sweep), so
    // finished_at and timeouts use the time this run is settled.
    let now = deps.now_ms();
    let dispatch_timeout_ms = cfg.dispatch_timeout_ms;
    let mut timed_out_any = false;
    // Sessions to stop after the write: submitted nodes settled at their deadline, and
    // refired attempts of a paused run.
    let mut settled = Vec::new();
    let node_uids: Vec<String> = record.nodes.keys().cloned().collect();
    for uid in node_uids {
        let (timeout_ms, max_retries) = crate::timeout::node_limits(
            &def,
            &uid,
            cfg.default_pending_timeout_ms,
            cfg.max_node_retries,
        );
        let c = record.nodes.get_mut(&uid).unwrap();
        let action = crate::timeout::sweep_action(c, holds, timeout_ms, max_retries, now);
        let cp = c.clone();
        match action {
            crate::timeout::TimeoutAction::StillWaiting => {}
            crate::timeout::TimeoutAction::Refire { attempt } => {
                // State only: the next tick fires the new attempt through `decide`
                // (so abort, finalize and the cap apply) and stops the old session.
                if let Some(c) = record.nodes.get_mut(&uid) {
                    crate::timeout::mark_refire(c, attempt);
                }
                // A paused run holds the refire until resume; stop the timed-out
                // attempt now, as FailOut does, so it does not run on meanwhile.
                if record.paused {
                    settled.extend(cp.session_id.clone());
                }
                crate::telemetry::record_timeout(true);
                timed_out_any = true;
            }
            crate::timeout::TimeoutAction::FailOut => {
                // Stop the timed-out session so it doesn't keep running after fail-out.
                if let Some(sid) = cp.session_id.clone() {
                    super::harness_stop_session(deps, &sid, dispatch_timeout_ms).await;
                }
                if let Some(c) = record.nodes.get_mut(&uid) {
                    c.state = NodeState::Failed;
                    c.result_error = Some("node_timeout".to_string());
                }
                crate::telemetry::record_timeout(false);
                // FailOut is terminal for this node, but reconcile only polls
                // Running nodes — emit the node-duration here too, else timed-out
                // (the slowest) nodes would be absent from the histogram.
                let dur = cp
                    .pending_at
                    .map(|p| (now - p).max(0) as f64)
                    .unwrap_or(0.0);
                crate::telemetry::record_node_terminal(false, dur);
                timed_out_any = true;
            }
            crate::timeout::TimeoutAction::Settle => {
                // The accepted value is already in the node's result slot, so the node
                // is done with it, as when reconcile settles a submitted node whose
                // turn failed.
                if let Some(c) = record.nodes.get_mut(&uid) {
                    c.state = NodeState::Done;
                    c.result_ref = Some(crate::ids::node_result_key(&record.run_id, &uid));
                }
                let dur = cp
                    .pending_at
                    .map(|p| (now - p).max(0) as f64)
                    .unwrap_or(0.0);
                crate::telemetry::record_node_terminal(true, dur);
                settled.extend(cp.session_id.clone());
                timed_out_any = true;
            }
        }
    }

    // Keep finished_at <= updated_at; max() as a tick may have written a later updated_at since `now`.
    if super::tick::settle_ended(deps, &mut record, now).await || timed_out_any {
        record.updated_at = record.updated_at.max(now);
    }
    state::put_run(&deps.iii, &record).await?;
    // Written first: the stop cancels the turn, which would cancel a node still
    // stored as Running if this write were lost.
    for sid in &settled {
        super::harness_stop_session(deps, sid, dispatch_timeout_ms).await;
    }

    // Re-drive: enqueue the next tick so the run can advance past the
    // newly-resolved nodes.
    if let Err(e) = start::enqueue_tick(&deps.iii, &record.run_id, record.step + 1).await {
        tracing::warn!(run_id = %record.run_id, error = %e, "sweep: re-enqueue tick failed");
    }

    if timed_out_any {
        tracing::info!(
            run_id = %record.run_id,
            "sweep: timed out one or more Running nodes"
        );
    }

    Ok(true)
}

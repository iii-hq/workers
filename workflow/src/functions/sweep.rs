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

/// The shortest an ended run stays.
pub(crate) const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Each sweep reads every stored run in one reply, so past its first day an ended run
/// stays only among the newest of these, however many days are set.
const KEPT_PAST_A_DAY: usize = 200;

/// Until when an ended run stays at the latest (`keep_runs_days`). After that
/// `workflow::status` and `workflow::node-result` return null for it.
pub(crate) fn kept_until(run: &WorkflowRunRecord, days: u16) -> i64 {
    run.updated_at.saturating_add(i64::from(days) * DAY_MS)
}

/// The ended runs that go now. Pure.
fn collectable(runs: &[WorkflowRunRecord], days: u16, now: i64) -> Vec<&WorkflowRunRecord> {
    let mut old: Vec<_> = runs
        .iter()
        .filter(|run| run.status.is_terminal() && kept_until(run, 1) < now)
        .collect();
    old.sort_unstable_by(|a, b| (b.updated_at, &b.run_id).cmp(&(a.updated_at, &a.run_id)));
    let newest = old.iter().take(KEPT_PAST_A_DAY);
    let stay = newest.filter(|run| kept_until(run, days) >= now).count();
    old.split_off(stay)
}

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
    for run in collectable(&runs, cfg.keep_runs_days, now) {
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
    let Some(def) = state::get_def(&deps.iii, &record.run_id).await? else {
        return Ok(false);
    };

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 400 * DAY_MS;

    fn run(id: &str, status: &str, ended_days_ago: f64) -> WorkflowRunRecord {
        let at = NOW - (ended_days_ago * DAY_MS as f64) as i64;
        serde_json::from_value(
            json!({ "run_id": id, "step": 1, "status": status, "def_ref": id,
            "input": {}, "created_at": at, "updated_at": at }),
        )
        .unwrap()
    }

    fn gone(runs: &[WorkflowRunRecord], days: u16) -> Vec<&str> {
        let gone = collectable(runs, days, NOW);
        gone.iter().map(|run| run.run_id.as_str()).collect()
    }

    // Prevents: a result that goes before the days that are set, and a live run that goes at all.
    #[test]
    fn an_ended_run_stays_for_the_days_that_are_set() {
        let runs = [
            run("live", "awaiting_nodes", 390.0),
            run("old", "completed", 31.0),
            run("month", "failed", 29.0),
            run("yesterday", "cancelled", 1.5),
            run("today", "completed", 0.5),
        ];
        assert_eq!(gone(&runs, 1), ["yesterday", "month", "old"]);
        assert_eq!(gone(&runs, 30), ["old"]);
        assert!(gone(&runs, 365).is_empty());
    }

    // Prevents: so many runs kept that the sweep can't read them in one reply, and so never
    // deletes one again. What ended within a day stays, as `next`'s observer counts on it.
    #[test]
    fn past_a_day_only_the_newest_stay() {
        let mut runs: Vec<_> = (0..KEPT_PAST_A_DAY + 3)
            .map(|n| run(&format!("r{n:03}"), "completed", 2.0 + n as f64 / 1000.0))
            .collect();
        runs.extend((0..300).map(|n| run(&format!("t{n}"), "completed", 0.5)));
        assert_eq!(gone(&runs, 30), ["r200", "r201", "r202"]);
    }
}

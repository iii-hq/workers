//! The coarse `session::status` (`working` / `done` / `error` / `idle`) is a
//! projection of the durable turn record, never a second source of truth.
//! The loop writes the live phases itself (`working` + "preparing context",
//! "waiting for <model>", "running tools", "waiting for pending calls",
//! "queueing next step", "stopping"); everything terminal is derived here, and
//! every path that observes a terminal or missing record re-derives it: the
//! finalizers, `harness::stop`, `harness::status`, and a boot sweep.
//!
//! WHY: the two stores never reconciled. A finalizer wrote the terminal
//! record, then fired `session::set-status` once, fire-and-forget; when the
//! session-manager was down at that instant (a restart mid-turn), the
//! session stayed `working` forever and Stop fast-outed on the terminal
//! record without touching it.
//!
//! Every path here that writes from a record it READ takes the per-session
//! lock and re-reads under it. The loop writes `working` under that same
//! lock when a turn starts, so a projection spawned from a stale terminal
//! record cannot land after it and mark a live turn `done`.

use std::time::Duration;

use crate::clients::SessionClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::turn::{TurnFailure, TurnRecord, TurnStatus};

/// The `done` reason of a turn that ended on an accepted `harness::ask`: the
/// session waits on the user's answer, and the console marks it so in the
/// sidebar and the tab row.
pub const AWAITING_ANSWER_REASON: &str = "awaiting answer";

/// The session status a turn status projects to, or `None` while the turn is
/// live (the loop owns those phases). `ended_on_ask` is a completed turn whose
/// last step showed a `harness::ask` card.
pub fn projection_for(
    status: TurnStatus,
    result_error: Option<&str>,
    ended_on_ask: bool,
) -> Option<(&'static str, Option<&str>)> {
    match status {
        TurnStatus::Completed if ended_on_ask => Some(("done", Some(AWAITING_ANSWER_REASON))),
        TurnStatus::Completed => Some(("done", None)),
        TurnStatus::Cancelled => Some(("done", Some("stopped"))),
        TurnStatus::Failed => Some(("error", result_error)),
        TurnStatus::Running | TurnStatus::AwaitingFunctions => None,
    }
}

pub fn projection(record: &TurnRecord) -> Option<(&'static str, Option<&str>)> {
    // The ask step is the last step only when the turn ended on its card; a
    // turn that went on (steering, parked calls) stepped past it.
    let ended_on_ask = record.ask_step == Some(record.step);
    projection_for(record.status, record.result_error.as_deref(), ended_on_ask)
}

/// The failure a terminal turn's session status carries: only a failed turn's.
pub fn failure_for(status: TurnStatus, failure: Option<&TurnFailure>) -> Option<&TurnFailure> {
    failure.filter(|_| status == TurnStatus::Failed)
}

/// The live phase of a parked turn. Sub-agent chips classify on the word "waiting".
pub const PARKED_PHASE: &str = "waiting for pending calls";

/// Write a live phase from a record read under the session lock. A persisted
/// abort keeps its "stopping" ack until the turn ends.
pub async fn write_phase(deps: &Deps, record: &TurnRecord, reason: &str) {
    if !record.abort {
        let _ = deps
            .session()
            .await
            .set_status(&record.session_id, "working", Some(reason))
            .await;
    }
}

const WRITE_ATTEMPTS: u32 = 2;
const WRITE_RETRY_DELAY: Duration = Duration::from_millis(500);

/// Write a terminal record's projection. `session::set-status` is idempotent
/// (an unchanged status is a no-op), so one retry is safe; a write lost past
/// that is repaired by the next [`repair`] (stop, status, boot).
pub async fn project(session: &SessionClient, record: &TurnRecord) {
    let Some((status, reason)) = projection(record) else {
        return;
    };
    let failure = failure_for(record.status, record.failure.as_ref());
    write(session, &record.session_id, status, reason, failure).await;
}

async fn write(
    session: &SessionClient,
    session_id: &str,
    status: &str,
    reason: Option<&str>,
    failure: Option<&TurnFailure>,
) {
    for attempt in 1..=WRITE_ATTEMPTS {
        match session
            .set_ended_status(session_id, status, reason, failure)
            .await
        {
            Ok(()) => return,
            Err(error) if attempt < WRITE_ATTEMPTS => {
                tracing::warn!(%session_id, %error, attempt, "session status projection failed; retrying");
                tokio::time::sleep(WRITE_RETRY_DELAY).await;
            }
            Err(error) => {
                tracing::warn!(%session_id, %error, "session status projection lost; the next stop/status/boot reconcile repairs it");
            }
        }
    }
}

/// Re-derive the status of a session the store reports `working`. Returns
/// whether a write was issued: a terminal record projects itself, a missing
/// record (a state store that lost it) means no turn is known — `idle`, or a
/// lost turn for a session another harness runs — and a live record is left
/// alone, as is a session whose status another agent worker owns
/// ([`run_by_another_agent`]).
pub async fn repair(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let _guard = deps.locks.guard(session_id).await;
    repair_locked(deps, session_id).await
}

async fn repair_locked(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    let cfg = deps.cfg().await;
    let session = deps.session().await;
    match crate::state::get_turn_unhydrated(&deps.iii, session_id, cfg.session_timeout_ms).await? {
        Some(record) if record.status.is_terminal() => {
            project(&session, &record).await;
            Ok(true)
        }
        // ponytail: a live record whose queue job is gone (an enqueue wedge) is
        // left alone; a queue-aware check is the upgrade path.
        Some(_) => Ok(false),
        None => {
            // An unreadable session errors here rather than guessing.
            let stored = session.stored(session_id).await?;
            // No harness turn is expected for a session another agent worker
            // runs (a claude-code sub-agent streams its own transcript and
            // owns its own status): leave it alone, whatever harness it
            // names. Checked first: a sub-agent child stores its agent's
            // harness (`claude-code`), and the foreign repair below would end
            // the live agent as a lost turn; the iii repair would flip it to
            // `idle` while the agent keeps writing.
            if stored
                .as_ref()
                .is_some_and(|s| run_by_another_agent(&s.metadata))
            {
                return Ok(false);
            }
            if stored
                .as_ref()
                .and_then(|s| s.harness.as_deref())
                .is_some_and(|harness| harness != crate::functions::harnesses::III)
            {
                return repair_foreign(deps, &session, session_id).await;
            }
            write(&session, session_id, "idle", None, None).await;
            Ok(true)
        }
    }
}

/// A session another harness runs has no iii record; its foreign record
/// decides. A terminal one is written again (the harness died between the
/// record and the status write), a running one is the liveness check's.
async fn repair_foreign(
    deps: &Deps,
    session: &SessionClient,
    session_id: &str,
) -> Result<bool, HarnessError> {
    use crate::functions::ext_turn;
    match ext_turn::get_record(deps, session_id).await? {
        Some(record) if record.status == TurnStatus::Running => Ok(false),
        Some(record) => {
            if let Some((status, reason)) =
                projection_for(record.status, record.reason.as_deref(), false)
            {
                let failure = failure_for(record.status, record.failure.as_ref());
                write(session, session_id, status, reason, failure).await;
            }
            Ok(true)
        }
        None => {
            write(
                session,
                session_id,
                "error",
                Some(ext_turn::LOST_TURN_REASON),
                None,
            )
            .await;
            Ok(true)
        }
    }
}

/// Whether a session's status belongs to another agent worker. Agent workers
/// that run their own turns (claude-code, pi, ...) stamp `metadata.agent` on
/// the sessions they create, such as provider-claude-code's sub-agent
/// children (stored with `harness: "claude-code"`); the harness never sets it
/// on its own, and the apps' conversations carry none.
pub fn run_by_another_agent(metadata: &serde_json::Map<String, serde_json::Value>) -> bool {
    metadata
        .get("agent")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|agent| !agent.trim().is_empty())
}

/// [`repair`] guarded by the store: only a session still marked `working` is
/// touched, so a plain read never flips a finished session that has no record.
/// Status and record are read under the same lock, so a turn that starts in
/// between is seen as live and left alone.
pub async fn reconcile(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    // A compaction marks the session `working` with no live turn behind it;
    // it restores the projection itself when it ends.
    if deps.compactions.is_running(session_id) {
        return Ok(false);
    }
    let _guard = deps.locks.guard(session_id).await;
    let session = deps.session().await;
    if session.status(session_id).await?.as_deref() != Some("working") {
        return Ok(false);
    }
    repair_locked(deps, session_id).await
}

/// Background projection from a request handler that observed a terminal
/// record: the reply never waits on the session-manager; the
/// `status-changed` event carries the repair. The record is re-read under the
/// session lock and projected only if it is still the current terminal turn;
/// a turn that started since owns the status now.
pub fn spawn_project(deps: &Deps, record: TurnRecord) {
    let deps = deps.clone();
    tokio::spawn(async move {
        let _guard = deps.locks.guard(&record.session_id).await;
        let cfg = deps.cfg().await;
        let current = match crate::state::get_turn_unhydrated(
            &deps.iii,
            &record.session_id,
            cfg.session_timeout_ms,
        )
        .await
        {
            Ok(current) => current,
            Err(error) => {
                tracing::warn!(session_id = %record.session_id, %error, "session status projection skipped: turn record unreadable");
                return;
            }
        };
        // A running compaction owns the status until it restores it.
        if deps.compactions.is_running(&record.session_id) {
            return;
        }
        if let Some(current) = current
            && current.turn_id == record.turn_id
            && current.status.is_terminal()
        {
            let session = deps.session().await;
            project(&session, &current).await;
        }
    });
}

/// Background [`reconcile`] from a request handler.
pub fn spawn_reconcile(deps: &Deps, session_id: &str) {
    let deps = deps.clone();
    let session_id = session_id.to_string();
    tokio::spawn(async move {
        if let Err(error) = reconcile(&deps, &session_id).await {
            tracing::warn!(%session_id, %error, "session status reconcile failed");
        }
    });
}

const SWEEP_ATTEMPTS: u32 = 6;
const SWEEP_RETRY_DELAY: Duration = Duration::from_secs(5);

/// Boot sweep: every session the store still reports `working` is checked
/// against its record. The session-manager may come up after the harness, so
/// the listing is retried for a while, then given up with a warning.
pub async fn sweep(deps: &Deps) {
    let session = deps.session().await;
    let mut ids = None;
    for attempt in 1..=SWEEP_ATTEMPTS {
        match session.working_sessions().await {
            Ok(found) => {
                ids = Some(found);
                break;
            }
            Err(error) if attempt < SWEEP_ATTEMPTS => {
                tracing::debug!(%error, attempt, "session status sweep: session-manager not ready; retrying");
                tokio::time::sleep(SWEEP_RETRY_DELAY).await;
            }
            Err(error) => {
                tracing::warn!(%error, "session status sweep skipped: session-manager unreachable");
            }
        }
    }
    let Some(ids) = ids else {
        return;
    };
    let mut repaired = 0usize;
    for (session_id, _) in &ids {
        match repair(deps, session_id).await {
            Ok(true) => repaired += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%session_id, %error, "session status sweep: repair failed");
            }
        }
    }
    if !ids.is_empty() {
        tracing::info!(working = ids.len(), repaired, "session status sweep");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_named_agent_marks_a_session_as_run_elsewhere() {
        let of = |value: serde_json::Value| value.as_object().unwrap().clone();
        assert!(run_by_another_agent(&of(
            serde_json::json!({ "agent": "claude-code", "parent_session_id": "p" })
        )));
        assert!(!run_by_another_agent(&of(serde_json::json!({}))));
        assert!(!run_by_another_agent(&of(
            serde_json::json!({ "surface": "console", "spawned_by": "agent" })
        )));
        // The harness's own sessions carry `agent_profile`, not `agent`.
        assert!(!run_by_another_agent(&of(
            serde_json::json!({ "agent_profile": { "id": "default" } })
        )));
        assert!(!run_by_another_agent(&of(
            serde_json::json!({ "agent": "" })
        )));
        assert!(!run_by_another_agent(&of(
            serde_json::json!({ "agent": null })
        )));
    }

    #[test]
    fn terminal_statuses_project_and_live_ones_do_not() {
        assert_eq!(
            projection_for(TurnStatus::Completed, Some("ignored"), false),
            Some(("done", None))
        );
        assert_eq!(
            projection_for(TurnStatus::Cancelled, None, false),
            Some(("done", Some("stopped")))
        );
        assert_eq!(
            projection_for(TurnStatus::Failed, Some("boom"), false),
            Some(("error", Some("boom")))
        );
        assert_eq!(projection_for(TurnStatus::Running, None, false), None);
        assert_eq!(
            projection_for(TurnStatus::AwaitingFunctions, None, false),
            None
        );
    }

    // Prevents: a stopped or finished chat reading as limited.
    #[test]
    fn only_a_failed_turn_carries_its_failure() {
        let limit = TurnFailure {
            code: crate::accounts::USAGE_LIMIT_CODE.into(),
            retryable: false,
            details: None,
        };
        assert_eq!(failure_for(TurnStatus::Failed, Some(&limit)), Some(&limit));
        assert_eq!(failure_for(TurnStatus::Failed, None), None);
        for status in [
            TurnStatus::Completed,
            TurnStatus::Cancelled,
            TurnStatus::Running,
            TurnStatus::AwaitingFunctions,
        ] {
            assert_eq!(failure_for(status, Some(&limit)), None, "{status:?}");
        }
    }

    #[test]
    fn a_turn_that_ended_on_an_ask_projects_awaiting_answer() {
        let mut record = crate::types::turn::tests::record();
        record.status = TurnStatus::Completed;
        assert_eq!(projection(&record), Some(("done", None)));

        record.ask_step = Some(record.step);
        assert_eq!(
            projection(&record),
            Some(("done", Some(AWAITING_ANSWER_REASON)))
        );

        // A stop or a failure outranks the open question.
        record.status = TurnStatus::Cancelled;
        assert_eq!(projection(&record), Some(("done", Some("stopped"))));
        record.status = TurnStatus::Failed;
        assert_eq!(projection(&record), Some(("error", None)));

        // A turn that stepped past its ask (steering) ended on an answer.
        record.status = TurnStatus::Completed;
        record.step += 1;
        assert_eq!(projection(&record), Some(("done", None)));
    }
}

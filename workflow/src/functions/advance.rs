//! `workflow::advance` — tick a run at once when one of its nodes finishes.
//!
//! The target of the worker's observer on `harness::on-turn-completed`, filtered to workflow node sessions
//! by their id prefix. A finished node
//! re-ticks its run within milliseconds instead of waiting for the next cron
//! sweep. Best-effort: events are at-least-once / unordered / lost if the worker
//! is down — the cron sweep + tick reconcile remain the durable path.

use serde::{Deserialize, Serialize};

use crate::error::WorkflowError;
use crate::functions::{Deps, start};

pub const ADVANCE_ID: &str = "workflow::advance";
pub const ADVANCE_DESC: &str = "Internal: on a harness::on-turn-completed event, advance the owning run with a tick. \
     Best-effort latency optimization; the cron sweep is the durable backstop. \
     Not called directly.";

/// The `harness::on-turn-completed` event (delivered as output); only
/// `session_id` is read.
// Lenient (no `deny_unknown_fields`): turn_id/status/result/timestamp/parent are ignored.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
pub struct NodeTurnCompleted {
    #[serde(default)]
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
pub struct AdvanceResponse {
    pub advanced: bool,
}

/// Prefix of every node session id (`wf_<run_id>_<node_uid>@r<n>`).
pub const SESSION_PREFIX: &str = "wf_";

/// The observer filter already drops other sessions; this repeats the check
/// for a direct call, before any state I/O.
pub fn is_workflow_session(session_id: &str) -> bool {
    session_id.starts_with(SESSION_PREFIX)
}

pub async fn handle(deps: &Deps, ev: NodeTurnCompleted) -> Result<AdvanceResponse, WorkflowError> {
    if !is_workflow_session(&ev.session_id) {
        return Ok(AdvanceResponse { advanced: false });
    }

    let Some(run_id) = crate::state::run_id_for_session(&deps.iii, &ev.session_id).await? else {
        return Ok(AdvanceResponse { advanced: false }); // not one of ours / unindexed
    };

    let Some(record) = crate::state::get_run(&deps.iii, &run_id).await? else {
        return Ok(AdvanceResponse { advanced: false }); // run gone
    };
    if record.status.is_terminal() {
        return Ok(AdvanceResponse { advanced: false }); // already done
    }

    // A tick reconciles the just-finished node and advances the run. This
    // read is unlocked, so the step may already be stale; an observer tick skips the
    // step guard instead of being dropped by it.
    start::enqueue_observer_tick(&deps.iii, &run_id, record.step + 1).await?;
    Ok(AdvanceResponse { advanced: true })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wf_prefixed_sessions_are_workflow_sessions() {
        assert!(is_workflow_session("wf_run_abc_plan@r0"));
        assert!(is_workflow_session("wf_run_abc_read#3@r1"));
        assert!(!is_workflow_session("sess_other_worker"));
        assert!(!is_workflow_session("")); // empty/missing session id
        assert!(!is_workflow_session("workflow_run")); // not the wf_ session prefix
    }
}

#[cfg(test)]
mod envelope_tests {
    use super::*;
    use crate::observed::{Delivered, delivered_event, envelope};

    /// `workflow::advance`, the observer target, is called with the `Observed` envelope: the finished
    /// turn is its output.
    #[test]
    fn the_finished_turn_is_read_from_the_envelope() {
        let delivered: Delivered<NodeTurnCompleted> = serde_json::from_value(envelope(
            "harness::on-turn-completed",
            serde_json::json!({ "session_id": "wf_r1_n1@r1", "turn_id": "t-1" }),
        ))
        .expect("the envelope parses");
        let event = delivered_event(delivered).unwrap_or_default();
        assert_eq!(event.session_id, "wf_r1_n1@r1");
        assert!(is_workflow_session(&event.session_id));
    }
}

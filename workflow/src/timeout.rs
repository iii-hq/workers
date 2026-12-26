use crate::types::{NodeCheckpoint, NodeState, WorkflowDef};

#[derive(Debug, PartialEq)]
pub enum TimeoutAction {
    StillWaiting,
    Refire { attempt: u32 },
    FailOut,
    Settle,
}

/// A node's `(timeout_ms, retries)`: its own values, else the worker defaults.
/// A fanout item `<id>#<i>` or a loop pass `<id>#it<k>` uses its base node's. Pure.
pub fn node_limits(
    def: &WorkflowDef,
    uid: &str,
    default_timeout_ms: u64,
    default_retries: u32,
) -> (u64, u32) {
    let node = uid.split('#').next().and_then(|id| def.nodes.get(id));
    (
        node.and_then(|n| n.timeout_ms)
            .unwrap_or(default_timeout_ms),
        node.and_then(|n| n.retries).unwrap_or(default_retries),
    )
}

/// Decide what to do with a node checkpoint at sweep time. Pure.
pub fn timeout_action(
    cp: &NodeCheckpoint,
    timeout_ms: u64,
    max_retries: u32,
    now: i64,
) -> TimeoutAction {
    // A held call waits for a person: no refire (it would repeat side effects),
    // fail-out or settle while the hold lasts.
    if cp.state != NodeState::Running || cp.held_since.is_some() {
        return TimeoutAction::StillWaiting;
    }
    let pending_at = cp.pending_at.unwrap_or(now);
    // Clamp to 0 before the unsigned cast: a backward wall-clock/NTP step can make
    // `now < pending_at`, and a negative i64 cast straight to u64 wraps to ~1.8e19,
    // which reads as instantly expired. Matches the `.max(0)` clamp in reconcile/sweep.
    let expired =
        now.saturating_sub(pending_at).max(0) as u64 >= timeout_ms.saturating_add(cp.held_ms);
    if !expired {
        return TimeoutAction::StillWaiting;
    }
    // An accepted result is the node's result: never refire or fail the node over it.
    if cp.submitted {
        return TimeoutAction::Settle;
    }
    if cp.retries < max_retries {
        TimeoutAction::Refire {
            attempt: cp.retries + 1,
        }
    } else {
        TimeoutAction::FailOut
    }
}

/// Track an approval-gate hold on a Running node's attempt: `held_from` is the
/// earliest held call's `pending_at`, `None` when none is held or the holds could
/// not be read. A hold that ends adds its length to `held_ms`. Pure.
pub fn track_hold(cp: &mut NodeCheckpoint, held_from: Option<i64>, now: i64) {
    match held_from.filter(|_| cp.state == NodeState::Running) {
        // Not before the attempt's send, nor before time already credited (a hold
        // seen again after a failed read), nor after now; max/min, as clamp panics on skew.
        Some(at) => {
            let floor = cp
                .pending_at
                .unwrap_or(now)
                .max(cp.held_credited_at.unwrap_or(i64::MIN));
            cp.held_since.get_or_insert(at.max(floor).min(now));
        }
        None => {
            if let Some(since) = cp.held_since.take() {
                cp.held_ms += now.saturating_sub(since).max(0) as u64;
                cp.held_credited_at = Some(now);
            }
        }
    }
}

/// One sweep pass over a node: track the hold the pass's `approval::list-pending`
/// read shows on its session (`holds` `None`: the read failed), then decide. Pure.
pub fn sweep_action(
    cp: &mut NodeCheckpoint,
    holds: Option<&crate::holds::Holds>,
    timeout_ms: u64,
    max_retries: u32,
    now: i64,
) -> TimeoutAction {
    let held_from = holds
        .zip(cp.session_id.as_deref())
        .and_then(|(h, sid)| crate::holds::earliest(h, sid));
    track_hold(cp, held_from, now);
    timeout_action(cp, timeout_ms, max_retries, now)
}

/// Sweep refire: the node goes back to Pending with the next attempt and keeps
/// the old session id, so the next tick fires it through `decide` in a new
/// `@r<attempt>` session and stops the old one.
pub fn mark_refire(cp: &mut NodeCheckpoint, attempt: u32) {
    cp.state = NodeState::Pending;
    cp.retries = attempt;
}

/// Undo `mark_refire` when the tick finds a call of the old session held since
/// the sweep's read (`held_from`, its `pending_at`): the node stays Running on
/// that attempt and the hold is tracked as the sweep would track it. Pure.
pub fn keep_held(cp: &mut NodeCheckpoint, held_from: i64, now: i64) {
    cp.state = NodeState::Running;
    cp.retries = cp.retries.saturating_sub(1);
    track_hold(cp, Some(held_from), now);
}

/// A send the harness refused outright, or one this worker does not make
/// (`foreign::NOT_ACCEPTED`); retrying cannot help. Matched with `contains`
/// because the SDK wraps the code (`remote error (<code>): harness/…`).
pub fn is_permanent_send_error(err: &str) -> bool {
    err.contains("harness/invalid_request") || err.starts_with(crate::foreign::NOT_ACCEPTED)
}

/// Record a failed `harness::send` (or probe) on a reserved node. The node stays
/// Pending for a retry on the next tick unless the error is permanent or
/// `timeout_ms` has passed since the attempt's first failure.
pub fn apply_send_failure(cp: &mut NodeCheckpoint, err: &str, timeout_ms: u64, now: i64) {
    let first = *cp.send_failed_at.get_or_insert(now);
    cp.result_error = Some(format!("send failed: {err}"));
    let expired = now.saturating_sub(first).max(0) as u64 >= timeout_ms;
    if is_permanent_send_error(err) || expired {
        cp.state = NodeState::Failed;
    }
}

/// A node skipped after another node's transient send failure: it shares the
/// failure clock but fails out only on its own attempt, which may succeed.
pub fn defer_send(cp: &mut NodeCheckpoint, err: &str, now: i64) {
    cp.send_failed_at.get_or_insert(now);
    cp.result_error = Some(format!("send failed: {err}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{NodeCheckpoint, NodeState};

    fn running_at(pending_at: i64, retries: u32) -> NodeCheckpoint {
        NodeCheckpoint {
            state: NodeState::Running,
            session_id: Some("s".into()),
            turn_id: Some("t".into()),
            pending_at: Some(pending_at),
            retries,
            ..Default::default()
        }
    }

    #[test]
    fn not_expired_is_still_waiting() {
        // now - pending_at < timeout
        let cp = running_at(1_000, 0);
        assert!(matches!(
            timeout_action(&cp, 10_000, 1, 5_000),
            TimeoutAction::StillWaiting
        ));
    }
    #[test]
    fn expired_under_budget_refires_with_next_attempt() {
        let cp = running_at(0, 0); // expired
        assert!(matches!(
            timeout_action(&cp, 1_000, 1, 5_000),
            TimeoutAction::Refire { attempt: 1 }
        ));
    }
    #[test]
    fn expired_at_budget_fails_out() {
        let cp = running_at(0, 1); // retries already == max
        assert!(matches!(
            timeout_action(&cp, 1_000, 1, 5_000),
            TimeoutAction::FailOut
        ));
    }
    #[test]
    fn expired_submitted_node_settles() {
        // Under the retry budget (a refire today) and at it (a fail-out today).
        for retries in [0, 1] {
            let mut cp = running_at(0, retries);
            cp.submitted = true;
            assert_eq!(timeout_action(&cp, 1_000, 1, 5_000), TimeoutAction::Settle);
        }
        // Before the deadline a submitted node still waits for its turn to end.
        let mut cp = running_at(1_000, 0);
        cp.submitted = true;
        assert_eq!(
            timeout_action(&cp, 10_000, 1, 5_000),
            TimeoutAction::StillWaiting
        );
    }
    #[test]
    fn only_running_nodes_are_considered() {
        let mut cp = running_at(0, 0);
        cp.state = NodeState::Done;
        assert!(matches!(
            timeout_action(&cp, 1_000, 1, 5_000),
            TimeoutAction::StillWaiting
        ));
    }
    #[test]
    fn retries_zero_fails_out_without_refire() {
        let cp = running_at(0, 0);
        assert_eq!(timeout_action(&cp, 1_000, 0, 5_000), TimeoutAction::FailOut);
    }

    #[test]
    fn node_limits_prefers_node_over_config() {
        use crate::types::{FanoutSpec, NodeDef, OutputRef};
        let node = |timeout_ms, retries, fanout: bool| NodeDef {
            timeout_ms,
            retries,
            fanout: fanout.then(|| FanoutSpec {
                over: "node:plan.docs".into(),
                items: None,
            }),
            ..Default::default()
        };
        let def = WorkflowDef {
            version: 1,
            nodes: [
                ("plan".to_string(), node(None, None, false)),
                ("read".to_string(), node(Some(120_000), Some(0), true)),
                ("half".to_string(), node(None, Some(3), false)),
            ]
            .into(),
            output: OutputRef {
                from: "node:plan".into(),
            },
            default_functions: None,
            max_concurrency: None,
            accept: None,
        };
        assert_eq!(node_limits(&def, "plan", 30_000, 1), (30_000, 1));
        assert_eq!(node_limits(&def, "read#3", 30_000, 1), (120_000, 0));
        assert_eq!(node_limits(&def, "half", 30_000, 1), (30_000, 3));
        assert_eq!(node_limits(&def, "gone", 30_000, 1), (30_000, 1));
    }

    #[test]
    fn node_limits_for_pass_uid_use_base_node() {
        let def: WorkflowDef = serde_json::from_value(serde_json::json!({
            "nodes": {"v": {"agent": {"model": "m"}, "input": {"from": "run_input"},
                            "timeout_ms": 120_000, "retries": 0}},
            "output": {"from": "node:v"}
        }))
        .unwrap();
        assert_eq!(node_limits(&def, "v#it1", 30_000, 1), (120_000, 0));
        assert_eq!(node_limits(&def, "v#it9", 30_000, 1), (120_000, 0));
    }

    fn reserved() -> NodeCheckpoint {
        NodeCheckpoint {
            session_id: Some("wf_r_a@r0".into()),
            ..Default::default()
        }
    }

    #[test]
    fn send_failure_fails_fast_on_invalid_request() {
        let mut cp = reserved();
        let err = "call error: remote error (invocation_failed): harness/invalid_request: \
                   unknown agent profile 'no-such-profile'";
        apply_send_failure(&mut cp, err, 60_000, 1_000);
        assert_eq!(cp.state, NodeState::Failed);
        assert_eq!(
            cp.result_error.as_deref(),
            Some(&*format!("send failed: {err}"))
        );
    }

    #[test]
    fn send_failure_stays_pending_within_timeout() {
        let mut cp = reserved();
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 1_000);
        apply_send_failure(&mut cp, "iii is not connected", 60_000, 60_999);
        assert_eq!(cp.state, NodeState::Pending);
        assert_eq!(
            cp.result_error.as_deref(),
            Some("send failed: iii is not connected")
        );
    }

    #[test]
    fn send_failure_fails_after_timeout() {
        let mut cp = reserved();
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 1_000);
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 61_000);
        assert_eq!(cp.state, NodeState::Failed);
    }

    #[test]
    fn deferred_send_never_fails_out() {
        let mut cp = reserved();
        defer_send(&mut cp, "invocation timed out", 1_000);
        defer_send(&mut cp, "invocation timed out", 1_000 + 120_000);
        assert_eq!(cp.state, NodeState::Pending);
        assert_eq!(cp.send_failed_at, Some(1_000));
        assert!(cp.result_error.is_some());
        // Its own attempt then counts from the shared clock.
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 1_000 + 120_000);
        assert_eq!(cp.state, NodeState::Failed);
    }

    #[test]
    fn send_failure_keeps_first_failed_at() {
        let mut cp = reserved();
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 1_000);
        apply_send_failure(&mut cp, "invocation timed out", 60_000, 30_000);
        assert_eq!(cp.send_failed_at, Some(1_000));
    }

    #[test]
    fn held_node_past_its_deadline_waits() {
        // Under the retry budget (a refire today), at it (a fail-out) and submitted (a settle).
        for (retries, submitted) in [(0, false), (1, false), (0, true)] {
            let mut cp = running_at(0, retries);
            cp.submitted = submitted;
            track_hold(&mut cp, Some(500), 10_000);
            assert_eq!(cp.held_since, Some(500));
            assert_eq!(
                timeout_action(&cp, 1_000, 1, 10_000),
                TimeoutAction::StillWaiting
            );
        }
    }

    #[test]
    fn released_hold_extends_deadline_by_its_length() {
        let mut cp = running_at(0, 0);
        track_hold(&mut cp, Some(8_000), 12_000);
        // Still held at the next sweep: the start stays.
        track_hold(&mut cp, Some(9_000), 70_000);
        assert_eq!(cp.held_since, Some(8_000));
        track_hold(&mut cp, None, 100_000);
        assert_eq!((cp.held_since, cp.held_ms), (None, 92_000));
        assert_eq!(
            timeout_action(&cp, 10_000, 1, 101_999),
            TimeoutAction::StillWaiting
        );
        assert_eq!(
            timeout_action(&cp, 10_000, 1, 102_000),
            TimeoutAction::Refire { attempt: 1 }
        );
    }

    #[test]
    fn no_hold_reading_keeps_todays_timeout() {
        let mut cp = running_at(0, 0);
        let before = cp.clone();
        track_hold(&mut cp, None, 5_000);
        assert_eq!(cp, before);
        assert_eq!(
            timeout_action(&cp, 1_000, 1, 5_000),
            TimeoutAction::Refire { attempt: 1 }
        );
    }

    #[test]
    fn hold_start_is_clamped_and_skew_safe() {
        // A hold read from before the attempt's send counts from the send.
        let mut cp = running_at(1_000, 0);
        track_hold(&mut cp, Some(10), 5_000);
        assert_eq!(cp.held_since, Some(1_000));
        // Clock stepped back: pending_at > now must not panic, and starts at now.
        let mut cp = running_at(10_000, 0);
        track_hold(&mut cp, Some(9_000), 5_000);
        assert_eq!(cp.held_since, Some(5_000));
        track_hold(&mut cp, None, 4_000);
        assert_eq!(cp.held_ms, 0);
    }

    #[test]
    fn a_hold_seen_again_after_a_failed_read_is_not_credited_twice() {
        let mut cp = running_at(0, 0);
        track_hold(&mut cp, Some(600), 1_000);
        // The read fails at 2000: the hold ends there and 1400 ms are credited.
        track_hold(&mut cp, None, 2_000);
        assert_eq!((cp.held_ms, cp.held_credited_at), (1_400, Some(2_000)));
        // Seen again at 3000: it counts from 2000, not from its start at 600.
        track_hold(&mut cp, Some(600), 3_000);
        assert_eq!(cp.held_since, Some(2_000));
        track_hold(&mut cp, None, 4_000);
        assert_eq!(cp.held_ms, 3_400);
        assert_eq!(
            timeout_action(&cp, 1_000, 1, 4_399),
            TimeoutAction::StillWaiting
        );
        assert_eq!(
            timeout_action(&cp, 1_000, 1, 4_400),
            TimeoutAction::Refire { attempt: 1 }
        );
        // A later hold still counts from its own start.
        track_hold(&mut cp, Some(5_000), 6_000);
        assert_eq!(cp.held_since, Some(5_000));
    }

    #[test]
    fn a_refire_whose_old_session_is_held_stays_on_its_attempt() {
        // The sweep's read saw no hold, so the node timed out and was marked for refire.
        let mut cp = running_at(0, 0);
        assert_eq!(
            sweep_action(&mut cp, Some(&Default::default()), 1_000, 1, 10_000),
            TimeoutAction::Refire { attempt: 1 }
        );
        mark_refire(&mut cp, 1);
        // The tick finds a call held at 10_500: back to the old attempt, held.
        keep_held(&mut cp, 10_500, 10_600);
        assert_eq!(
            (cp.state, cp.retries, cp.held_since),
            (NodeState::Running, 0, Some(10_500))
        );
        assert_eq!(cp.session_id.as_deref(), Some("s"));
        // The next sweep sees the hold: it waits; once released, the deadline moved.
        let held = crate::holds::index(&[serde_json::json!({
            "session_id": "s", "function_call_id": "c", "function_id": "f", "pending_at": 10_500
        })]);
        assert_eq!(
            sweep_action(&mut cp, Some(&held), 1_000, 1, 70_000),
            TimeoutAction::StillWaiting
        );
        assert_eq!(cp.held_since, Some(10_500));
    }

    #[test]
    fn hold_on_a_node_not_running_is_ignored() {
        let mut cp = running_at(0, 0);
        cp.state = NodeState::Pending;
        track_hold(&mut cp, Some(500), 10_000);
        assert_eq!((cp.held_since, cp.held_ms), (None, 0));
    }

    #[test]
    fn backward_clock_is_not_instantly_expired() {
        // now < pending_at (clock stepped back): must NOT read as expired.
        let cp = running_at(10_000, 0);
        assert!(matches!(
            timeout_action(&cp, 1_000, 1, 5_000), // now=5_000 < pending_at=10_000
            TimeoutAction::StillWaiting
        ));
    }
}

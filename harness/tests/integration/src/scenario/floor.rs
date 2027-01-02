//! Runner-owned post-conditions shared by every scenario.

use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::Value;

use crate::evidence_data::RunEvidence;
use crate::probe::LIFECYCLE_FUNCTION_ID;
use crate::scenarios::VerifyFn;
use crate::types::trace::strip_engine_fields;

const TURN_ENQUEUE_TRACE_NAME: &str = "enqueue harness::turn → harness-turn";
const QUEUE_ENQUEUE_EXECUTE_TRACE_NAME: &str = "execute engine::queue::enqueue";

/// Scenario-declared shape of a passing run.
pub struct FloorExpectations<'a> {
    /// Each completion's lifecycle status, in trace order — parked
    /// (non-terminal) completions first, terminal turns after.
    pub turn_statuses: &'a [String],
    /// How many of the TRAILING statuses are terminal turns. A parked
    /// completion (a turn that ended while its session was observing, or whose finalize
    /// reseeded the session) carries
    /// `terminal: false` in its lifecycle payload, and the floor demands the
    /// flag match the position — a run must not pass with its park missing,
    /// nor with a turn parked that was declared terminal.
    pub terminal_turns: usize,
    /// Distinct trace trees (one per externally initiated send).
    pub traces: usize,
    /// The session's final status, when no turn in the traces reached it.
    pub final_status: Option<&'a str>,
    /// A spawned child is scripted to fail, so another session's error spans
    /// in the run's traces are accepted; strict by default.
    pub child_errors_expected: bool,
}

impl FloorExpectations<'_> {
    fn turns(&self) -> usize {
        self.turn_statuses.len()
    }

    fn parked(&self) -> usize {
        self.turn_statuses.len() - self.terminal_turns
    }

    fn declares_failure(&self) -> bool {
        self.turn_statuses.iter().any(|status| status == "failed")
    }
}

/// First violated floor post-condition for a single-completed-turn run.
pub fn floor_failure(run: &RunEvidence) -> Option<String> {
    let statuses = ["completed".to_string()];
    floor_failure_for(
        run,
        &FloorExpectations {
            turn_statuses: &statuses,
            terminal_turns: 1,
            traces: 1,
            final_status: None,
            child_errors_expected: false,
        },
    )
}

pub fn floor_failure_for(run: &RunEvidence, expected: &FloorExpectations) -> Option<String> {
    terminal_failure(run, expected)
        .or_else(|| trace_failure(run, expected))
        .or_else(|| lifecycle_failure(run, expected))
        .or_else(|| generations_failure(run))
        .or_else(|| send_flags_failure(run))
}

/// Run the scenario's `verify` function, catching assertion panics.
pub fn verify_failure(verify: VerifyFn, run: &RunEvidence) -> Option<String> {
    match catch_unwind(AssertUnwindSafe(|| verify(run))) {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(format!("verify: {error:#}")),
        Err(panic) => Some(format!("verify panicked: {}", panic_text(&*panic))),
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        text
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text
    } else {
        "non-string panic payload"
    }
}

/// The scenario's declared final status, with no pending calls or queued
/// messages. `children` is deliberately NOT a failure: spawns are
/// fire-and-forget (the call checkpoint settles `Done` at spawn time), so a
/// terminal turn that spawned a leaf legitimately lists it — bookkeeping, not
/// pending work, in a tree run or otherwise.
fn terminal_failure(run: &RunEvidence, expected: &FloorExpectations) -> Option<String> {
    let status = run.status.get("status").and_then(Value::as_str);
    let pending = status_list_len(run, "pending_function_calls");
    let queued = status_list_len(run, "queued");
    let expected_final = expected
        .final_status
        .or_else(|| expected.turn_statuses.last().map(String::as_str));
    if status == expected_final && pending == 0 && queued == 0 {
        return None;
    }
    Some(format!(
        "floor: terminal status must be {expected_final:?} with nothing pending; got status \
         {status:?}, {pending} pending call(s), {queued} queued message(s)"
    ))
}

fn status_list_len(run: &RunEvidence, key: &str) -> usize {
    run.status
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0)
}

fn trace_failure(run: &RunEvidence, expected: &FloorExpectations) -> Option<String> {
    let summary = &run.traces.summary;
    let trace_count = summary.trace_count == expected.traces;
    let turn_count = summary.turn_ids.len() == expected.turns();
    let complete = summary.pending_span_count == 0;
    // A declared-failed turn must surface its failure in the traces. A
    // completed run may retain failed enqueue attempts only when a later
    // sibling proves the same durable turn payload succeeded. Cancellation
    // may additionally retain errors bound to a turn declared cancelled.
    let clean = if expected.declares_failure() {
        summary.error_count > 0
    } else if expected
        .turn_statuses
        .iter()
        .any(|status| status == "cancelled")
    {
        cancelled_or_recovered_errors_are_bound(run, expected)
    } else {
        completed_errors_are_recovered(run, expected.child_errors_expected)
    };
    let latest_bound = if run.tree_sessions.len() > 1 {
        run.turn_id
            .as_ref()
            .is_some_and(|turn_id| summary.turn_ids.contains(turn_id))
    } else {
        summary.turn_ids.last().map(String::as_str) == run.turn_id.as_deref()
    };
    if trace_count && turn_count && complete && clean && latest_bound {
        return None;
    }
    Some(format!(
        "floor: {} trace(s) must cover {} terminal turn(s) with statuses {:?} (trace count: \
         {}, turn count: {}, pending spans: {}, error spans: {}, latest turn bound: {latest_bound})",
        expected.traces,
        expected.turns(),
        expected.turn_statuses,
        summary.trace_count,
        summary.turn_ids.len(),
        summary.pending_span_count,
        summary.error_count
    ))
}

fn completed_errors_are_recovered(run: &RunEvidence, child_errors_expected: bool) -> bool {
    let recovered = recovered_enqueue_error_spans(run);
    run.traces
        .spans()
        .filter(|span| span.status.eq_ignore_ascii_case("error"))
        .all(|span| {
            recovered.contains(&(span.trace_id.clone(), span.span_id.clone()))
                // A spawned child's failed turn chains into this trace; it is the child's outcome.
                || child_errors_expected
                    && span
                        .attribute("iii.session.id")
                        .is_some_and(|session| session != run.session_id)
        })
}

fn cancelled_or_recovered_errors_are_bound(
    run: &RunEvidence,
    expected: &FloorExpectations,
) -> bool {
    let cancelled_turns = run
        .traces
        .summary
        .turn_ids
        .iter()
        .zip(expected.turn_statuses.iter())
        .filter(|(_, status)| status.as_str() == "cancelled")
        .map(|(turn_id, _)| turn_id.as_str())
        .collect::<BTreeSet<_>>();
    let recovered = recovered_enqueue_error_spans(run);

    run.traces
        .spans()
        .filter(|span| span.status.eq_ignore_ascii_case("error"))
        .all(|span| {
            recovered.contains(&(span.trace_id.clone(), span.span_id.clone()))
                || span
                    .attribute("iii.message.id")
                    .is_some_and(|turn_id| cancelled_turns.contains(turn_id))
        })
}

/// Error spans from an enqueue attempt are recovered only when a later
/// sibling retries the same durable turn payload successfully. The harness
/// deliberately retries this operation across short queue reload/restart
/// windows; retaining the failed attempt in observability is useful evidence,
/// but it must not turn an otherwise completed run into a contract failure.
fn recovered_enqueue_error_spans(run: &RunEvidence) -> BTreeSet<(String, String)> {
    let mut recovered = BTreeSet::new();
    for trace in &run.traces.traces {
        collect_recovered_enqueue_errors(&trace.roots, &mut recovered);
    }
    recovered
}

fn collect_recovered_enqueue_errors(
    siblings: &[crate::types::trace::TraceSpanV1],
    recovered: &mut BTreeSet<(String, String)>,
) {
    for (position, attempt) in siblings.iter().enumerate() {
        if attempt.name == TURN_ENQUEUE_TRACE_NAME
            && span_has_error(attempt)
            && let Some(identity) = enqueue_attempt_identity(attempt)
        {
            let later_success = siblings[position + 1..].iter().any(|candidate| {
                candidate.name == TURN_ENQUEUE_TRACE_NAME
                    && !span_has_error(candidate)
                    && enqueue_attempt_identity(candidate).as_ref() == Some(&identity)
                    && enqueue_execution(candidate)
                        .is_some_and(|span| span.status.eq_ignore_ascii_case("ok"))
            });
            if later_success {
                collect_error_span_keys(attempt, recovered);
            }
        }
        collect_recovered_enqueue_errors(&attempt.children, recovered);
    }
}

fn enqueue_attempt_identity(attempt: &crate::types::trace::TraceSpanV1) -> Option<Value> {
    let mut input = enqueue_execution(attempt)?.invocation_input()?;
    strip_engine_fields(&mut input);
    let input = input.as_object_mut()?;
    for volatile in ["messageReceiptId", "traceparent", "baggage"] {
        input.remove(volatile);
    }
    Some(Value::Object(input.clone()))
}

fn enqueue_execution(
    span: &crate::types::trace::TraceSpanV1,
) -> Option<&crate::types::trace::TraceSpanV1> {
    if span.name == QUEUE_ENQUEUE_EXECUTE_TRACE_NAME {
        return Some(span);
    }
    span.children.iter().find_map(enqueue_execution)
}

fn span_has_error(span: &crate::types::trace::TraceSpanV1) -> bool {
    span.status.eq_ignore_ascii_case("error") || span.children.iter().any(span_has_error)
}

fn collect_error_span_keys(
    span: &crate::types::trace::TraceSpanV1,
    errors: &mut BTreeSet<(String, String)>,
) {
    if span.status.eq_ignore_ascii_case("error") {
        errors.insert((span.trace_id.clone(), span.span_id.clone()));
    }
    for child in &span.children {
        collect_error_span_keys(child, errors);
    }
}

/// Validate `harness::on-turn-completed` from the lifecycle sink's trace events.
fn lifecycle_failure(run: &RunEvidence, expected: &FloorExpectations) -> Option<String> {
    let expected_turns = expected.turns();
    let lifecycle_name = format!("execute {LIFECYCLE_FUNCTION_ID}");
    let lifecycle: Vec<Option<Value>> = run
        .spans_named(&lifecycle_name)
        .into_iter()
        .map(|span| {
            span.observed_event().map(|mut payload| {
                strip_engine_fields(&mut payload);
                payload
            })
        })
        .collect();
    let delivered = !lifecycle.is_empty();
    let complete_payloads = lifecycle.iter().all(Option::is_some);
    let payloads = lifecycle
        .iter()
        .filter_map(Option::as_ref)
        .collect::<Vec<_>>();

    let normalized = payloads
        .iter()
        .map(|payload| {
            let mut copy = (*payload).clone();
            if let Some(map) = copy.as_object_mut() {
                map.remove("timestamp");
            }
            copy
        })
        .collect::<Vec<_>>();
    let mut turns = BTreeMap::<String, Value>::new();
    let mut consistent = true;
    for payload in &normalized {
        let Some(turn_id) = payload.get("turn_id").and_then(Value::as_str) else {
            consistent = false;
            continue;
        };
        match turns.get(turn_id) {
            Some(previous) if previous != payload => consistent = false,
            Some(_) => {}
            None => {
                turns.insert(turn_id.to_string(), payload.clone());
            }
        }
    }
    let turn_count = turns.len() == expected_turns;
    // Each turn's status AND terminal flag must match its position in trace
    // order (summary turn ids are ordered by first span start): the first
    // `parked()` completions are non-terminal — the session was still
    // observing, or the finalize reseeded it — and every turn after them is
    // terminal.
    let expected_by_turn: BTreeMap<&str, (&str, bool)> = run
        .traces
        .summary
        .turn_ids
        .iter()
        .map(String::as_str)
        .zip(
            expected
                .turn_statuses
                .iter()
                .enumerate()
                .map(|(position, status)| (status.as_str(), position >= expected.parked())),
        )
        .collect();
    let allowed_sessions = if run.tree_sessions.is_empty() {
        BTreeSet::from([run.session_id.as_str()])
    } else {
        run.tree_sessions.iter().map(String::as_str).collect()
    };
    let bound = payloads.iter().all(|payload| {
        let declared = payload
            .get("turn_id")
            .and_then(Value::as_str)
            .and_then(|turn_id| expected_by_turn.get(turn_id).copied());
        let Some((status, terminal)) = declared else {
            return false;
        };
        payload.get("status").and_then(Value::as_str) == Some(status)
            && payload.get("terminal").and_then(Value::as_bool) == Some(terminal)
            && payload
                .get("session_id")
                .and_then(Value::as_str)
                .is_some_and(|session_id| allowed_sessions.contains(session_id))
    });

    let allowed_keys = BTreeSet::from([
        "session_id",
        "terminal",
        "turn_id",
        "status",
        "timestamp",
        "result",
        "result_error",
        "reason",
        "parent",
        "parent_session_id",
        "reactive_depth",
        "context",
        "open_asks",
        "account",
        "waiting_for_limit",
        "waiting_for_provider",
    ]);
    let shape = payloads.iter().all(|payload| {
        let Some(map) = payload.as_object() else {
            return false;
        };
        map.get("timestamp").and_then(Value::as_i64).is_some()
            && map.keys().all(|key| allowed_keys.contains(key.as_str()))
    });

    if delivered && complete_payloads && turn_count && consistent && bound && shape {
        return None;
    }
    Some(format!(
        "floor: lifecycle traces must cover {expected_turns} completion(s), the last {} \
         terminal (delivered: {delivered}, complete payloads: {complete_payloads}, expected \
         turn count: {turn_count}, consistent retries: {consistent}, contract shape: {shape}, \
         session/turn/status/terminal bound: {bound})",
        expected.terminal_turns
    ))
}

/// Every scripted generation consumed, none extra.
fn generations_failure(run: &RunEvidence) -> Option<String> {
    (run.generations_consumed != run.generations_total).then(|| {
        format!(
            "floor: scripted generations consumed {} of {}",
            run.generations_consumed, run.generations_total
        )
    })
}

/// Send accepted with clean flags. Skipped for Playground-owned sends.
fn send_flags_failure(run: &RunEvidence) -> Option<String> {
    let response = run.send_response.as_ref()?;
    let flag = |key: &str| response.get(key) == Some(&Value::Bool(true));
    let (accepted, merged, queued, deduplicated) = (
        flag("accepted"),
        flag("merged"),
        flag("queued"),
        flag("deduplicated"),
    );
    if accepted && !merged && !queued && !deduplicated {
        return None;
    }
    Some(format!(
        "floor: send must be accepted with clean flags; got accepted: {accepted}, merged: \
         {merged}, queued: {queued}, deduplicated: {deduplicated}"
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use crate::types::trace::{TraceEventV1, TraceEvidenceV1, TraceSpanV1, TraceTreeV1};

    use super::*;

    fn lifecycle_span(turn_id: &str, payload: Value) -> TraceSpanV1 {
        TraceSpanV1 {
            trace_id: format!("trace-{turn_id}"),
            span_id: format!("span-{turn_id}"),
            parent_span_id: None,
            name: format!("execute {LIFECYCLE_FUNCTION_ID}"),
            start_time_unix_nano: if turn_id == "turn-1" { 1 } else { 2 },
            end_time_unix_nano: 3,
            status: "ok".into(),
            status_description: None,
            attributes: BTreeMap::from([
                ("iii.session.id".into(), "session-1".into()),
                ("iii.message.id".into(), turn_id.into()),
            ]),
            service_name: "integration-probe".into(),
            events: vec![TraceEventV1 {
                name: "iii.invocation.input".into(),
                timestamp_unix_nano: 2,
                attributes: BTreeMap::from([
                    ("iii.payload.json".into(), payload.to_string()),
                    ("iii.payload.truncated".into(), "false".into()),
                ]),
            }],
            links: Vec::new(),
            instrumentation_scope_name: None,
            instrumentation_scope_version: None,
            flags: None,
            trace_state: None,
            pending: false,
            children: Vec::new(),
        }
    }

    fn enqueue_attempt(id: &str, start: u64, status: &str, input: Value) -> TraceSpanV1 {
        let execute_id = format!("{id}-execute");
        let call_id = format!("{id}-call");
        let execute = TraceSpanV1 {
            trace_id: "trace-turn-1".into(),
            span_id: execute_id,
            parent_span_id: Some(call_id.clone()),
            name: QUEUE_ENQUEUE_EXECUTE_TRACE_NAME.into(),
            start_time_unix_nano: start + 2,
            end_time_unix_nano: start + 3,
            status: status.into(),
            status_description: (status == "error").then(|| "queue unavailable".into()),
            attributes: BTreeMap::new(),
            service_name: "queue".into(),
            events: vec![TraceEventV1 {
                name: "iii.invocation.input".into(),
                timestamp_unix_nano: start + 2,
                attributes: BTreeMap::from([("iii.payload.json".into(), input.to_string())]),
            }],
            links: Vec::new(),
            instrumentation_scope_name: None,
            instrumentation_scope_version: None,
            flags: None,
            trace_state: None,
            pending: false,
            children: Vec::new(),
        };
        let call = TraceSpanV1 {
            trace_id: "trace-turn-1".into(),
            span_id: call_id,
            parent_span_id: Some(id.into()),
            name: "call engine::queue::enqueue".into(),
            start_time_unix_nano: start + 1,
            end_time_unix_nano: start + 4,
            status: status.into(),
            status_description: None,
            attributes: BTreeMap::new(),
            service_name: "iii".into(),
            events: Vec::new(),
            links: Vec::new(),
            instrumentation_scope_name: None,
            instrumentation_scope_version: None,
            flags: None,
            trace_state: None,
            pending: false,
            children: vec![execute],
        };
        TraceSpanV1 {
            trace_id: "trace-turn-1".into(),
            span_id: id.into(),
            parent_span_id: Some("span-turn-1".into()),
            name: TURN_ENQUEUE_TRACE_NAME.into(),
            start_time_unix_nano: start,
            end_time_unix_nano: start + 5,
            status: "unset".into(),
            status_description: None,
            attributes: BTreeMap::from([
                ("function_id".into(), "harness::turn".into()),
                ("queue".into(), "harness-turn".into()),
            ]),
            service_name: "iii".into(),
            events: Vec::new(),
            links: Vec::new(),
            instrumentation_scope_name: None,
            instrumentation_scope_version: None,
            flags: None,
            trace_state: None,
            pending: false,
            children: vec![call],
        }
    }

    fn enqueue_input(step: u64, receipt: &str) -> Value {
        json!({
            "_caller_worker_id": "harness-worker",
            "baggage": "",
            "data": {
                "depth": 0,
                "session_id": "session-1",
                "step": step,
                "turn_id": "turn-1"
            },
            "function_id": "harness::turn",
            "messageReceiptId": receipt,
            "queue": "harness-turn",
            "traceparent": "trace-context"
        })
    }

    fn terminal_lifecycle(turn_id: &str, status: &str, timestamp: i64) -> Value {
        json!({
            "session_id": "session-1",
            "turn_id": turn_id,
            "status": status,
            "terminal": true,
            "timestamp": timestamp
        })
    }

    fn completed_lifecycle(turn_id: &str, timestamp: i64) -> Value {
        terminal_lifecycle(turn_id, "completed", timestamp)
    }

    fn clean_evidence() -> RunEvidence {
        RunEvidence {
            run_id: "run-1".into(),
            session_id: "session-1".into(),
            turn_id: Some("turn-1".into()),
            send_response: Some(json!({
                "accepted": true,
                "merged": false,
                "queued": false,
                "deduplicated": false
            })),
            status: json!({
                "status": "completed",
                "pending_function_calls": [],
                "queued": [],
                "children": []
            }),
            transcript: Vec::new(),
            generations_consumed: 1,
            generations_total: 1,
            traces: TraceEvidenceV1::new(vec![TraceTreeV1 {
                trace_id: "trace-turn-1".into(),
                roots: vec![lifecycle_span("turn-1", completed_lifecycle("turn-1", 1))],
            }]),
            target_calls: Vec::new(),
            control: Value::Null,
            tree_sessions: Vec::new(),
            tree_statuses: Vec::new(),
            router_evidence: Value::Null,
            meta_updates: Vec::new(),
        }
    }

    #[test]
    fn clean_evidence_passes() {
        assert_eq!(floor_failure(&clean_evidence()), None);
    }

    /// The lifecycle sink observes with `capture: [output]`: its input is the
    /// `Observed` envelope, the lifecycle event under `output`.
    #[test]
    fn lifecycle_event_is_read_from_the_observed_envelope() {
        let mut evidence = clean_evidence();
        evidence.traces = TraceEvidenceV1::new(vec![TraceTreeV1 {
            trace_id: "trace-turn-1".into(),
            roots: vec![lifecycle_span(
                "turn-1",
                json!({
                    "observer_id": "observer-1",
                    "activation_id": "activation-1",
                    "function_id": "harness::on-turn-completed",
                    "invocation_id": "invocation-1",
                    "status": "success",
                    "output": completed_lifecycle("turn-1", 1)
                }),
            )],
        }]);
        assert_eq!(floor_failure(&evidence), None);
    }

    #[test]
    fn pending_or_error_spans_fail_the_trace_floor() {
        let mut pending = clean_evidence();
        pending.traces.traces[0].roots[0].pending = true;
        pending.traces = TraceEvidenceV1::new(pending.traces.traces);
        assert!(
            floor_failure(&pending)
                .unwrap()
                .contains("pending spans: 1")
        );

        let mut error = clean_evidence();
        error.traces.traces[0].roots[0].status = "error".into();
        error.traces = TraceEvidenceV1::new(error.traces.traces);
        assert!(floor_failure(&error).unwrap().contains("error spans: 1"));
    }

    /// A spawned child's failed turn chains into the run's trace; its errors
    /// pass only when the scenario expects a child failure, while the run's
    /// own errors always fail it.
    #[test]
    fn a_child_sessions_error_spans_pass_only_when_expected() {
        let mut evidence = clean_evidence();
        let mut child = evidence.traces.traces[0].roots[0].clone();
        child.span_id = "child-step".into();
        child.status = "error".into();
        child.children.clear();
        child
            .attributes
            .insert("iii.session.id".into(), "session-1-child".into());
        evidence.traces.traces[0].roots[0].children = vec![child.clone()];
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        assert_eq!(evidence.traces.summary.error_count, 1);
        // Strict by default: an unexpected child failure fails the run.
        assert!(floor_failure(&evidence).unwrap().contains("error spans: 1"));
        let statuses = vec!["completed".to_string()];
        let child_fails = FloorExpectations {
            child_errors_expected: true,
            ..expectations(&statuses, 1)
        };
        assert_eq!(floor_failure_for(&evidence, &child_fails), None);

        child
            .attributes
            .insert("iii.session.id".into(), "session-1".into());
        evidence.traces.traces[0].roots[0].children = vec![child];
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        assert!(
            floor_failure_for(&evidence, &child_fails)
                .unwrap()
                .contains("error spans: 1")
        );
    }

    #[test]
    fn recovered_turn_enqueue_errors_are_accepted() {
        let mut evidence = clean_evidence();
        evidence.traces.traces[0].roots[0].children = vec![
            enqueue_attempt("enqueue-failed", 10, "error", enqueue_input(0, "receipt-1")),
            enqueue_attempt("enqueue-retry", 20, "ok", enqueue_input(0, "receipt-2")),
        ];
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);

        assert_eq!(evidence.traces.summary.error_count, 2);
        assert_eq!(floor_failure(&evidence), None);
    }

    #[test]
    fn enqueue_error_is_not_recovered_by_a_different_turn_step() {
        let mut evidence = clean_evidence();
        evidence.traces.traces[0].roots[0].children = vec![
            enqueue_attempt("enqueue-failed", 10, "error", enqueue_input(0, "receipt-1")),
            enqueue_attempt("other-enqueue", 20, "ok", enqueue_input(1, "receipt-2")),
        ];
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);

        assert!(floor_failure(&evidence).unwrap().contains("error spans: 2"));
    }

    #[test]
    fn cancelled_turns_accept_abort_errors_bound_to_the_cancelled_turn() {
        let mut evidence = clean_evidence();
        evidence.turn_id = Some("turn-1".into());
        evidence.status["status"] = json!("cancelled");
        evidence.traces.traces[0].roots[0].status = "error".into();
        evidence.traces.traces[0].roots[0].events[0] = TraceEventV1 {
            name: "iii.invocation.input".into(),
            timestamp_unix_nano: 2,
            attributes: BTreeMap::from([
                (
                    "iii.payload.json".into(),
                    terminal_lifecycle("turn-1", "cancelled", 1).to_string(),
                ),
                ("iii.payload.truncated".into(), "false".into()),
            ]),
        };
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        let statuses = vec!["cancelled".to_string()];

        assert_eq!(
            floor_failure_for(&evidence, &expectations(&statuses, 1)),
            None
        );
    }

    #[test]
    fn consistent_lifecycle_retries_are_accepted() {
        let mut evidence = clean_evidence();
        let duplicate = lifecycle_span("turn-1", completed_lifecycle("turn-1", 2));
        evidence.traces.traces[0].roots.push(duplicate);
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        assert_eq!(floor_failure(&evidence), None);
    }

    #[test]
    fn conflicting_lifecycle_retries_fail() {
        let mut evidence = clean_evidence();
        let mut conflicting = completed_lifecycle("turn-1", 2);
        conflicting["status"] = json!("failed");
        evidence.traces.traces[0]
            .roots
            .push(lifecycle_span("turn-1", conflicting));
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        assert!(
            floor_failure(&evidence)
                .unwrap()
                .contains("consistent retries: false")
        );
    }

    fn expectations<'a>(turn_statuses: &'a [String], traces: usize) -> FloorExpectations<'a> {
        FloorExpectations {
            turn_statuses,
            terminal_turns: turn_statuses.len(),
            traces,
            final_status: None,
            child_errors_expected: false,
        }
    }

    #[test]
    fn multiple_turns_are_bound_in_trace_order() {
        let mut evidence = clean_evidence();
        evidence.turn_id = Some("turn-2".into());
        evidence.traces.traces.push(TraceTreeV1 {
            trace_id: "trace-turn-2".into(),
            roots: vec![lifecycle_span("turn-2", completed_lifecycle("turn-2", 2))],
        });
        evidence.traces = TraceEvidenceV1::new(evidence.traces.traces);
        let statuses = vec!["completed".to_string(), "completed".to_string()];
        assert_eq!(
            floor_failure_for(&evidence, &expectations(&statuses, 2)),
            None
        );
    }

    /// The reseed shape: one send, one trace, a failed turn whose finalize
    /// drain seeded a completing follow-on turn — with the failure visible as
    /// an error span.
    #[test]
    fn declared_failed_turn_passes_with_error_spans_in_one_trace() {
        let mut evidence = clean_evidence();
        evidence.turn_id = Some("turn-2".into());
        let mut failed_root = lifecycle_span("turn-1", terminal_lifecycle("turn-1", "failed", 1));
        failed_root.status = "error".into();
        evidence.traces = TraceEvidenceV1::new(vec![TraceTreeV1 {
            trace_id: "trace-turn-1".into(),
            roots: vec![
                failed_root,
                lifecycle_span("turn-2", completed_lifecycle("turn-2", 2)),
            ],
        }]);
        let statuses = vec!["failed".to_string(), "completed".to_string()];
        assert_eq!(
            floor_failure_for(&evidence, &expectations(&statuses, 1)),
            None
        );

        // The same evidence fails an all-completed expectation.
        let all_completed = vec!["completed".to_string(), "completed".to_string()];
        assert!(
            floor_failure_for(&evidence, &expectations(&all_completed, 1))
                .unwrap()
                .contains("error spans: 1")
        );

        // Statuses are positional: swapping the declaration fails binding.
        let swapped = vec!["completed".to_string(), "failed".to_string()];
        assert!(
            floor_failure_for(&evidence, &expectations(&swapped, 1)).is_some(),
            "swapped statuses must not pass"
        );
    }

    /// The park-then-notify shape: turn 1 completes with an active observer
    /// (`terminal: false`), turn 2, started by its notification, is terminal.
    /// Two traces — the send and the externally initiated notification.
    #[test]
    fn a_declared_parked_completion_requires_its_terminal_false_flag() {
        let mut parked_payload = completed_lifecycle("turn-1", 1);
        parked_payload["terminal"] = json!(false);
        let mut evidence = clean_evidence();
        evidence.turn_id = Some("turn-2".into());
        evidence.traces = TraceEvidenceV1::new(vec![
            TraceTreeV1 {
                trace_id: "trace-turn-1".into(),
                roots: vec![lifecycle_span("turn-1", parked_payload)],
            },
            TraceTreeV1 {
                trace_id: "trace-turn-2".into(),
                roots: vec![lifecycle_span("turn-2", completed_lifecycle("turn-2", 2))],
            },
        ]);
        let statuses = vec!["completed".to_string(), "completed".to_string()];
        let parked_one = FloorExpectations {
            turn_statuses: &statuses,
            terminal_turns: 1,
            traces: 2,
            final_status: None,
            child_errors_expected: false,
        };
        assert_eq!(floor_failure_for(&evidence, &parked_one), None);

        // The same evidence declared all-terminal must FAIL: the park is a
        // real state the scenario said would not happen.
        assert!(
            floor_failure_for(&evidence, &expectations(&statuses, 2))
                .unwrap()
                .contains("terminal bound: false"),
            "an undeclared park must not pass"
        );

        // And a run where the park never happened (both turns terminal) must
        // fail the parked declaration — the scenario's premise was the park.
        let mut no_park = clean_evidence();
        no_park.turn_id = Some("turn-2".into());
        no_park.traces = TraceEvidenceV1::new(vec![
            TraceTreeV1 {
                trace_id: "trace-turn-1".into(),
                roots: vec![lifecycle_span("turn-1", completed_lifecycle("turn-1", 1))],
            },
            TraceTreeV1 {
                trace_id: "trace-turn-2".into(),
                roots: vec![lifecycle_span("turn-2", completed_lifecycle("turn-2", 2))],
            },
        ]);
        assert!(
            floor_failure_for(&no_park, &parked_one).is_some(),
            "a missing park must not pass"
        );
    }

    #[test]
    fn verify_panics_become_failures() {
        fn panics(_: &RunEvidence) -> anyhow::Result<()> {
            panic!("broken assertion")
        }
        assert_eq!(
            verify_failure(panics, &clean_evidence()).as_deref(),
            Some("verify panicked: broken assertion")
        );
    }
}

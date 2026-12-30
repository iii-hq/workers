/// Logical end-to-end test over the pure orchestration seams.
///
/// No live engine. No III mock. Drives `dag::*`, `tick::decide`, and
/// `reconcile::classify_terminal` directly over an in-memory
/// `WorkflowRunRecord` + `BTreeMap<String, Value>` results map, simulating
/// the tick loop.
use std::collections::BTreeMap;

use serde_json::{Value, json};
use workflow::{
    dag,
    events::RunCompletedEvent,
    functions::control::{apply_skip, skip_targets},
    functions::start::{StartRequest, validate_def},
    functions::status::build_status,
    functions::tick::{self, TickDecision, decide},
    ids,
    reconcile::{NodeOutcome, classify_terminal},
    reuse,
    types::{
        Acceptance, AcceptanceState, AgentSpec, FanoutSpec, InputSpec, LoopEnd, LoopEndReason,
        NodeCheckpoint, NodeDef, NodeState, OutputRef, Reviewed, RunStatus, WorkflowDef,
        WorkflowRunRecord,
    },
};

// ---------------------------------------------------------------------------
// 3-node definition used across all tests
// ---------------------------------------------------------------------------

fn three_node_def() -> WorkflowDef {
    let mut nodes = BTreeMap::new();

    nodes.insert(
        "plan".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-opus-4-8".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "run_input".into(),
                template: Some("List the docs to read for: {{topic}}".to_string()),
            },
            ..Default::default()
        },
    );

    nodes.insert(
        "read".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "fanout_item".into(),
                template: Some("Read and summarize: {{item}}".to_string()),
            },
            depends_on: vec!["plan".to_string()],
            fanout: Some(FanoutSpec {
                over: "node:plan.docs".to_string(),
                items: None,
            }),
            ..Default::default()
        },
    );

    nodes.insert(
        "synthesize".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-opus-4-8".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "node:read".into(),
                template: Some("Synthesize from: {{results}}".to_string()),
            },
            depends_on: vec!["read".to_string()],
            ..Default::default()
        },
    );

    WorkflowDef {
        version: 1,
        nodes,
        output: OutputRef {
            from: "node:synthesize".into(),
        },
        default_functions: None,
        max_concurrency: None,
        accept: None,
    }
}

// ---------------------------------------------------------------------------
// In-memory driver helpers
// ---------------------------------------------------------------------------

/// Create a fresh `WorkflowRunRecord` with no nodes/fanout_src.
fn new_record(def_input: Value) -> WorkflowRunRecord {
    WorkflowRunRecord {
        run_id: "run_test".to_string(),
        step: 0,
        status: RunStatus::Running,
        abort: false,
        paused: false,
        def_ref: "run_test".to_string(),
        input: def_input,
        nodes: BTreeMap::new(),
        fanout_src: BTreeMap::new(),
        result: None,
        result_error: None,
        notify: None,
        budget: None,
        caller_session_id: None,
        caller_fs_root: None,
        title: None,
        from_run: None,
        idem_key: None,
        usage: Default::default(),
        loop_ends: Vec::new(),
        acceptance: None,
        profile_digests: BTreeMap::new(),
        activity_context: None,
        created_at: 0,
        updated_at: 0,
    }
}

/// Run one tick step (materialize loops, skips and fanouts + decide), in the tick's order.
///
/// If the decision is `Fire(uids)`, mark each uid as Running with synthetic
/// session/turn ids so the record advances correctly.
fn drive_step(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) -> TickDecision {
    dag::materialize(def, record, results);
    let decision = decide(def, record);
    if let TickDecision::Fire(ref uids) = decision {
        for uid in uids {
            record.nodes.insert(
                uid.clone(),
                NodeCheckpoint {
                    state: NodeState::Running,
                    session_id: Some(format!("wf_run_test_{}", uid)),
                    turn_id: Some(format!("turn_{}", uid)),
                    pending_at: Some(1_000_000),
                    ..Default::default()
                },
            );
        }
    }
    decision
}

/// Mark a node checkpoint as Done and store its result in the results map.
/// Simulates a successful node completion (as reconcile would do).
fn complete(
    record: &mut WorkflowRunRecord,
    results: &mut BTreeMap<String, Value>,
    node_uid_str: &str,
    result_value: Value,
) {
    if let Some(cp) = record.nodes.get_mut(node_uid_str) {
        cp.state = NodeState::Done;
        cp.result_ref = Some(format!("run_test/{}", node_uid_str));
    }
    results.insert(node_uid_str.to_string(), result_value);
}

/// Mark a node checkpoint as Failed using `classify_terminal` with a result_error.
///
/// Asserts that `classify_terminal` returns `NodeOutcome::Failed`, then applies
/// the failure to the checkpoint.
fn complete_with_error(record: &mut WorkflowRunRecord, node_uid_str: &str, error: &str) {
    // classify_terminal("completed", garbage_value, error) → must be Failed
    let outcome = classify_terminal(
        "completed",
        Some(json!({"unexpected": "garbage"})),
        Some(error.to_string()),
    );
    assert!(
        matches!(outcome, NodeOutcome::Failed(_)),
        "classify_terminal should return Failed when result_error is set"
    );

    if let Some(cp) = record.nodes.get_mut(node_uid_str) {
        cp.state = NodeState::Failed;
        cp.result_error = Some(error.to_string());
    }
}

// ---------------------------------------------------------------------------
// Test 1: fanout_barrier_synthesize_completes_in_order
// ---------------------------------------------------------------------------

#[test]
fn fanout_barrier_synthesize_completes_in_order() {
    let def = three_node_def();
    let mut record = new_record(json!({"topic": "rust"}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    // Step 1: fresh record → should Fire(["plan"])
    let step1 = drive_step(&def, &mut record, &results);
    match &step1 {
        TickDecision::Fire(uids) => {
            assert_eq!(uids, &vec!["plan".to_string()], "step 1 must fire plan");
        }
        other => panic!("expected Fire([plan]) at step 1, got {:?}", other),
    }

    // Complete plan with 2 docs.
    complete(
        &mut record,
        &mut results,
        "plan",
        json!({"docs": ["a", "b"]}),
    );

    // Step 2: expand fanout + fire read#0, read#1
    let step2 = drive_step(&def, &mut record, &results);
    let fired_uids = match &step2 {
        TickDecision::Fire(uids) => uids.clone(),
        other => panic!("expected Fire([read#0, read#1]) at step 2, got {:?}", other),
    };
    assert!(
        fired_uids.contains(&"read#0".to_string()),
        "read#0 should be fired"
    );
    assert!(
        fired_uids.contains(&"read#1".to_string()),
        "read#1 should be fired"
    );
    assert_eq!(fired_uids.len(), 2, "exactly 2 read items should fire");

    // Complete out of order: read#1 first, then read#0.
    complete(&mut record, &mut results, "read#1", json!({"summary": "B"}));
    complete(&mut record, &mut results, "read#0", json!({"summary": "A"}));

    // Assert gather_input returns results in NUMERIC order (read#0 first, then read#1),
    // NOT in completion order (which was read#1, read#0).
    let gathered = dag::gather_input(&def, &record, "synthesize", &results);
    let arr = gathered
        .as_array()
        .expect("gather_input must return an array");
    assert_eq!(arr.len(), 2, "gather_input must have 2 elements");
    assert_eq!(
        arr[0],
        json!({"summary": "A"}),
        "element 0 must be read#0's result (summary A), not B (completion order)"
    );
    assert_eq!(
        arr[1],
        json!({"summary": "B"}),
        "element 1 must be read#1's result (summary B)"
    );

    // Step 3: all read#i done → expand synthesize, fire it
    let step3 = drive_step(&def, &mut record, &results);
    match &step3 {
        TickDecision::Fire(uids) => {
            assert_eq!(
                uids,
                &vec!["synthesize".to_string()],
                "step 3 must fire synthesize"
            );
        }
        other => panic!("expected Fire([synthesize]) at step 3, got {:?}", other),
    }

    // Complete synthesize.
    complete(
        &mut record,
        &mut results,
        "synthesize",
        json!({"report": "done"}),
    );

    // Final quiescence: must be Completed.
    let q = dag::quiescence(&def, &record);
    assert_eq!(
        q,
        RunStatus::Completed,
        "run must be Completed after synthesize done"
    );
}

// ---------------------------------------------------------------------------
// Test 2: redelivered_drive_is_stable
// ---------------------------------------------------------------------------

#[test]
fn redelivered_drive_is_stable() {
    let def = three_node_def();
    let mut record = new_record(json!({"topic": "rust"}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    // Complete plan so read fanout can be expanded.
    record.nodes.insert(
        "plan".to_string(),
        NodeCheckpoint {
            state: NodeState::Done,
            session_id: Some("wf_run_test_plan".to_string()),
            turn_id: Some("turn_plan".to_string()),
            result_ref: Some("run_test/plan".to_string()),
            ..Default::default()
        },
    );
    results.insert("plan".to_string(), json!({"docs": ["a", "b"]}));

    // First expand: should expand "read" and insert read#0, read#1.
    let first_expanded = dag::expand_ready_fanouts(&def, &mut record, &results);
    assert_eq!(
        first_expanded,
        vec!["read".to_string()],
        "first expand must expand read"
    );
    let uid_count_after_first = dag::fanned_uids(&record, "read").len();
    assert_eq!(
        uid_count_after_first, 2,
        "must have 2 fanned uids after first expand"
    );

    // Second call to expand_ready_fanouts: must be idempotent — returns empty, frozen.
    let second_expanded = dag::expand_ready_fanouts(&def, &mut record, &results);
    assert!(
        second_expanded.is_empty(),
        "second expand must return empty (already expanded)"
    );

    let uid_count_after_second = dag::fanned_uids(&record, "read").len();
    assert_eq!(
        uid_count_after_second, uid_count_after_first,
        "fanned_uids count must be unchanged after re-expand"
    );

    // The fanout_src snapshot must be frozen (same items).
    assert_eq!(
        record.fanout_src["read"],
        vec![json!("a"), json!("b")],
        "fanout_src must be frozen after first expansion"
    );
}

// ---------------------------------------------------------------------------
// Test 3: completed_with_result_error_marks_node_failed
// ---------------------------------------------------------------------------

#[test]
fn completed_with_result_error_marks_node_failed() {
    let def = three_node_def();
    let mut record = new_record(json!({"topic": "rust"}));

    // Set up record with plan Running.
    record.nodes.insert(
        "plan".to_string(),
        NodeCheckpoint {
            state: NodeState::Running,
            session_id: Some("wf_run_test_plan".to_string()),
            turn_id: Some("turn_plan".to_string()),
            pending_at: Some(1_000_000),
            ..Default::default()
        },
    );

    // Apply result_error to plan using complete_with_error.
    complete_with_error(&mut record, "plan", "schema validation failed");

    // Checkpoint must be Failed.
    let plan_cp = record
        .nodes
        .get("plan")
        .expect("plan checkpoint must exist");
    assert_eq!(
        plan_cp.state,
        NodeState::Failed,
        "plan checkpoint state must be Failed"
    );
    assert_eq!(
        plan_cp.result_error.as_deref(),
        Some("schema validation failed"),
        "plan checkpoint must carry the error message"
    );

    // quiescence with a failed node required for output → must be Failed.
    let q = dag::quiescence(&def, &record);
    assert_eq!(
        q,
        RunStatus::Failed,
        "run must be Failed when a node has failed"
    );

    // decide must also Finalize(Failed).
    let decision = decide(&def, &record);
    match decision {
        TickDecision::Finalize(RunStatus::Failed) => {}
        other => panic!(
            "expected Finalize(Failed) when node failed, got {:?}",
            other
        ),
    }
}

// ---------------------------------------------------------------------------
// Diamond definition: a → {b, c} → d
// ---------------------------------------------------------------------------

fn diamond_def() -> WorkflowDef {
    let mut nodes = BTreeMap::new();

    nodes.insert(
        "a".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "run_input".into(),
                template: None,
            },
            ..Default::default()
        },
    );

    nodes.insert(
        "b".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "node:a".into(),
                template: None,
            },
            depends_on: vec!["a".to_string()],
            ..Default::default()
        },
    );

    nodes.insert(
        "c".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "node:a".into(),
                template: None,
            },
            depends_on: vec!["a".to_string()],
            ..Default::default()
        },
    );

    nodes.insert(
        "d".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                // Join node: read BOTH branches. depends_on lists b and c, so the
                // input must consume both (a single `from` would drop one).
                from: workflow::types::InputFrom::Many(vec![
                    "node:b".to_string(),
                    "node:c".to_string(),
                ]),
                template: None,
            },
            depends_on: vec!["b".to_string(), "c".to_string()],
            ..Default::default()
        },
    );

    WorkflowDef {
        version: 1,
        nodes,
        output: OutputRef {
            from: "node:d".into(),
        },
        default_functions: None,
        max_concurrency: None,
        accept: None,
    }
}

// ---------------------------------------------------------------------------
// Test 4: diamond_advances_both_branches_then_joins
// ---------------------------------------------------------------------------

#[test]
fn diamond_advances_both_branches_then_joins() {
    let def = diamond_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    // Step 1: fresh record → should Fire(["a"])
    let step1 = drive_step(&def, &mut record, &results);
    match &step1 {
        TickDecision::Fire(uids) => {
            assert_eq!(uids, &vec!["a".to_string()], "step 1 must fire only a");
        }
        other => panic!("expected Fire([a]) at step 1, got {:?}", other),
    }

    // Complete a.
    complete(&mut record, &mut results, "a", json!({"x": 1}));

    // Step 2: both b and c become ready in the SAME frontier — both must fire.
    let step2 = drive_step(&def, &mut record, &results);
    let fired2 = match &step2 {
        TickDecision::Fire(uids) => uids.clone(),
        other => panic!("expected Fire([b, c]) at step 2, got {:?}", other),
    };
    assert!(
        fired2.contains(&"b".to_string()) && fired2.contains(&"c".to_string()),
        "step 2 must fire both b and c concurrently; got {:?}",
        fired2
    );
    assert_eq!(fired2.len(), 2, "exactly 2 nodes should fire at step 2");

    // Complete c out of order (before b).
    complete(&mut record, &mut results, "c", json!({"x": 3}));

    // d still waits on b — the join/barrier must block it.
    let frontier_after_c = dag::ready_frontier(&def, &record);
    assert!(
        frontier_after_c.is_empty(),
        "frontier must be empty after only c is done (d still waits on b); got {:?}",
        frontier_after_c
    );

    // Now complete b as well.
    complete(&mut record, &mut results, "b", json!({"x": 2}));

    // Step 3: both b and c done → d's join fires.
    let step3 = drive_step(&def, &mut record, &results);
    match &step3 {
        TickDecision::Fire(uids) => {
            assert_eq!(
                uids,
                &vec!["d".to_string()],
                "step 3 must fire d after join"
            );
        }
        other => panic!("expected Fire([d]) at step 3, got {:?}", other),
    }

    // Complete d.
    complete(&mut record, &mut results, "d", json!({"x": 4}));

    // Final quiescence: the run must be Completed.
    let q = dag::quiescence(&def, &record);
    assert_eq!(
        q,
        RunStatus::Completed,
        "run must be Completed after d finishes"
    );
}

// ---------------------------------------------------------------------------
// Test 5: abort_while_node_running_finalizes_cancelled
// ---------------------------------------------------------------------------

/// Logical abort e2e: set abort=true on a run with a Running node and assert
/// that decide returns Finalize(Cancelled). This validates that the abort flag
/// wins over a non-empty ready frontier and over any Running node state.
#[test]
fn abort_while_node_running_finalizes_cancelled() {
    let def = three_node_def();
    let mut record = new_record(json!({"topic": "rust"}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    // Drive one step so "plan" is Running.
    let step1 = drive_step(&def, &mut record, &results);
    match &step1 {
        TickDecision::Fire(uids) => {
            assert_eq!(uids, &vec!["plan".to_string()], "step 1 must fire plan");
        }
        other => panic!("expected Fire([plan]) at step 1, got {:?}", other),
    }

    // Sanity: plan is now Running in the record.
    let plan_cp = record
        .nodes
        .get("plan")
        .expect("plan checkpoint must exist");
    assert_eq!(
        plan_cp.state,
        NodeState::Running,
        "plan must be Running after drive_step"
    );

    // Set abort flag — simulates workflow::stop marking the run for cancellation.
    record.abort = true;

    // decide must return Finalize(Cancelled) regardless of the Running node or
    // any ready frontier.
    let decision = decide(&def, &record);
    match decision {
        TickDecision::Finalize(RunStatus::Cancelled) => {}
        other => panic!(
            "expected Finalize(Cancelled) when abort=true, got {:?}",
            other
        ),
    }

    // quiescence also short-circuits on abort and returns Cancelled.
    let q = dag::quiescence(&def, &record);
    assert_eq!(
        q,
        RunStatus::Cancelled,
        "quiescence must return Cancelled when abort=true"
    );

    // Simulate completing plan with a result (abort still set) — decide must
    // still return Finalize(Cancelled), not Fire or Park.
    complete(&mut record, &mut results, "plan", json!({"docs": ["x"]}));
    let decision2 = decide(&def, &record);
    match decision2 {
        TickDecision::Finalize(RunStatus::Cancelled) => {}
        other => panic!(
            "expected Finalize(Cancelled) even after plan done (abort=true), got {:?}",
            other
        ),
    }
}

// ---------------------------------------------------------------------------
// Test 6 (empty-fanout acceptance): empty_fanout_completes_run
// ---------------------------------------------------------------------------

fn fanout_empty_def() -> WorkflowDef {
    let mut nodes = BTreeMap::new();

    nodes.insert(
        "a".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "run_input".into(),
                template: Some("t".to_string()),
            },
            ..Default::default()
        },
    );

    nodes.insert(
        "b".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "fanout_item".into(),
                template: Some("t".to_string()),
            },
            depends_on: vec!["a".to_string()],
            fanout: Some(FanoutSpec {
                over: "node:a.items".to_string(),
                items: None,
            }),
            ..Default::default()
        },
    );

    nodes.insert(
        "c".to_string(),
        NodeDef {
            agent: AgentSpec {
                model: "claude-haiku-4-5".to_string(),
                output: Some(json!({"type": "json"})),
                ..Default::default()
            },
            input: InputSpec {
                from: "node:b".into(),
                template: Some("t".to_string()),
            },
            depends_on: vec!["b".to_string()],
            ..Default::default()
        },
    );

    WorkflowDef {
        version: 1,
        nodes,
        output: OutputRef {
            from: "node:c".into(),
        },
        default_functions: None,
        max_concurrency: None,
        accept: None,
    }
}

#[test]
fn empty_fanout_completes_run() {
    let def = fanout_empty_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    // Step 1: fresh record → Fire(["a"])
    let step1 = drive_step(&def, &mut record, &results);
    match &step1 {
        TickDecision::Fire(uids) => {
            assert_eq!(uids, &vec!["a".to_string()], "step 1 must fire a");
        }
        other => panic!("expected Fire([a]) at step 1, got {:?}", other),
    }

    // Complete a with zero items.
    complete(&mut record, &mut results, "a", json!({"items": []}));

    // Step 2: expand b to empty (zero b#i), then c becomes ready (b vacuously Done).
    let step2 = drive_step(&def, &mut record, &results);
    match &step2 {
        TickDecision::Fire(uids) => {
            assert_eq!(
                uids,
                &vec!["c".to_string()],
                "step 2 must fire c after empty fanout expansion"
            );
        }
        other => panic!("expected Fire([c]) at step 2, got {:?}", other),
    }

    // Complete c.
    complete(&mut record, &mut results, "c", json!({"done": true}));

    // Final quiescence: must be Completed.
    let q = dag::quiescence(&def, &record);
    assert_eq!(
        q,
        RunStatus::Completed,
        "run must be Completed after empty fanout + c done"
    );
}

// ---------------------------------------------------------------------------
// Test 7: sweep_refires_then_fails_after_budget
// ---------------------------------------------------------------------------

#[test]
fn sweep_refires_then_fails_after_budget() {
    use workflow::timeout::{TimeoutAction, node_limits, timeout_action};
    // The node's own limits win over the worker defaults (30 s, no retries).
    let mut def = three_node_def();
    let plan = def.nodes.get_mut("plan").unwrap();
    plan.timeout_ms = Some(1_000);
    plan.retries = Some(1);
    let (timeout_ms, max_retries) = node_limits(&def, "plan", 30_000, 0);

    // A Running node, pending_at far in the past.
    let mut cp = NodeCheckpoint {
        state: NodeState::Running,
        session_id: Some("wf_r_plan@r0".into()),
        turn_id: Some("t0".into()),
        pending_at: Some(0),
        ..Default::default()
    };
    let now = 10_000;
    // first sweep: under budget -> refire attempt 1
    match timeout_action(&cp, timeout_ms, max_retries, now) {
        TimeoutAction::Refire { attempt } => {
            cp.retries = attempt;
            cp.pending_at = Some(now);
        }
        other => panic!("expected Refire, got {other:?}"),
    }
    assert_eq!(cp.retries, 1);
    // second sweep (still stuck): at budget -> fail out
    assert!(matches!(
        timeout_action(&cp, timeout_ms, max_retries, now + 10_000),
        TimeoutAction::FailOut
    ));
}

// ---------------------------------------------------------------------------
// Test 7a: sweep_does_not_refire_a_held_node
// ---------------------------------------------------------------------------

/// One sweep pass over `cp` (1 s timeout, one retry) through the per-node step
/// `sweep_one_run` takes. `holds` `None`: the pass's read failed.
fn sweep_pass(
    cp: &mut NodeCheckpoint,
    holds: Option<&workflow::holds::Holds>,
    now: i64,
) -> workflow::timeout::TimeoutAction {
    workflow::timeout::sweep_action(cp, holds, 1_000, 1, now)
}

#[test]
fn sweep_does_not_refire_a_held_node() {
    use workflow::holds::index;
    use workflow::timeout::TimeoutAction;
    let running = || NodeCheckpoint {
        state: NodeState::Running,
        session_id: Some("wf_r_plan@r0".into()),
        turn_id: Some("t0".into()),
        pending_at: Some(0),
        ..Default::default()
    };
    // approval-gate's record shape: the node's sub-agent holds a call at 600.
    let page = json!({"pending": [{
        "session_id": "sub_1", "turn_id": "t9", "function_call_id": "fc_1",
        "function_id": "shell::run", "kind": "function", "pending_at": 600, "depth": 1,
        "arguments_excerpt": {}, "session_metadata": {"parent_session_id": "wf_r_plan@r0"}
    }]});
    let held = index(page["pending"].as_array().unwrap());
    let none = index(&[]);

    // Past its 1 s deadline for a whole minute of sweeps: never refired while held.
    let mut cp = running();
    for now in [10_000, 30_000, 70_000] {
        assert_eq!(
            sweep_pass(&mut cp, Some(&held), now),
            TimeoutAction::StillWaiting
        );
    }
    assert_eq!((cp.held_since, cp.retries), (Some(600), 0));
    // Released at 80 s: the 400 ms it had left when the hold started remain.
    assert_eq!(
        sweep_pass(&mut cp, Some(&none), 80_000),
        TimeoutAction::StillWaiting
    );
    assert_eq!(
        sweep_pass(&mut cp, Some(&none), 80_400),
        TimeoutAction::Refire { attempt: 1 }
    );

    // list-pending missing: timeouts work as today.
    let mut cp = running();
    assert_eq!(
        sweep_pass(&mut cp, None, 10_000),
        TimeoutAction::Refire { attempt: 1 }
    );
}

// ---------------------------------------------------------------------------
// Test 7b: max_concurrency_drains_fanout_in_waves
// ---------------------------------------------------------------------------

#[test]
fn max_concurrency_drains_fanout_in_waves() {
    let mut def = three_node_def();
    def.max_concurrency = Some(2);
    let mut record = new_record(json!({"topic": "rust"}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Fire(_)
    ));
    complete(
        &mut record,
        &mut results,
        "plan",
        json!({"docs": ["a", "b", "c", "d", "e"]}),
    );

    let mut waves = Vec::new();
    loop {
        match drive_step(&def, &mut record, &results) {
            TickDecision::Fire(uids) if uids == ["synthesize"] => break,
            TickDecision::Fire(uids) => {
                assert!(
                    matches!(drive_step(&def, &mut record, &results), TickDecision::Park),
                    "the cap must hold while a wave runs"
                );
                for uid in &uids {
                    complete(&mut record, &mut results, uid, json!({"summary": uid}));
                }
                waves.push(uids);
            }
            other => panic!("expected Fire, got {other:?}"),
        }
    }
    assert_eq!(
        waves,
        vec![
            vec!["read#0", "read#1"],
            vec!["read#2", "read#3"],
            vec!["read#4"],
        ]
    );
}

// ---------------------------------------------------------------------------
// Test 8: sweep_refire_goes_through_decide
// ---------------------------------------------------------------------------

/// Prevents: the sweep re-firing a timed-out node directly while a required
/// sibling had already failed, keeping a dead run spending tokens.
#[test]
fn sweep_refire_goes_through_decide() {
    use workflow::timeout::{TimeoutAction, mark_refire, timeout_action};

    let def = diamond_def();
    let mut record = new_record(json!({}));
    record.nodes.insert(
        "a".into(),
        NodeCheckpoint {
            state: NodeState::Done,
            ..Default::default()
        },
    );
    let running = |uid: &str| NodeCheckpoint {
        state: NodeState::Running,
        session_id: Some(format!("wf_run_test_{uid}@r0")),
        pending_at: Some(0),
        ..Default::default()
    };
    record.nodes.insert("b".into(), running("b"));
    record.nodes.insert("c".into(), running("c"));

    let cp = record.nodes.get_mut("b").unwrap();
    let TimeoutAction::Refire { attempt } = timeout_action(cp, 1_000, 1, 10_000) else {
        panic!("expected Refire");
    };
    mark_refire(cp, attempt);
    assert_eq!(cp.state, NodeState::Pending, "a refired node is Pending");
    assert_eq!(cp.retries, 1);
    assert_eq!(
        cp.session_id.as_deref(),
        Some("wf_run_test_b@r0"),
        "the old session stays for the tick to stop"
    );

    // The next tick re-fires it through decide.
    match decide(&def, &record) {
        TickDecision::Fire(uids) => assert_eq!(uids, vec!["b".to_string()]),
        other => panic!("expected Fire([b]), got {other:?}"),
    }

    // A required sibling failed: decide finalizes instead of re-firing.
    complete_with_error(&mut record, "c", "boom");
    assert!(matches!(
        decide(&def, &record),
        TickDecision::Finalize(RunStatus::Failed)
    ));
}

// ---------------------------------------------------------------------------
// Test 9: continue_on_error_feeds_null_and_run_completes
// ---------------------------------------------------------------------------

/// Three independent text nodes, all required through an array `output.from`;
/// `y` tolerates failure.
fn independent_def(y_on_error: &str) -> WorkflowDef {
    serde_json::from_value(json!({
        "output": {"from": ["node:x", "node:y", "node:z"]},
        "nodes": {
            "x": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
            "y": {"agent": {"model": "m"}, "input": {"from": "run_input"}, "on_error": y_on_error},
            "z": {"agent": {"model": "m"}, "input": {"from": "run_input"}}
        }
    }))
    .expect("independent def")
}

#[test]
fn continue_on_error_feeds_null_and_run_completes() {
    let def = independent_def("continue");
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    match drive_step(&def, &mut record, &results) {
        TickDecision::Fire(uids) => assert_eq!(uids, vec!["x", "y", "z"]),
        other => panic!("expected Fire([x, y, z]), got {other:?}"),
    }
    complete_with_error(&mut record, "y", "boom");
    assert!(
        matches!(decide(&def, &record), TickDecision::Park),
        "a tolerated failure does not finalize while siblings run"
    );
    complete(&mut record, &mut results, "x", json!("text x"));
    assert!(matches!(decide(&def, &record), TickDecision::Park));
    complete(&mut record, &mut results, "z", json!("text z"));
    assert!(matches!(
        decide(&def, &record),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"x": "text x", "y": null, "z": "text z"})
    );

    // The same failure without `continue` fails the run at once.
    let strict = independent_def("fail");
    let mut record = new_record(json!({}));
    drive_step(&strict, &mut record, &results);
    complete_with_error(&mut record, "y", "boom");
    assert!(matches!(
        decide(&strict, &record),
        TickDecision::Finalize(RunStatus::Failed)
    ));
}

// ---------------------------------------------------------------------------
// Loops: one work/verify group per ticket, then one integration node
// ---------------------------------------------------------------------------

fn ticket_nodes(ticket: &str, max_repeats: u32) -> Value {
    json!({
        format!("{ticket}-work"): {
            "agent": {"profile": "deepwork-impl"},
            "input": {"from": "run_input"},
            "on_error": "continue"
        },
        format!("{ticket}-verify"): {
            "agent": {"profile": "deepwork-adversary", "output": {"type": "json"}},
            "input": {"from": format!("node:{ticket}-work")},
            "depends_on": [format!("{ticket}-work")],
            "loop": {"body": [format!("{ticket}-work")],
                     "while": {"field": "verdict", "equals": "reject"},
                     "max_repeats": max_repeats},
            "on_error": "continue"
        }
    })
}

/// `kan-12` and `kan-13` tickets, each a work → verify loop, read by `integrate`.
fn wave_def(max_repeats: u32) -> WorkflowDef {
    let mut nodes = ticket_nodes("kan-12", max_repeats);
    nodes.as_object_mut().unwrap().extend(
        ticket_nodes("kan-13", max_repeats)
            .as_object()
            .unwrap()
            .clone(),
    );
    nodes["integrate"] = json!({
        "agent": {"model": "m"},
        "input": {"from": ["node:kan-12-verify", "node:kan-13-verify"]},
        "depends_on": ["kan-12-verify", "kan-13-verify"]
    });
    serde_json::from_value(json!({"nodes": nodes, "output": {"from": "node:integrate"}}))
        .expect("wave def")
}

/// One ticket's work → verify loop; the run returns the verdict.
fn ticket_def(max_repeats: u32) -> WorkflowDef {
    serde_json::from_value(json!({
        "nodes": ticket_nodes("kan-12", max_repeats),
        "output": {"from": "node:kan-12-verify"}
    }))
    .expect("ticket def")
}

fn fired(decision: TickDecision) -> Vec<String> {
    match decision {
        TickDecision::Fire(uids) => uids,
        other => panic!("expected Fire, got {other:?}"),
    }
}

#[test]
fn loop_repeats_only_the_rejected_ticket() {
    let def = wave_def(2);
    let mut record = new_record(json!({"wave": "w1"}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-12-work", "kan-13-work"]
    );
    complete(&mut record, &mut results, "kan-12-work", json!("12 done"));
    complete(&mut record, &mut results, "kan-13-work", json!("13 done"));
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-12-verify", "kan-13-verify"]
    );
    complete(
        &mut record,
        &mut results,
        "kan-12-verify",
        json!({"verdict": "pass"}),
    );
    complete(
        &mut record,
        &mut results,
        "kan-13-verify",
        json!({"verdict": "reject"}),
    );

    // Only the rejected ticket repeats; integrate waits for its last pass.
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-13-work#it1"]
    );
    complete(
        &mut record,
        &mut results,
        "kan-13-work#it1",
        json!("13 fixed"),
    );
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-13-verify#it1"]
    );
    complete(
        &mut record,
        &mut results,
        "kan-13-verify#it1",
        json!({"verdict": "pass"}),
    );
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["integrate"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "integrate", &results),
        json!({"kan-12-verify": {"verdict": "pass"}, "kan-13-verify": {"verdict": "pass"}})
    );
    complete(&mut record, &mut results, "integrate", json!("merged"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        record.nodes.keys().collect::<Vec<_>>(),
        vec![
            "integrate",
            "kan-12-verify",
            "kan-12-work",
            "kan-13-verify",
            "kan-13-verify#it1",
            "kan-13-work",
            "kan-13-work#it1"
        ]
    );
}

#[test]
fn loop_exhausted_completes_with_last_verdict() {
    let def = ticket_def(1);
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();

    for (k, uid) in ["", "#it1"].into_iter().enumerate() {
        let work = format!("kan-12-work{uid}");
        let verify = format!("kan-12-verify{uid}");
        assert_eq!(
            fired(drive_step(&def, &mut record, &results)),
            vec![work.clone()]
        );
        complete(&mut record, &mut results, &work, json!(format!("try {k}")));
        assert_eq!(
            fired(drive_step(&def, &mut record, &results)),
            vec![verify.clone()]
        );
        let verdict = json!({"verdict": "reject", "findings": [format!("finding {k}")]});
        complete(&mut record, &mut results, &verify, verdict);
    }

    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert!(!record.nodes.contains_key("kan-12-verify#it2"));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"verdict": "reject", "findings": ["finding 1"]})
    );
}

#[test]
fn loop_resumes_from_serialized_record() {
    let def = ticket_def(2);
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "kan-12-work", json!("try 0"));
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "kan-12-verify",
        json!({"verdict": "reject"}),
    );
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-12-work#it1"]
    );

    // A restart reloads the record and results from state; a duplicate tick adds nothing.
    let mut record: WorkflowRunRecord =
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    let def: WorkflowDef = serde_json::from_value(serde_json::to_value(&def).unwrap()).unwrap();
    let before = record.clone();
    assert!(dag::expand_ready_loops(&def, &mut record, &results).is_empty());
    assert_eq!(record, before);

    complete(&mut record, &mut results, "kan-12-work#it1", json!("try 1"));
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        vec!["kan-12-verify#it1"]
    );
    complete(
        &mut record,
        &mut results,
        "kan-12-verify#it1",
        json!({"verdict": "pass"}),
    );
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"verdict": "pass"})
    );
}

// ---------------------------------------------------------------------------
// Conditional nodes: `when`, the skipped state and `skip_if_read_skipped`
// ---------------------------------------------------------------------------

/// The stored definition of a flat `workflow::start` request, validated.
fn flat_def(request: Value) -> WorkflowDef {
    let req: StartRequest = serde_json::from_value(request).expect("request parses");
    validate_def(&req.definition).expect("definition is valid");
    req.definition
}

fn state_of(record: &WorkflowRunRecord, uid: &str) -> NodeState {
    record.nodes[uid].state
}

/// `triage` rates the risk; `review` runs only on high risk; `report` reads both.
fn risk_gated_def() -> WorkflowDef {
    flat_def(json!({"nodes": {
        "triage": {"task": "Rate the change's risk.", "schema": {"type": "object",
            "properties": {"risk": {"type": "string", "enum": ["low", "high"]}},
            "required": ["risk"]}},
        "review": {"task": "Review the change adversarially.", "reads": "triage",
                   "when": {"field": "triage.risk", "equals": "high"}},
        "report": {"task": "Write the report.", "reads": ["triage", "review"]}
    }}))
}

#[test]
fn risk_gated_review_runs_only_when_risk_is_high() {
    let def = risk_gated_def();
    assert_eq!(def.nodes["review"].depends_on, ["triage"]);

    // High risk: the review runs and the report reads it.
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["triage"]);
    complete(&mut record, &mut results, "triage", json!({"risk": "high"}));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["review"]);
    complete(&mut record, &mut results, "review", json!("2 findings"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["report"]);
    assert_eq!(
        dag::gather_input(&def, &record, "report", &results),
        json!({"triage": {"risk": "high"}, "review": "2 findings"})
    );

    // Low risk: the review is skipped, the report runs on `null`, the run completes.
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["report"]);
    assert_eq!(state_of(&record, "review"), NodeState::Skipped);
    assert_eq!(
        dag::gather_input(&def, &record, "report", &results),
        json!({"triage": {"risk": "low"}, "review": null})
    );
    complete(
        &mut record,
        &mut results,
        "report",
        json!("low risk, no review"),
    );
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert!(
        RunCompletedEvent::from(&record).failed_nodes.is_empty(),
        "a skip is not a failure"
    );
}

#[test]
fn skip_survives_a_restart() {
    let def = risk_gated_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    drive_step(&def, &mut record, &results);

    // A restart reloads the record and definition from state; a duplicate tick adds nothing.
    let mut record: WorkflowRunRecord =
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    let def: WorkflowDef = serde_json::from_value(serde_json::to_value(&def).unwrap()).unwrap();
    assert_eq!(state_of(&record, "review"), NodeState::Skipped);
    let before = record.clone();
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    assert_eq!(record, before);
    complete(&mut record, &mut results, "report", json!("done"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
}

/// `classify` → `fix` if a bug, else `design`; `test_fix` passes a skip of `fix`
/// on, `notes` does not; `join` reads both branches.
fn if_else_def() -> WorkflowDef {
    flat_def(json!({"nodes": {
        "classify": {"task": "Classify the ticket.", "schema": {"type": "object",
            "properties": {"kind": {"type": "string", "enum": ["bug", "feature"]}},
            "required": ["kind"]}},
        "fix": {"task": "Fix the bug.", "reads": "classify",
                "when": {"field": "classify.kind", "equals": "bug"}},
        "design": {"task": "Design the feature.", "reads": "classify",
                   "when": {"field": "classify.kind", "not_equals": "bug"}},
        "test_fix": {"task": "Test the fix.", "reads": "fix", "skip_if_read_skipped": true},
        "notes": {"task": "Note what the fix changed.", "reads": "fix"},
        "join": {"task": "Summarize.", "reads": ["fix", "design", "test_fix"]}
    }, "output": ["join", "notes"]}))
}

#[test]
fn skipped_stage_if_else_and_pass_on() {
    let def = if_else_def();

    // A feature: the fix stage is skipped, and its skip passes to `test_fix` only.
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["classify"]);
    complete(
        &mut record,
        &mut results,
        "classify",
        json!({"kind": "feature"}),
    );
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["design", "notes"]
    );
    assert_eq!(state_of(&record, "fix"), NodeState::Skipped);
    assert_eq!(state_of(&record, "test_fix"), NodeState::Skipped);
    assert_eq!(
        dag::gather_input(&def, &record, "notes", &results),
        Value::Null
    );
    complete(&mut record, &mut results, "design", json!("design doc"));
    complete(&mut record, &mut results, "notes", json!("nothing changed"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["join"]);
    assert_eq!(
        dag::gather_input(&def, &record, "join", &results),
        json!({"fix": null, "design": "design doc", "test_fix": null})
    );
    complete(&mut record, &mut results, "join", json!("summary"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));

    // A bug: exactly the other branch runs.
    let mut record = new_record(json!({}));
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "classify",
        json!({"kind": "bug"}),
    );
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["fix"]);
    assert_eq!(state_of(&record, "design"), NodeState::Skipped);
    complete(&mut record, &mut results, "fix", json!("patched"));
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["notes", "test_fix"]
    );
}

/// `discover` counts the stale files; `plan` runs only when there are some and
/// `apply` passes its skip on.
fn cleanup_def() -> WorkflowDef {
    flat_def(json!({"nodes": {
        "discover": {"task": "Find the stale files.", "schema": {"type": "object",
            "properties": {"count": {"type": "integer"},
                           "files": {"type": "array", "items": {"type": "string"}}},
            "required": ["count", "files"]}},
        "plan": {"task": "Plan the cleanup.", "reads": "discover",
                 "when": {"field": "discover.count", "gt": 0}},
        "apply": {"task": "Apply the plan.", "reads": "plan", "skip_if_read_skipped": true}
    }, "output": "apply"}))
}

#[test]
fn zero_item_discovery_ends_the_run_early() {
    let def = cleanup_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["discover"]);
    complete(
        &mut record,
        &mut results,
        "discover",
        json!({"count": 0, "files": []}),
    );
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(state_of(&record, "plan"), NodeState::Skipped);
    assert_eq!(state_of(&record, "apply"), NodeState::Skipped);
    assert_eq!(dag::gather_output(&def, &record, &results), Value::Null);

    // Some files: the plan runs.
    let mut record = new_record(json!({}));
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "discover",
        json!({"count": 2, "files": ["a", "b"]}),
    );
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["plan"]);
}

// ---------------------------------------------------------------------------
// Function nodes: fp transforms between agents, settled without a session
// ---------------------------------------------------------------------------

/// A flat `workflow::start` request, lowered and validated as start does.
fn start_def(request: Value) -> WorkflowDef {
    let req: StartRequest = serde_json::from_value(request).expect("request parses");
    validate_def(&req.definition).expect("definition validates");
    req.definition
}

/// `drive_step`, then settle each fired function node as the tick does: the
/// call through fp's own dispatcher (its response is `{"value": …}`, as fp
/// registers the transform), checked by `tick::call_outcome` and settled by
/// `tick::settle_call`.
fn drive_calls(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &mut BTreeMap<String, Value>,
) -> TickDecision {
    let decision = drive_step(def, record, results);
    if let TickDecision::Fire(uids) = &decision {
        for uid in uids {
            let Some((function_id, payload)) = tick::call_request(def, record, uid, results) else {
                continue;
            };
            let response = fp::util::apply(&function_id, &payload)
                .expect("an fp transform")
                .map(|value| json!({ "value": value }))
                .map_err(|e| format!("{function_id} failed: {e}"));
            let outcome = tick::call_outcome(def, uid, response);
            if let Ok(value) = &outcome {
                results.insert(uid.clone(), value.clone());
            }
            tick::settle_call(record, uid, outcome.err(), 1);
        }
    }
    decision
}

#[test]
fn a_function_node_drops_the_nulls_of_a_fan_in() {
    let def = start_def(json!({"nodes": {
        "scan": {"task": "Scan.", "fanout": ["a", "b", "c"], "on_error": "continue"},
        "clean": {"reads": "scan", "call": {"function_id": "fp::compact"}}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["scan#0", "scan#1", "scan#2"]
    );
    complete(&mut record, &mut results, "scan#0", json!("found a"));
    complete_with_error(&mut record, "scan#1", "boom");
    complete(&mut record, &mut results, "scan#2", json!("found c"));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["clean"]
    );
    assert_eq!(results["clean"], json!({"value": ["found a", "found c"]}));
    assert_eq!(record.nodes["clean"].state, NodeState::Done);
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
}

#[test]
fn a_function_node_dedupes_findings_by_key() {
    let def = start_def(json!({"nodes": {
        "find": {"task": "Find.", "schema": {"type": "array"}},
        "dedupe": {"reads": "find", "call": {"function_id": "fp::uniqBy", "args": {"path": "/id"}}},
        "fix": {"reads": "dedupe.value", "task": "Fix each finding."}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    let findings = json!([
        {"id": "f1", "text": "first"}, {"id": "f2", "text": "other"}, {"id": "f1", "text": "again"}
    ]);
    complete(&mut record, &mut results, "find", findings);
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["dedupe"]
    );
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["fix"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "fix", &results),
        json!([{"id": "f1", "text": "first"}, {"id": "f2", "text": "other"}])
    );
}

#[test]
fn a_function_node_tallies_a_refuter_vote() {
    let def = start_def(json!({"nodes": {
        "refute": {"task": "Refute the claim.", "fanout": ["r1", "r2", "r3"],
                   "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                              "required": ["verdict"]}},
        "vote": {"reads": "refute", "call": {"function_id": "fp::countBy", "args": {"path": "/verdict"}},
                 "schema": {"type": "object", "required": ["value"]}}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    for (uid, verdict) in [
        ("refute#0", "refuted"),
        ("refute#1", "holds"),
        ("refute#2", "refuted"),
    ] {
        complete(&mut record, &mut results, uid, json!({"verdict": verdict}));
    }
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["vote"]
    );
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"value": {"refuted": 2, "holds": 1}})
    );
}

#[test]
fn a_fanout_runs_over_an_array_flattened_from_another_fanout() {
    let def = start_def(json!({"nodes": {
        "scan": {"task": "List the files of the area.", "fanout": ["src", "docs"],
                 "schema": {"type": "array"}},
        "flat": {"reads": "scan", "call": {"function_id": "fp::flatten"}},
        "each": {"fanout": "flat.value", "task": "Review the file."}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["scan#0", "scan#1"]
    );
    complete(&mut record, &mut results, "scan#0", json!(["a.rs", "b.rs"]));
    complete(&mut record, &mut results, "scan#1", json!(["README.md"]));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["flat"]
    );
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        vec!["each#0", "each#1", "each#2"]
    );
    assert_eq!(
        record.fanout_src["each"],
        vec![json!("a.rs"), json!("b.rs"), json!("README.md")]
    );
}

#[test]
fn a_failed_function_node_follows_on_error() {
    let def_with = |on_error: &str| {
        start_def(json!({"nodes": {
            "pick": {"call": {"function_id": "fp::nth", "args": {"n": 5}}, "on_error": on_error},
            "report": {"reads": "pick", "task": "Report."}
        }, "input": [1, 2]}))
    };

    let strict = def_with("fail");
    let mut record = new_record(json!([1, 2]));
    let mut results = BTreeMap::new();
    assert_eq!(
        fired(drive_calls(&strict, &mut record, &mut results)),
        vec!["pick"]
    );
    let error = record.nodes["pick"].result_error.clone().unwrap();
    assert!(
        error.starts_with("fp::nth failed: nth index 5 is out of bounds"),
        "{error}"
    );
    assert!(matches!(
        drive_calls(&strict, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Failed)
    ));

    let tolerant = def_with("continue");
    let mut record = new_record(json!([1, 2]));
    let mut results = BTreeMap::new();
    drive_calls(&tolerant, &mut record, &mut results);
    assert_eq!(
        fired(drive_calls(&tolerant, &mut record, &mut results)),
        vec!["report"]
    );
    assert_eq!(
        dag::gather_input(&tolerant, &record, "report", &results),
        Value::Null
    );
}

// ---------------------------------------------------------------------------
// Function nodes and conditional nodes together
// ---------------------------------------------------------------------------

/// A JSON schema with a `risk` field to gate on.
fn risk_schema() -> Value {
    json!({"type": "object",
        "properties": {"risk": {"type": "string", "enum": ["low", "high"]}},
        "required": ["risk"]})
}

/// A function node with `when`: false settles Skipped and never calls; true runs.
#[test]
fn a_function_node_gated_by_when() {
    let def = start_def(json!({"nodes": {
        "triage": {"task": "Rate the risk.", "schema": risk_schema()},
        "count": {"reads": "triage", "call": {"function_id": "fp::size"},
                  "when": {"field": "triage.risk", "equals": "high"}}
    }}));
    assert_eq!(def.nodes["count"].depends_on, vec!["triage".to_string()]);

    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["triage"]
    );
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(record.nodes["count"].state, NodeState::Skipped);
    assert!(!results.contains_key("count"), "never called");
    assert_eq!(dag::gather_output(&def, &record, &results), Value::Null);

    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(&mut record, &mut results, "triage", json!({"risk": "high"}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["count"]
    );
    assert_eq!(record.nodes["count"].state, NodeState::Done);
    assert_eq!(results["count"], json!({"value": 1}));
}

/// A function node reading a skipped node is skipped, never called (no transform
/// but fp::getOr takes `null`), and the run completes.
#[test]
fn a_function_node_reading_a_skipped_node_is_skipped() {
    let def = start_def(json!({"nodes": {
        "triage": {"task": "t", "schema": risk_schema()},
        "src": {"task": "t", "when": {"field": "triage.risk", "equals": "high"}},
        "fn": {"reads": "src", "call": {"function_id": "fp::size"}}
    }}));
    assert!(!def.nodes["fn"].skip_if_read_skipped, "implied, not stored");
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    for id in ["src", "fn"] {
        assert_eq!(record.nodes[id].state, NodeState::Skipped, "{id}");
        assert!(!results.contains_key(id), "{id} never ran");
    }
}

/// session (`when` false) -> function -> function, a fanout over the function's
/// value, and session readers: the skip passes down the chain to every function
/// node and to the reader with `skip_if_read_skipped`; a reader without it runs
/// on `null`. With the gate open the whole chain runs.
#[test]
fn a_skip_passes_through_function_nodes_to_their_readers() {
    let def = start_def(json!({"nodes": {
        "triage": {"task": "t", "schema": risk_schema()},
        "find": {"task": "t", "schema": {"type": "array"},
                 "when": {"field": "triage.risk", "equals": "high"}},
        "dedupe": {"reads": "find", "call": {"function_id": "fp::uniqBy", "args": {"path": "/id"}}},
        "count": {"reads": "dedupe.value", "call": {"function_id": "fp::size"}},
        "each": {"task": "t", "fanout": "dedupe.value"},
        "report": {"task": "t", "reads": "count", "skip_if_read_skipped": true},
        "note": {"task": "t", "reads": "dedupe"}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["note"]
    );
    for id in ["find", "dedupe", "count", "each", "report"] {
        assert_eq!(record.nodes[id].state, NodeState::Skipped, "{id}");
        assert!(!results.contains_key(id), "{id} never ran");
    }
    assert_eq!(
        dag::gather_input(&def, &record, "note", &results),
        Value::Null
    );
    complete(&mut record, &mut results, "note", json!("none"));
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));

    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(&mut record, &mut results, "triage", json!({"risk": "high"}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["find"]
    );
    complete(
        &mut record,
        &mut results,
        "find",
        json!([{"id": 1}, {"id": 1}, {"id": 2}]),
    );
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["dedupe"]
    );
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["count", "each#0", "each#1", "note"]
    );
    assert_eq!(results["count"], json!({"value": 2}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["report"]
    );
}

/// A function node of a loop is not skipped (a pass is all or none): it receives
/// the skipped read's `null`, and its transform fails.
#[test]
fn a_function_node_of_a_loop_is_not_skipped() {
    let def = start_def(json!({"nodes": {
        "triage": {"task": "t", "schema": risk_schema()},
        "src": {"task": "t", "schema": {"type": "array"},
                "when": {"field": "triage.risk", "equals": "high"}},
        "trim": {"reads": "src", "call": {"function_id": "fp::compact", "at": "/input"}},
        "check": {"task": "t", "reads": "trim",
                  "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                             "required": ["verdict"]},
                  "loop": {"body": ["trim"], "while": {"field": "verdict", "equals": "fail"},
                           "max_repeats": 2}}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(&mut record, &mut results, "triage", json!({"risk": "low"}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["trim"]
    );
    assert_eq!(record.nodes["src"].state, NodeState::Skipped);
    assert_eq!(record.nodes["trim"].state, NodeState::Failed);
    let error = record.nodes["trim"].result_error.as_deref().unwrap();
    assert!(
        error.contains("compact needs an array value (got null)"),
        "{error}"
    );
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Failed)
    ));
}

/// The README's recipe: three finders fan out in each pass, function nodes dedupe
/// the pass's findings against every earlier pass's, only the fresh ones are
/// verified, and the loop stops when a pass finds nothing new.
#[test]
fn a_loop_finds_in_parallel_until_a_pass_finds_nothing_new() {
    let def = start_def(json!({"nodes": {
        "find": {"fanout": ["security", "performance", "api"],
                 "task": "Find problems from the angle in `input`. \
                          loop_previous.value.known.value lists what earlier passes found.",
                 "schema": {"type": "array"}},
        "flat": {"reads": "find", "call": {"function_id": "fp::flatten", "at": "/input"}},
        "uniq": {"reads": "flat.value",
                 "call": {"function_id": "fp::uniqBy", "args": {"path": "/id"}, "at": "/input"}},
        "prev": {"call": {"function_id": "fp::getOr",
                          "args": {"path": "/loop_previous/value/known/value", "default": []}}},
        "fresh": {"reads": ["uniq.value", "prev.value"],
                  "call": {"function_id": "fp::differenceBy", "args": {"path": "/id"},
                           "at": ["/input/uniq.value", "/input/prev.value"]}},
        "verify": {"fanout": "fresh.value", "task": "Check this finding."},
        "known": {"reads": ["prev.value", "fresh.value"],
                  "call": {"function_id": "fp::flatten",
                           "at": ["/input/prev.value", "/input/fresh.value"]}},
        "count": {"reads": "fresh.value", "call": {"function_id": "fp::size", "at": "/input"}},
        "state": {"reads": ["known", "count", "verify"],
                  "call": {"function_id": "fp::get", "args": {"path": "/input"}},
                  "loop": {"body": ["find", "flat", "uniq", "prev", "fresh", "verify", "known",
                                    "count"],
                           "while": {"field": "value.count.value", "gt": 0}, "max_repeats": 5}}
    }}));
    let ids = |ids: &[&str]| -> Value { ids.iter().map(|id| json!({"id": id})).collect() };
    let finds = |uid: &str| match uid {
        "find#0" => ids(&["a", "b"]),
        "find#1" => ids(&["b", "c"]),
        "find#2" => ids(&["a"]),
        "find#it1#0" => ids(&["a", "d"]),
        "find#it1#1" => ids(&["b"]),
        "find#it1#2" => ids(&["d", "c"]),
        // Pass 2 repeats what earlier passes found.
        _ => ids(&["d", "a"]),
    };
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    let mut sessions = Vec::new();
    let status = loop {
        match drive_calls(&def, &mut record, &mut results) {
            TickDecision::Fire(uids) => {
                // Function nodes settled in the tick; answer the sessions.
                for uid in uids {
                    if record.nodes[&uid].state != NodeState::Running {
                        continue;
                    }
                    let answer = match uid.starts_with("find") {
                        true => finds(&uid),
                        false => json!("checked"),
                    };
                    complete(&mut record, &mut results, &uid, answer);
                    sessions.push(uid);
                }
            }
            TickDecision::Finalize(status) => break status,
            TickDecision::Park => panic!("parked"),
        }
    };
    let failed: Vec<_> = record
        .nodes
        .iter()
        .filter(|(_, cp)| cp.state == NodeState::Failed)
        .map(|(uid, cp)| (uid, &cp.result_error))
        .collect();
    assert_eq!(status, RunStatus::Completed, "{failed:?}");
    assert_eq!(
        sessions,
        [
            "find#0",
            "find#1",
            "find#2",
            "verify#0",
            "verify#1",
            "verify#2",
            "find#it1#0",
            "find#it1#1",
            "find#it1#2",
            "verify#it1#0",
            "find#it2#0",
            "find#it2#1",
            "find#it2#2",
        ]
    );
    assert_eq!(record.fanout_src["verify#it1"], [json!({"id": "d"})]);
    assert!(
        record.fanout_src["verify#it2"].is_empty(),
        "nothing new: no copy"
    );
    assert!(!record.nodes.contains_key("state#it3") && !record.fanout_src.contains_key("find#it3"));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"value": {"known": {"value": ids(&["a", "b", "c", "d"])},
                         "count": {"value": 0}, "verify": []}})
    );
}

/// Ordering: a session node gated on a function node's `{value}`, and a function
/// node gated on another function node's value. The gated node is decided on the
/// tick after the call settles, never in the call's own Fire.
#[test]
fn a_when_on_a_function_nodes_value() {
    let request = |count_schema: Option<Value>| {
        let mut count = json!({"reads": "scan", "call": {"function_id": "fp::size"}});
        if let Some(schema) = count_schema {
            count["schema"] = schema;
        }
        json!({"nodes": {
            "scan": {"task": "t", "schema": {"type": "array"}},
            "count": count,
            "first": {"reads": "scan", "call": {"function_id": "fp::take", "args": {"n": 1}},
                      "when": {"field": "count.value", "gt": 1}},
            "report": {"task": "Report.", "reads": "first",
                       "when": {"field": "count.value", "gt": 0}}
        }})
    };
    let typed = json!({"type": "object",
        "properties": {"value": {"type": "integer"}}, "required": ["value"]});
    for schema in [None, Some(typed)] {
        let def = start_def(request(schema.clone()));
        let mut deps = def.nodes["report"].depends_on.clone();
        deps.sort();
        assert_eq!(deps, ["count", "first"]);

        // Empty scan: count is 0, so both gated nodes skip and the run completes.
        let mut record = new_record(json!({}));
        let mut results = BTreeMap::new();
        drive_calls(&def, &mut record, &mut results);
        complete(&mut record, &mut results, "scan", json!([]));
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["count"]
        );
        assert_eq!(results["count"], json!({"value": 0}));
        assert!(matches!(
            drive_calls(&def, &mut record, &mut results),
            TickDecision::Finalize(RunStatus::Completed)
        ));
        assert_eq!(record.nodes["first"].state, NodeState::Skipped);
        assert_eq!(record.nodes["report"].state, NodeState::Skipped);

        // One item: first skips (gt 1), report runs and reads first's null.
        let mut record = new_record(json!({}));
        let mut results = BTreeMap::new();
        drive_calls(&def, &mut record, &mut results);
        complete(&mut record, &mut results, "scan", json!(["a"]));
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["count"]
        );
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["report"]
        );
        assert_eq!(record.nodes["first"].state, NodeState::Skipped);
        assert_eq!(
            dag::gather_input(&def, &record, "report", &results),
            Value::Null
        );

        // Two items: first runs on the tick after count, report after first.
        let mut record = new_record(json!({}));
        let mut results = BTreeMap::new();
        drive_calls(&def, &mut record, &mut results);
        complete(&mut record, &mut results, "scan", json!(["a", "b"]));
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["count"]
        );
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["first"]
        );
        assert_eq!(results["first"], json!({"value": ["a"]}));
        assert_eq!(
            fired(drive_calls(&def, &mut record, &mut results)),
            ["report"]
        );
        assert_eq!(
            dag::gather_input(&def, &record, "report", &results),
            json!({"value": ["a"]})
        );
    }
}

/// A function node gated on a session node's field, read by a session node that
/// passes the skip on.
#[test]
fn a_function_node_gated_on_a_session_node() {
    let def = start_def(json!({"nodes": {
        "triage": {"task": "t", "schema": {"type": "object",
            "properties": {"risk": {"type": "string", "enum": ["low", "high"]},
                           "items": {"type": "array"}},
            "required": ["risk", "items"]}},
        "dedupe": {"reads": "triage.items", "call": {"function_id": "fp::uniq"},
                   "when": {"field": "triage.risk", "equals": "high"}},
        "report": {"task": "t", "reads": "dedupe", "skip_if_read_skipped": true}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(
        &mut record,
        &mut results,
        "triage",
        json!({"risk": "high", "items": [1, 1, 2]}),
    );
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["dedupe"]
    );
    assert_eq!(results["dedupe"], json!({"value": [1, 2]}));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["report"]
    );

    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_calls(&def, &mut record, &mut results);
    complete(
        &mut record,
        &mut results,
        "triage",
        json!({"risk": "low", "items": [1]}),
    );
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(record.nodes["dedupe"].state, NodeState::Skipped);
    assert_eq!(record.nodes["report"].state, NodeState::Skipped);
}

// ---------------------------------------------------------------------------
// from_run: a new run settles the nodes an earlier run finished, unchanged
// ---------------------------------------------------------------------------

/// `a` (JSON) → `b`; `c` on its own; `d` reads `b` and `c`.
fn reuse_request() -> Value {
    json!({"nodes": {
        "a": {"task": "Plan.", "schema": {"type": "object"}},
        "b": {"task": "Build.", "reads": "a"},
        "c": {"task": "Check."},
        "d": {"task": "Report.", "reads": ["b", "c"]}
    }})
}

fn reuse_def(edit: impl FnOnce(&mut Value)) -> WorkflowDef {
    let mut request = reuse_request();
    edit(&mut request);
    flat_def(request)
}

/// Drives a run of `def` until it ends, each fired uid answering `answer(uid)`
/// (`None` fails it). The ended record, status set, and its results.
fn run_to_end(
    def: &WorkflowDef,
    input: Value,
    answer: impl Fn(&str) -> Option<Value>,
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    let mut record = new_record(input);
    let mut results = BTreeMap::new();
    loop {
        match drive_step(def, &mut record, &results) {
            TickDecision::Fire(uids) => {
                for uid in uids {
                    match answer(&uid) {
                        Some(v) => complete(&mut record, &mut results, &uid, v),
                        None => complete_with_error(&mut record, &uid, "boom"),
                    }
                }
            }
            TickDecision::Finalize(status) => {
                record.status = status;
                return (record, results);
            }
            TickDecision::Park => panic!("parked"),
        }
    }
}

fn answer(uid: &str) -> Option<Value> {
    Some(if uid == "a" {
        json!({"plan": 1})
    } else {
        json!(format!("{uid} out"))
    })
}

/// A new run of `def` started with `from_run` naming `src`.
fn resume(
    def: &WorkflowDef,
    input: Value,
    src_def: &WorkflowDef,
    src: &(WorkflowRunRecord, BTreeMap<String, Value>),
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    resume_read(def, input, &[], src_def, src)
}

/// [`resume`] of a run whose start read these profile digests.
fn resume_read(
    def: &WorkflowDef,
    input: Value,
    digests: &[(&str, &str)],
    src_def: &WorkflowDef,
    (src, src_results): &(WorkflowRunRecord, BTreeMap<String, Value>),
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    let mut record = new_record(input);
    record.run_id = "r_new".into();
    record.profile_digests = digests
        .iter()
        .map(|(profile, digest)| (profile.to_string(), digest.to_string()))
        .collect();
    let results = reuse::reuse_finished(def, &mut record, src_def, src, src_results, 5);
    (record, results)
}

fn reused(record: &WorkflowRunRecord) -> Vec<&str> {
    record
        .nodes
        .iter()
        .filter(|(_, cp)| cp.reused)
        .map(|(uid, _)| uid.as_str())
        .collect()
}

#[test]
fn an_unchanged_request_reuses_every_node_and_completes_at_once() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({"q": 1}), answer);
    assert_eq!(src.0.status, RunStatus::Completed);
    let (mut record, results) = resume(&def, json!({"q": 1}), &def, &src);
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);
    let a = &record.nodes["a"];
    assert_eq!(
        (a.state, a.result_ref.as_deref(), a.finished_at),
        (NodeState::Done, Some("r_new/a"), Some(5))
    );
    assert_eq!((a.session_id.as_ref(), a.pending_at), (None, None));
    assert_eq!(results, src.1);
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(dag::gather_output(&def, &record, &results), json!("d out"));
}

#[test]
fn an_edited_task_reruns_that_node_and_its_readers() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), answer);
    let edited = reuse_def(|r| r["nodes"]["b"]["task"] = json!("Build it again."));
    let (mut record, mut results) = resume(&edited, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "c"]);
    assert_eq!(fired(drive_step(&edited, &mut record, &results)), ["b"]);
    complete(&mut record, &mut results, "b", json!("b v2"));
    assert_eq!(fired(drive_step(&edited, &mut record, &results)), ["d"]);
    complete(&mut record, &mut results, "d", json!("d v2"));
    assert!(matches!(
        drive_step(&edited, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));

    // A run that reused nodes is itself a source: its results are its own.
    record.status = RunStatus::Completed;
    let (again, again_results) = resume(&edited, json!({}), &edited, &(record, results));
    assert_eq!(reused(&again), ["a", "b", "c", "d"]);
    assert_eq!(again_results["b"], json!("b v2"));
}

#[test]
fn an_added_node_runs_alone() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), answer);
    let added = reuse_def(|r| r["nodes"]["e"] = json!({"task": "Extend.", "reads": "a"}));
    let (mut record, results) = resume(&added, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);
    assert_eq!(fired(drive_step(&added, &mut record, &results)), ["e"]);
}

#[test]
fn a_changed_schema_reruns_its_node_and_its_readers_only() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), answer);
    let changed = reuse_def(|r| {
        r["nodes"]["a"]["schema"] =
            json!({"type": "object", "properties": {"plan": {"type": "integer"}}})
    });
    let (mut record, mut results) = resume(&changed, json!({}), &def, &src);
    assert_eq!(reused(&record), ["c"]);
    assert_eq!(fired(drive_step(&changed, &mut record, &results)), ["a"]);
    complete(&mut record, &mut results, "a", json!({"plan": 2}));
    assert_eq!(fired(drive_step(&changed, &mut record, &results)), ["b"]);
    complete(&mut record, &mut results, "b", json!("b v2"));
    assert_eq!(fired(drive_step(&changed, &mut record, &results)), ["d"]);
}

#[test]
fn a_failed_run_resumes_from_its_finished_nodes() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), |uid| answer(uid).filter(|_| uid != "b"));
    assert_eq!(src.0.status, RunStatus::Failed);
    let (mut record, results) = resume(&def, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "c"]);
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["b"]);
}

#[test]
fn a_source_without_digests_reuses_as_before() {
    let def = reuse_def(|r| r["nodes"]["a"]["profile"] = json!("worker"));
    // A source stored by 0.3.17: the key is absent.
    let (src, src_results) = run_to_end(&def, json!({}), answer);
    let stored = serde_json::to_value(&src).unwrap();
    assert!(stored.get("profile_digests").is_none(), "{stored}");
    let src = (serde_json::from_value(stored).unwrap(), src_results);
    let (record, _) = resume_read(
        &def,
        json!({}),
        &[("worker", "0123456789abcdef")],
        &def,
        &src,
    );
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);
    // Nor does a new run that read no digest change anything.
    let (record, _) = resume(&def, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);
}

#[test]
fn acceptance_is_computed_again_in_a_run_that_reuses_nodes() {
    let request = kit_request("synth-checked-one-attempt");
    let def = start_def(request.clone());
    let digests = [
        ("workflow-worker", "1111111111111111"),
        ("workflow-verifier-synth", "2222222222222222"),
    ];
    // The source: the reviewer fails the report that calls the refuted KAN-9 confirmed.
    let (mut src, src_results) = drive_to_end(&def, kit_record(&request), |uid, input| {
        Some(match uid {
            "synth" => claim(
                "KAN-8 confirmed [KAN-8]; KAN-9 confirmed [KAN-9]",
                &["KAN-8", "KAN-9"],
            ),
            _ => review(input),
        })
    });
    assert_eq!(
        src.acceptance.as_ref().unwrap().state,
        AcceptanceState::NotAccepted
    );
    src.profile_digests = digests
        .iter()
        .map(|(p, d)| (p.to_string(), d.to_string()))
        .collect();
    // Whatever the source's record says, a new run never copies it.
    src.acceptance = Some(Acceptance {
        state: AcceptanceState::Accepted,
        unmet: vec![],
        reviewed: None,
    });
    let src = (src, src_results);

    // Every node reused: the verdict is read again from the reused results.
    let (record, results) = resume_read(&def, request["input"].clone(), &digests, &def, &src);
    assert_eq!(
        reused(&record),
        ["cover", "items", "keys", "synth", "synth-check"]
    );
    assert_eq!(record.acceptance, None);
    let (again, _) = drive_from(&def, record, results, |uid, _| {
        panic!("{uid} ran: every node was reused")
    });
    assert_eq!(again.status, RunStatus::Completed);
    let acceptance = again.acceptance.unwrap();
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(
        acceptance.unmet,
        ["synth-check.verdict equals \"pass\": is \"fail\""]
    );

    // The reviewer's profile was edited: only the reviewer runs again, and the
    // new run's own verdict decides.
    let edited = [digests[0], ("workflow-verifier-synth", "3333333333333333")];
    let (record, results) = resume_read(&def, request["input"].clone(), &edited, &def, &src);
    assert_eq!(reused(&record), ["cover", "items", "keys", "synth"]);
    let mut ran = Vec::new();
    let (fixed, _) = drive_from(&def, record, results, |uid, _| {
        ran.push(uid.to_string());
        Some(verdict("pass", &[]))
    });
    assert_eq!(ran, ["synth-check"]);
    let acceptance = fixed.acceptance.unwrap();
    assert_eq!(acceptance.state, AcceptanceState::Accepted);
    let reviewed = acceptance.reviewed.unwrap();
    assert_eq!(
        (reviewed.subject.as_str(), reviewed.reviewer.as_str()),
        ("synth", "synth-check")
    );
    // The subject was reused, so it has no session of this run.
    assert_eq!(reviewed.subject_session, None);
    assert!(reviewed.reviewer_session.is_some());
}

#[test]
fn a_cancelled_run_resumes_from_its_finished_nodes() {
    let def = reuse_def(|_| {});
    let mut src = new_record(json!({}));
    let mut src_results = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut src, &src_results)), ["a", "c"]);
    complete(&mut src, &mut src_results, "a", json!({"plan": 1}));
    // workflow::stop: the tick finalizes Cancelled and cancels the live node.
    src.abort = true;
    assert!(matches!(
        drive_step(&def, &mut src, &src_results),
        TickDecision::Finalize(RunStatus::Cancelled)
    ));
    src.status = RunStatus::Cancelled;
    src.nodes.get_mut("c").unwrap().state = NodeState::Cancelled;

    let (mut record, results) = resume(&def, json!({}), &def, &(src, src_results));
    assert_eq!(reused(&record), ["a"]);
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["b", "c"]);
}

#[test]
fn a_fanout_reruns_only_its_unfinished_copies() {
    let def = flat_def(json!({"nodes": {
        "read": {"task": "Read.", "fanout": ["x", "y", "z"]},
        "sum": {"task": "Sum.", "reads": "read"}
    }}));
    let src = run_to_end(&def, json!({}), |uid| {
        (uid != "read#2").then(|| json!(format!("{uid} out")))
    });
    assert_eq!(src.0.status, RunStatus::Failed);
    let (mut record, mut results) = resume(&def, json!({}), &def, &src);
    assert_eq!(reused(&record), ["read#0", "read#1"]);
    assert_eq!(
        record.fanout_src["read"],
        [json!("x"), json!("y"), json!("z")]
    );
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["read#2"]);
    complete(&mut record, &mut results, "read#2", json!("read#2 out"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["sum"]);
    assert_eq!(
        dag::gather_input(&def, &record, "sum", &results),
        json!(["read#0 out", "read#1 out", "read#2 out"])
    );

    // A changed list reruns every copy.
    let changed = flat_def(json!({"nodes": {
        "read": {"task": "Read.", "fanout": ["x", "y", "w"]},
        "sum": {"task": "Sum.", "reads": "read"}
    }}));
    let (record, _) = resume(&changed, json!({}), &def, &src);
    assert!(reused(&record).is_empty());
    assert!(record.fanout_src.is_empty(), "the tick expands it afresh");

    // A source whose expansion failed or was skipped has no copies to give.
    let mut failed = src.clone();
    failed.0.nodes.insert(
        "read".into(),
        NodeCheckpoint {
            state: NodeState::Failed,
            ..Default::default()
        },
    );
    let (record, _) = resume(&def, json!({}), &def, &failed);
    assert!(record.nodes.is_empty() && record.fanout_src.is_empty());
}

#[test]
fn a_changed_input_reruns_the_nodes_that_receive_it() {
    let def = flat_def(json!({"nodes": {
        "a": {"task": "Plan."},
        "k": {"task": "Keep.", "fanout": ["x"]},
        "d": {"task": "Report.", "reads": ["a", "k"]}
    }}));
    let src = run_to_end(&def, json!({"q": 1}), answer);
    let (mut record, results) = resume(&def, json!({"q": 2}), &def, &src);
    assert_eq!(reused(&record), ["k#0"]);
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["a"]);
}

#[test]
fn nodes_of_a_loop_and_their_readers_run_again() {
    let mut def = wave_def(1);
    def.nodes.insert(
        "solo".into(),
        serde_json::from_value(json!({"agent": {"model": "m"}, "input": {"from": "run_input"}}))
            .unwrap(),
    );
    let src = run_to_end(&def, json!({}), |uid| {
        Some(match uid.contains("verify") {
            true => json!({"verdict": "pass"}),
            false => json!("ok"),
        })
    });
    assert_eq!(src.0.status, RunStatus::Completed);
    let (mut record, results) = resume(&def, json!({}), &def, &src);
    assert_eq!(reused(&record), ["solo"]);
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["kan-12-work", "kan-13-work"]
    );
}

/// `find` fans out over three angles in each pass of `judge`'s loop.
fn fanout_loop_def() -> WorkflowDef {
    flat_def(json!({"nodes": {
        "find": {"task": "Find problems from this angle.", "fanout": ["security", "perf", "api"]},
        "judge": {"task": "Judge the findings.", "reads": "find",
                  "schema": {"type": "object", "properties": {"again": {"type": "boolean"}},
                             "required": ["again"]},
                  "loop": {"body": ["find"], "while": {"field": "again", "is": true},
                           "max_repeats": 3}}
    }}))
}

#[test]
fn a_loop_pass_fans_out_through_pause_restart_and_skip() {
    let def = fanout_loop_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["find#0", "find#1", "find#2"]
    );
    for uid in ["find#0", "find#1", "find#2"] {
        complete(
            &mut record,
            &mut results,
            uid,
            json!(format!("{uid} found")),
        );
    }
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["judge"]);
    complete(&mut record, &mut results, "judge", json!({"again": true}));

    // Paused: pass 1 expands, but none of its copies starts.
    record.paused = true;
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    assert_eq!(record.fanout_src["find#it1"].len(), 3);
    assert_eq!(state_of(&record, "find#it1#2"), NodeState::Pending);

    // A restart reloads the record; the next tick adds nothing.
    let mut record: WorkflowRunRecord =
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    let before = record.clone();
    dag::materialize(&def, &mut record, &results);
    assert_eq!(record, before);

    record.paused = false;
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["find#it1#0", "find#it1#1", "find#it1#2"]
    );
    let skipped = skip_targets(&def, &record, "find#it1#1").unwrap();
    assert_eq!(skipped, ["find#it1#1"]);
    apply_skip(&def, &mut record, &skipped);
    complete(&mut record, &mut results, "find#it1#0", json!("more"));
    complete(&mut record, &mut results, "find#it1#2", json!("again"));
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["judge#it1"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "judge#it1", &results),
        json!(["more", null, "again"])
    );

    // A skipped copy ends the loop after its pass, though `again` still holds.
    complete(
        &mut record,
        &mut results,
        "judge#it1",
        json!({"again": true}),
    );
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert!(!record.nodes.contains_key("judge#it2"));

    // `from_run` never reuses a node of a loop, a body fanout included.
    let src = run_to_end(&def, json!({}), |uid| {
        Some(match uid.starts_with("judge") {
            true => json!({"again": false}),
            false => json!("ok"),
        })
    });
    assert_eq!(src.0.status, RunStatus::Completed);
    let (mut record, results) = resume(&def, json!({}), &def, &src);
    assert!(reused(&record).is_empty());
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["find#0", "find#1", "find#2"]
    );
}

#[test]
fn display_and_retry_fields_may_change() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), answer);
    let relabelled = reuse_def(|r| {
        r["nodes"]["b"].as_object_mut().unwrap().extend(
            json!({"label": "Build", "phase": "p", "timeout_ms": 60_000, "retries": 0,
                   "read_only": true, "on_error": "continue"})
            .as_object()
            .unwrap()
            .clone(),
        )
    });
    let (record, _) = resume(&relabelled, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);

    // Another caller folder changes where every node runs: nothing is reused.
    let mut record = new_record(json!({}));
    record.caller_fs_root = Some("/elsewhere".into());
    assert!(reuse::reuse_finished(&def, &mut record, &def, &src.0, &src.1, 5).is_empty());
}

#[test]
fn a_skipped_node_is_skipped_again_and_its_readers_are_reused() {
    // `risk_gated_def`, with a gated fanout and its reader.
    let gated = |review_on: &str| {
        flat_def(json!({"nodes": {
            "triage": {"task": "Rate the change's risk.", "schema": {"type": "object",
                "properties": {"risk": {"type": "string", "enum": ["low", "high"]}},
                "required": ["risk"]}},
            "review": {"task": "Review the change adversarially.", "reads": "triage",
                       "when": {"field": "triage.risk", "equals": review_on}},
            "report": {"task": "Write the report.", "reads": ["triage", "review"]},
            "fan": {"task": "Probe.", "fanout": ["x", "y"],
                    "when": {"field": "triage.risk", "equals": "high"}},
            "sum": {"task": "Sum.", "reads": "fan"}
        }}))
    };
    let def = gated("high");
    let src = run_to_end(&def, json!({}), |uid| {
        Some(match uid {
            "triage" => json!({"risk": "low"}),
            _ => json!(format!("{uid} out")),
        })
    });
    assert_eq!(state_of(&src.0, "review"), NodeState::Skipped);
    assert_eq!(state_of(&src.0, "fan"), NodeState::Skipped);
    let (mut record, results) = resume(&def, json!({}), &def, &src);
    assert_eq!(reused(&record), ["report", "sum", "triage"]);
    assert_eq!(state_of(&record, "review"), NodeState::Skipped);
    assert_eq!(state_of(&record, "fan"), NodeState::Skipped);
    assert_eq!(record.fanout_src["fan"], Vec::<Value>::new());
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));

    // A changed gate decides again, and its reader runs.
    let regated = gated("low");
    let (mut record, results) = resume(&regated, json!({}), &def, &src);
    assert_eq!(reused(&record), ["sum", "triage"]);
    assert!(!record.nodes.contains_key("review"));
    assert_eq!(
        fired(drive_step(&regated, &mut record, &results)),
        ["review"]
    );
}

#[test]
fn a_changed_function_policy_reruns_the_nodes_it_reaches() {
    let def = reuse_def(|_| {});
    let src = run_to_end(&def, json!({}), answer);
    // `default_functions` is the policy of every node without its own.
    let widened = reuse_def(|r| r["default_functions"] = json!(["*"]));
    let (record, _) = resume(&widened, json!({}), &def, &src);
    assert!(reused(&record).is_empty());
    // A node's own `functions`: that node and its readers.
    let own = reuse_def(|r| r["nodes"]["c"]["functions"] = json!(["shell::*"]));
    let (record, _) = resume(&own, json!({}), &def, &src);
    assert_eq!(reused(&record), ["a", "b"]);
    // The same policy in another form changes nothing.
    let src_own = run_to_end(&own, json!({}), answer);
    let object = reuse_def(|r| r["nodes"]["c"]["functions"] = json!({"allow": ["shell::*"]}));
    let (record, _) = resume(&object, json!({}), &own, &src_own);
    assert_eq!(reused(&record), ["a", "b", "c", "d"]);
}

#[test]
fn a_node_that_was_in_a_loop_runs_again_outside_it() {
    let def = wave_def(1);
    let src = run_to_end(&def, json!({}), |uid| {
        Some(match uid.contains("verify") {
            true => json!({"verdict": "pass"}),
            false => json!("ok"),
        })
    });
    assert_eq!(state_of(&src.0, "kan-12-work"), NodeState::Done);
    let mut unlooped = wave_def(1);
    unlooped.nodes.get_mut("kan-12-verify").unwrap().loop_spec = None;
    assert_eq!(unlooped.nodes["kan-12-work"], def.nodes["kan-12-work"]);
    let (record, _) = resume(&unlooped, json!({}), &def, &src);
    assert!(reused(&record).is_empty());
}

// ---------------------------------------------------------------------------
// workflow::pause / resume / skip
// ---------------------------------------------------------------------------

/// `a` → `b`, `b` the output.
fn chain_def() -> WorkflowDef {
    flat_def(json!({"nodes": {
        "a": {"task": "a"},
        "b": {"task": "b", "reads": "a"}
    }}))
}

/// Pending `uid` at attempt `retries`, holding attempt 0's session: the attempt's
/// own reservation at 0, a refire's old session above it.
fn attempt(uid: &str, retries: u32) -> NodeCheckpoint {
    NodeCheckpoint {
        state: NodeState::Pending,
        session_id: Some(workflow::ids::attempt_session_id("run_test", uid, 0)),
        retries,
        ..Default::default()
    }
}

#[test]
fn pause_holds_the_frontier() {
    let def = chain_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["a"]);

    // Paused: `a` finishes and settles, `b` does not start.
    record.paused = true;
    complete(&mut record, &mut results, "a", json!("a done"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    // A reserved attempt still goes out (its probe or send retry); a refire waits.
    record.nodes.insert("b".into(), attempt("b", 0));
    assert_eq!(fired(decide(&def, &record)), ["b"]);
    record.nodes.insert("b".into(), attempt("b", 1));
    assert!(matches!(decide(&def, &record), TickDecision::Park));

    // Resumed: `b` starts.
    record.paused = false;
    assert_eq!(fired(decide(&def, &record)), ["b"]);

    // A paused run still finalizes, and a stop still wins.
    record.paused = true;
    complete(&mut record, &mut results, "b", json!("b done"));
    assert!(matches!(
        decide(&def, &record),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    record.nodes.remove("b");
    record.abort = true;
    assert!(matches!(
        decide(&def, &record),
        TickDecision::Finalize(RunStatus::Cancelled)
    ));
}

#[test]
fn skip_lets_the_run_complete_with_null() {
    let def = independent_def("fail");
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["x", "y", "z"]
    );

    // Skipped whatever its `on_error`: the run does not fail.
    let uids = skip_targets(&def, &record, "y").unwrap();
    assert_eq!(uids, ["y"]);
    assert_eq!(apply_skip(&def, &mut record, &uids), ["wf_run_test_y"]);
    assert!(!record.nodes["y"].is_live());
    assert_eq!(state_of(&record, "y"), NodeState::Skipped);
    assert!(matches!(decide(&def, &record), TickDecision::Park));

    complete(&mut record, &mut results, "x", json!("text x"));
    complete(&mut record, &mut results, "z", json!("text z"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!({"x": "text x", "y": null, "z": "text z"})
    );
    assert!(RunCompletedEvent::from(&record).failed_nodes.is_empty());
}

#[test]
fn skip_of_an_unstarted_node_feeds_null_downstream() {
    let chain = |flag: bool| {
        flat_def(json!({"nodes": {
            "a": {"task": "a"},
            "b": {"task": "b", "reads": "a"},
            "c": {"task": "c", "reads": "b", "skip_if_read_skipped": flag}
        }}))
    };
    let def = chain(false);
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["a"]);
    let uids = skip_targets(&def, &record, "b").unwrap();
    assert!(
        apply_skip(&def, &mut record, &uids).is_empty(),
        "no session to stop"
    );
    // Settled: its reader runs on `null` without waiting for `a`.
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["c"]);
    assert_eq!(dag::gather_input(&def, &record, "c", &results), Value::Null);
    complete(&mut record, &mut results, "c", json!("c done"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    complete(&mut record, &mut results, "a", json!("a done"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));

    // A reader that passes a skip on is skipped too.
    let def = chain(true);
    let mut record = new_record(json!({}));
    drive_step(&def, &mut record, &results);
    let uids = skip_targets(&def, &record, "b").unwrap();
    apply_skip(&def, &mut record, &uids);
    drive_step(&def, &mut record, &results);
    assert_eq!(state_of(&record, "c"), NodeState::Skipped);
}

#[test]
fn skip_of_a_fanout_copy_or_the_whole_fanout() {
    let def = three_node_def();
    let plan = json!({"docs": ["a", "b", "c"]});

    // One copy: the reader gets `null` at its position.
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "plan", plan.clone());
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["read#0", "read#1", "read#2"]
    );
    let uids = skip_targets(&def, &record, "read#1").unwrap();
    assert_eq!(apply_skip(&def, &mut record, &uids), ["wf_run_test_read#1"]);
    complete(&mut record, &mut results, "read#0", json!("r0"));
    complete(&mut record, &mut results, "read#2", json!("r2"));
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["synthesize"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "synthesize", &results),
        json!(["r0", null, "r2"])
    );

    // The bare id after expansion: every copy not yet ended.
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "plan", plan);
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "read#0", json!("r0"));
    let uids = skip_targets(&def, &record, "read").unwrap();
    assert_eq!(uids, ["read#1", "read#2"]);
    assert_eq!(apply_skip(&def, &mut record, &uids).len(), 2);
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["synthesize"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "synthesize", &results),
        json!(["r0", null, null])
    );

    // The bare id before expansion: the whole fanout, as a skipped one.
    let mut record = new_record(json!({}));
    let results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    let uids = skip_targets(&def, &record, "read").unwrap();
    assert_eq!(uids, ["read"]);
    assert!(apply_skip(&def, &mut record, &uids).is_empty());
    assert_eq!(state_of(&record, "read"), NodeState::Skipped);
    assert_eq!(record.fanout_src["read"], Vec::<Value>::new());
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["synthesize"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "synthesize", &results),
        Value::Null
    );
    assert_eq!(
        skip_targets(&def, &record, "read").unwrap_err(),
        "node 'read' has already finished (skipped)"
    );
}

#[test]
fn skip_in_a_loop_ends_it_after_that_pass() {
    let def = ticket_def(2);
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "kan-12-work", json!("try 0"));
    drive_step(&def, &mut record, &results);
    let reject = json!({"verdict": "reject"});
    complete(&mut record, &mut results, "kan-12-verify", reject.clone());
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["kan-12-work#it1"]
    );

    // The bare id is the last pass.
    let uids = skip_targets(&def, &record, "kan-12-work").unwrap();
    assert_eq!(uids, ["kan-12-work#it1"]);
    apply_skip(&def, &mut record, &uids);
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["kan-12-verify#it1"]
    );
    complete(&mut record, &mut results, "kan-12-verify#it1", reject);
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert!(!record.nodes.contains_key("kan-12-work#it2"));
    assert_eq!(
        skip_targets(&def, &record, "kan-12-work#it0").unwrap_err(),
        "node 'kan-12-work' has already finished (done)"
    );
}

#[test]
fn skip_refuses_what_it_cannot_skip() {
    let def = three_node_def();
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "plan", json!({"docs": ["a"]}));
    drive_step(&def, &mut record, &results);
    let refused =
        |record: &WorkflowRunRecord, node: &str| skip_targets(&def, record, node).unwrap_err();
    assert_eq!(
        refused(&record, "nope"),
        "run 'run_test' has no node 'nope'"
    );
    assert_eq!(
        refused(&record, "plan#3"),
        "run 'run_test' has no node 'plan#3'"
    );
    assert_eq!(
        refused(&record, "plan#it1"),
        "run 'run_test' has no node 'plan#it1'"
    );
    assert_eq!(
        refused(&record, "read#9"),
        "run 'run_test' has no node 'read#9'"
    );
    assert_eq!(
        refused(&record, "plan"),
        "node 'plan' has already finished (done)"
    );
    complete(&mut record, &mut results, "read#0", json!("r0"));
    assert_eq!(
        refused(&record, "read"),
        "fanout 'read' has no unfinished copy"
    );
    assert_eq!(
        refused(&record, "read#0"),
        "node 'read#0' has already finished (done)"
    );
}

/// A fanout copy whose turn ended on the run budget (MOT-6023) ends a capped
/// run at once, even when its node tolerates failures; without a ceiling the
/// same failure is tolerated and the run waits for the other copy.
#[test]
fn a_budget_failure_ends_a_capped_run() {
    let mut def = three_node_def();
    def.nodes.get_mut("read").unwrap().on_error = workflow::types::OnError::Continue;
    let mut record = new_record(json!({"topic": "rust"}));
    record.budget = Some(workflow::budget::RunBudget {
        max_total_tokens: Some(1000),
        ..Default::default()
    });
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "plan",
        json!({"docs": ["x", "y"]}),
    );
    let fired = drive_step(&def, &mut record, &results);
    assert!(matches!(&fired, TickDecision::Fire(u) if u == &["read#0", "read#1"]));

    let cp = record.nodes.get_mut("read#0").unwrap();
    cp.state = NodeState::Failed;
    cp.result_error = Some(format!(
        "{}generation requires up to 600 tokens, but only 400 remain in the shared \
         1000-token budget",
        workflow::budget::EXCEEDED_PREFIX
    ));
    assert!(matches!(
        decide(&def, &record),
        TickDecision::Finalize(RunStatus::Failed)
    ));
    record.budget = None;
    assert!(matches!(decide(&def, &record), TickDecision::Park));
}

/// A node `workflow::skip` skipped is a person's choice, not a decision of its
/// definition and inputs as a `when` skip is: a run started with `from_run`
/// runs it again, with its readers, whether the skip came before it started,
/// while it ran, or on a whole fanout.
#[test]
fn a_node_skipped_by_workflow_skip_runs_again() {
    let def = reuse_def(|_| {});
    let mut src = new_record(json!({}));
    let mut src_results = BTreeMap::new();
    assert_eq!(fired(drive_step(&def, &mut src, &src_results)), ["a", "c"]);
    // `b` has not started, `c` runs: neither leaves a session to tell them apart.
    for node in ["b", "c"] {
        let uids = skip_targets(&def, &src, node).unwrap();
        apply_skip(&def, &mut src, &uids);
    }
    complete(&mut src, &mut src_results, "a", json!({"plan": 1}));
    assert_eq!(fired(drive_step(&def, &mut src, &src_results)), ["d"]);
    complete(&mut src, &mut src_results, "d", json!("d out"));
    assert!(matches!(
        drive_step(&def, &mut src, &src_results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    src.status = RunStatus::Completed;
    let (mut record, results) = resume(&def, json!({}), &def, &(src, src_results));
    assert_eq!(reused(&record), ["a"]);
    for uid in ["b", "c", "d"] {
        assert!(!record.nodes.contains_key(uid), "{uid}: {:?}", record.nodes);
    }
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["b", "c"]);

    // A fanout skipped whole before it expanded expands afresh.
    let def = three_node_def();
    let mut src = new_record(json!({}));
    let mut src_results = BTreeMap::new();
    drive_step(&def, &mut src, &src_results);
    let uids = skip_targets(&def, &src, "read").unwrap();
    apply_skip(&def, &mut src, &uids);
    complete(&mut src, &mut src_results, "plan", json!({"docs": ["x"]}));
    assert_eq!(
        fired(drive_step(&def, &mut src, &src_results)),
        ["synthesize"]
    );
    complete(&mut src, &mut src_results, "synthesize", json!("s out"));
    src.status = RunStatus::Completed;
    let (mut record, results) = resume(&def, json!({}), &def, &(src, src_results));
    assert_eq!(reused(&record), ["plan"]);
    assert!(!record.nodes.contains_key("read") && record.fanout_src.is_empty());
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["read#0"]);
}

// ---------------------------------------------------------------------------
// A fanout that follows another item by item (MOT-6016)
// ---------------------------------------------------------------------------

/// `read` over ten files, `verify` follows `read`, `fix` follows `verify`; `edit`
/// changes the request first.
fn stages_def(edit: impl FnOnce(&mut Value)) -> WorkflowDef {
    let files: Vec<String> = (0..10).map(|i| format!("f{i}.rs")).collect();
    let mut request = json!({"nodes": {
        "read": {"task": "Read the file. List its bugs.", "fanout": files},
        "verify": {"task": "Check the bugs in `fanout_item`.", "fanout": "read"},
        "fix": {"task": "Fix the bugs in `fanout_item`.", "fanout": "verify"}
    }});
    edit(&mut request);
    flat_def(request)
}

fn copies(stage: &str, items: impl IntoIterator<Item = usize>) -> Vec<String> {
    items.into_iter().map(|i| format!("{stage}#{i}")).collect()
}

#[test]
fn three_stages_over_ten_items_advance_item_by_item() {
    let def = stages_def(|_| {});
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        copies("read", 0..10)
    );

    // One item runs ahead: it reaches stage 3 while the others are still in stage 1.
    complete(&mut record, &mut results, "read#3", json!("read#3 out"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["verify#3"]);
    complete(&mut record, &mut results, "verify#3", json!("verify#3 out"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["fix#3"]);
    assert_eq!(state_of(&record, "fix#3"), NodeState::Running);
    assert_eq!(state_of(&record, "read#0"), NodeState::Running);

    // Uneven order; each step fires exactly the next stage of the items just finished,
    // the later stage first.
    let schedule: [(&[&str], &[&str]); 10] = [
        (&["read#9"], &["verify#9"]),
        (&["read#0"], &["verify#0"]),
        (&["verify#9", "fix#3"], &["fix#9"]),
        (&["read#5"], &["verify#5"]),
        (&["verify#0", "verify#5"], &["fix#0", "fix#5"]),
        (
            &["read#1", "read#2", "read#4"],
            &["verify#1", "verify#2", "verify#4"],
        ),
        (&["fix#9", "verify#2", "read#7"], &["fix#2", "verify#7"]),
        (&["read#6", "read#8", "fix#0"], &["verify#6", "verify#8"]),
        (
            &["verify#1", "verify#4", "verify#6", "verify#7", "verify#8"],
            &["fix#1", "fix#4", "fix#6", "fix#7", "fix#8"],
        ),
        (&["fix#1", "fix#2", "fix#4", "fix#5", "fix#6", "fix#7"], &[]),
    ];
    for (done, next) in schedule {
        for uid in done {
            complete(&mut record, &mut results, uid, json!(format!("{uid} out")));
        }
        match drive_step(&def, &mut record, &results) {
            TickDecision::Park if next.is_empty() => {}
            decision => assert_eq!(fired(decision), next, "after {done:?}"),
        }
    }

    complete(&mut record, &mut results, "fix#8", json!("fix#8 out"));
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    let fixes: Vec<String> = copies("fix", 0..10)
        .iter()
        .map(|uid| format!("{uid} out"))
        .collect();
    assert_eq!(dag::gather_output(&def, &record, &results), json!(fixes));
    assert_eq!(record.nodes.len(), 30);
}

#[test]
fn a_failed_copy_skips_its_later_stages() {
    let def = stages_def(|_| {});
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete_with_error(&mut record, "read#4", "boom");
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    for uid in ["verify#4", "fix#4"] {
        let cp = &record.nodes[uid];
        assert_eq!(cp.state, NodeState::Skipped, "{uid}");
        assert!(
            cp.session_id.is_none() && !cp.manual_skip,
            "{uid}: never fired"
        );
    }

    let others = || (0..10).filter(|i| *i != 4);
    for uid in copies("read", others()) {
        complete(&mut record, &mut results, &uid, json!(format!("{uid} out")));
    }
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        copies("verify", others())
    );
    complete_with_error(&mut record, "verify#2", "boom");
    for uid in copies("verify", others().filter(|i| *i != 2)) {
        complete(&mut record, &mut results, &uid, json!(format!("{uid} out")));
    }
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        copies("fix", others().filter(|i| *i != 2))
    );
    assert_eq!(state_of(&record, "fix#2"), NodeState::Skipped);
    for uid in copies("fix", others().filter(|i| *i != 2)) {
        complete(&mut record, &mut results, &uid, json!(uid));
    }
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!([
            "fix#0", "fix#1", null, "fix#3", null, "fix#5", "fix#6", "fix#7", "fix#8", "fix#9"
        ])
    );
    let failed: Vec<&str> = record
        .nodes
        .iter()
        .filter(|(_, cp)| cp.result_error.is_some())
        .map(|(uid, _)| uid.as_str())
        .collect();
    assert_eq!(failed, ["read#4", "verify#2"]);

    // A stage that says "fail" fails the run on its first failed copy.
    let def = stages_def(|r| r["nodes"]["read"]["on_error"] = json!("fail"));
    let mut record = new_record(json!({}));
    drive_step(&def, &mut record, &results);
    complete_with_error(&mut record, "read#4", "boom");
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Finalize(RunStatus::Failed)
    ));
    assert_eq!(state_of(&record, "verify#4"), NodeState::Pending);
}

#[test]
fn a_freed_slot_goes_to_the_later_stage() {
    // Node-id order would start `a#2` before `b#0`.
    let def = flat_def(json!({"nodes": {
        "a": {"task": "Find the bugs.", "fanout": ["w", "x", "y", "z"]},
        "b": {"task": "Check the bugs in `fanout_item`.", "fanout": "a"}
    }, "max_concurrency": 2}));
    let mut record = new_record(json!({}));
    let mut results: BTreeMap<String, Value> = BTreeMap::new();
    assert_eq!(
        fired(drive_step(&def, &mut record, &results)),
        ["a#0", "a#1"]
    );
    complete(&mut record, &mut results, "a#0", json!("a#0 out"));
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["b#0"]);
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
}

#[test]
fn skip_of_a_source_copy_skips_its_followers() {
    let def = flat_def(json!({"nodes": {
        "read": {"task": "Read.", "fanout": ["a", "b", "c"]},
        "verify": {"task": "Verify.", "fanout": "read"}
    }}));
    let mut record = new_record(json!({}));
    let results: BTreeMap<String, Value> = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    let uids = skip_targets(&def, &record, "read#1").unwrap();
    assert_eq!(apply_skip(&def, &mut record, &uids), ["wf_run_test_read#1"]);
    assert!(matches!(
        drive_step(&def, &mut record, &results),
        TickDecision::Park
    ));
    assert_eq!(state_of(&record, "verify#1"), NodeState::Skipped);
    assert!(!record.nodes["verify#1"].manual_skip);
    // A copy still waiting for its source copy can be skipped by hand.
    assert_eq!(
        skip_targets(&def, &record, "verify#2").unwrap(),
        ["verify#2"]
    );
}

#[test]
fn a_function_node_follows_item_by_item() {
    let def = start_def(json!({"nodes": {
        "scan": {"task": "List the files of the area.", "fanout": ["src", "docs"],
                 "schema": {"type": "array"}},
        "count": {"fanout": "scan", "call": {"function_id": "fp::size", "at": "/fanout_item"}}
    }}));
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["scan#0", "scan#1"]
    );
    complete(&mut record, &mut results, "scan#1", json!(["README.md"]));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["count#1"]
    );
    assert_eq!(results["count#1"], json!({"value": 1}));
    assert_eq!(state_of(&record, "count#0"), NodeState::Pending);
    complete(&mut record, &mut results, "scan#0", json!(["a.rs", "b.rs"]));
    assert_eq!(
        fired(drive_calls(&def, &mut record, &mut results)),
        ["count#0"]
    );
    assert!(matches!(
        drive_calls(&def, &mut record, &mut results),
        TickDecision::Finalize(RunStatus::Completed)
    ));
    assert_eq!(
        dag::gather_output(&def, &record, &results),
        json!([{"value": 2}, {"value": 1}])
    );
}

// ---------------------------------------------------------------------------
// Acceptance and loop ends: the kit's synthesis requests, driven with scripted
// answers and real fp calls
// ---------------------------------------------------------------------------

/// The kit's request `name` from tests/fixtures/kit_requests.json.
fn kit_request(name: &str) -> Value {
    let file: Value = serde_json::from_str(include_str!("fixtures/kit_requests.json"))
        .expect("kit_requests.json parses");
    let request = file["requests"][name].clone();
    assert!(request.is_object(), "no kit request {name}");
    request
}

/// A run record of `request`'s `input`.
fn kit_record(request: &Value) -> WorkflowRunRecord {
    new_record(request["input"].clone())
}

/// Drives `record` of `def` until it ends, as the tick does: function nodes run
/// through fp, each session node answers `answer(uid, the input it reads)`
/// (`None` fails it), and the end sets the status and writes `loop_ends` and
/// `acceptance` as finalize does.
fn drive_to_end(
    def: &WorkflowDef,
    record: WorkflowRunRecord,
    answer: impl FnMut(&str, &Value) -> Option<Value>,
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    drive_from(def, record, BTreeMap::new(), answer)
}

/// [`drive_to_end`] from the results the record already has (a resume).
fn drive_from(
    def: &WorkflowDef,
    mut record: WorkflowRunRecord,
    mut results: BTreeMap<String, Value>,
    mut answer: impl FnMut(&str, &Value) -> Option<Value>,
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    loop {
        match drive_calls(def, &mut record, &mut results) {
            TickDecision::Fire(uids) => {
                let sessions: Vec<String> = uids
                    .into_iter()
                    .filter(|uid| record.nodes[uid].state == NodeState::Running)
                    .collect();
                for uid in sessions {
                    let input = dag::gather_input(def, &record, &uid, &results);
                    match answer(&uid, &input) {
                        Some(v) => complete(&mut record, &mut results, &uid, v),
                        None => complete_with_error(&mut record, &uid, "boom"),
                    }
                }
            }
            TickDecision::Finalize(status) => {
                record.status = status;
                tick::record_outcome(def, &mut record, &results);
                return (record, results);
            }
            TickDecision::Park => panic!("parked"),
        }
    }
}

/// A WORK claim whose report is `report`, citing `evidence`.
fn claim(report: &str, evidence: &[&str]) -> Value {
    json!({"status": "done", "summary": "report written", "result": report,
           "evidence": evidence, "new_items": [], "loose_ends": []})
}

fn verdict(verdict: &str, reasons: &[&str]) -> Value {
    json!({"verdict": verdict, "reasons": reasons, "checks": []})
}

/// A scripted reviewer: it fails a report that calls an item confirmed whose
/// result says it was refuted, and passes it otherwise.
fn review(input: &Value) -> Value {
    let report = input["synth"]["result"].as_str().unwrap_or_default();
    let reasons: Vec<String> = input["items.value"]
        .as_array()
        .expect("the items")
        .iter()
        .filter(|item| item["result"].as_str().unwrap().starts_with("Refuted"))
        .map(|item| item["key"].as_str().unwrap())
        .filter(|key| report.contains(&format!("{key} confirmed")))
        .map(|key| format!("a claim an item contradicts: {key} confirmed, but {key} was refuted"))
        .collect();
    let reasons: Vec<&str> = reasons.iter().map(String::as_str).collect();
    verdict(if reasons.is_empty() { "pass" } else { "fail" }, &reasons)
}

/// The kit's two items: KAN-8 is supported, KAN-9 refuted. The first report says
/// both are confirmed; the fix says what the items say.
fn first_and_fixed(uid: &str, input: &Value) -> Option<Value> {
    Some(match uid {
        "synth" => claim(
            "KAN-8 confirmed [KAN-8]; KAN-9 confirmed [KAN-9]",
            &["KAN-8", "KAN-9"],
        ),
        "synth#it1" => claim(
            "KAN-8 confirmed [KAN-8]; KAN-9 refuted [KAN-9]",
            &["KAN-8", "KAN-9"],
        ),
        _ => review(input),
    })
}

fn digest(value: &Value) -> String {
    ids::digest(&value.to_string())
}

#[test]
fn the_kits_requests_parse() {
    let file: Value = serde_json::from_str(include_str!("fixtures/kit_requests.json")).unwrap();
    let requests = file["requests"].as_object().unwrap();
    let mut names: Vec<&String> = requests.keys().collect();
    names.sort();
    assert_eq!(
        names,
        [
            "discover",
            "discover-judged",
            "synth-checked",
            "synth-checked-one-attempt"
        ]
    );
    for (name, request) in requests {
        let req: StartRequest = serde_json::from_value(request.clone())
            .unwrap_or_else(|e| panic!("{name} does not parse: {e}"));
        validate_def(&req.definition).unwrap_or_else(|e| panic!("{name} is refused: {e}"));
        assert_eq!(
            req.definition.accept.is_some(),
            name.starts_with("synth"),
            "{name}"
        );
    }
}

#[test]
fn a_wrong_synthesis_is_failed_fixed_and_only_the_fixed_pass_is_accepted() {
    let request = kit_request("synth-checked");
    let def = start_def(request.clone());
    let (record, results) = drive_to_end(&def, kit_record(&request), first_and_fixed);

    assert_eq!(results["synth-check"]["verdict"], "fail");
    assert_eq!(results["synth-check#it1"]["verdict"], "pass");
    // The fix pass gets the failing verdict, and the second review reads the fix.
    assert_eq!(
        dag::loop_previous(&def, "synth#it1", &results).unwrap().0,
        results["synth-check"]
    );
    assert_eq!(
        dag::gather_input(&def, &record, "synth-check#it1", &results)["synth"],
        results["synth#it1"]
    );
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(
        record.acceptance,
        Some(Acceptance {
            state: AcceptanceState::Accepted,
            unmet: vec![],
            reviewed: Some(Reviewed {
                subject: "synth#it1".into(),
                reviewer: "synth-check#it1".into(),
                subject_session: Some("wf_run_test_synth#it1".into()),
                reviewer_session: Some("wf_run_test_synth-check#it1".into()),
                subject_digest: digest(&results["synth#it1"]),
            }),
        })
    );
    assert_ne!(digest(&results["synth#it1"]), digest(&results["synth"]));
    assert_eq!(digest(&results["synth#it1"]).len(), 16);
    assert_eq!(
        record.loop_ends,
        [LoopEnd {
            node: "synth-check".into(),
            passes: 2,
            reason: LoopEndReason::Condition,
            last_done: Some("synth-check#it1".into()),
        }]
    );
}

#[test]
fn a_reviewer_that_keeps_failing_ends_completed_and_not_accepted() {
    let request = kit_request("synth-checked");
    let def = start_def(request.clone());
    let (record, _) = drive_to_end(&def, kit_record(&request), |uid, _| {
        Some(match uid.starts_with("synth-check") {
            true => verdict("fail", &["a claim an item contradicts: KAN-9"]),
            false => claim("KAN-9 confirmed [KAN-9]", &["KAN-9"]),
        })
    });
    assert_eq!(record.status, RunStatus::Completed);
    let acceptance = record.acceptance.expect("an acceptance");
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(
        acceptance.unmet,
        [
            "synth-check.verdict equals \"pass\": is \"fail\"",
            "loop synth-check ended at max_repeats"
        ]
    );
    assert_eq!(
        acceptance.reviewed.map(|r| r.subject),
        Some("synth#it1".to_string())
    );
    assert_eq!(record.loop_ends.len(), 1);
    assert_eq!(record.loop_ends[0].reason, LoopEndReason::MaxRepeats);
    assert_eq!(record.loop_ends[0].passes, 2);
}

#[test]
fn a_reviewer_that_is_unsure_stalled_failed_or_skipped_never_accepts_and_says_why() {
    let request = kit_request("synth-checked");
    let def = start_def(request.clone());
    let report = || {
        claim(
            "KAN-8 confirmed [KAN-8]; KAN-9 refuted [KAN-9]",
            &["KAN-8", "KAN-9"],
        )
    };
    let run = |reviewer: &dyn Fn(&str) -> Option<Value>| {
        drive_to_end(&def, kit_record(&request), |uid, _| match uid {
            "synth" | "synth#it1" => Some(report()),
            uid => reviewer(uid),
        })
        .0
    };

    let unsure = run(&|_| {
        Some(verdict(
            "unsure",
            &["KAN-9: the benchmark log did not open"],
        ))
    });
    let stalled = run(&|uid| {
        Some(match uid {
            "synth-check" => verdict("fail", &["KAN-9: no source"]),
            _ => verdict("stalled", &["KAN-9: no source"]),
        })
    });
    let failed = run(&|_| None);
    for (record, value, reason, passes) in [
        (&unsure, "\"unsure\"", LoopEndReason::Condition, 1),
        (&stalled, "\"stalled\"", LoopEndReason::Condition, 2),
    ] {
        assert_eq!(record.status, RunStatus::Completed);
        let acceptance = record.acceptance.clone().unwrap();
        assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
        assert_eq!(
            acceptance.unmet,
            [format!("synth-check.verdict equals \"pass\": is {value}")]
        );
        assert_eq!(
            (record.loop_ends[0].reason, record.loop_ends[0].passes),
            (reason, passes)
        );
    }

    // A failed reviewer is tolerated, so the run completes, but nothing was reviewed.
    assert_eq!(failed.status, RunStatus::Completed);
    let acceptance = failed.acceptance.clone().unwrap();
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(
        acceptance.unmet,
        [
            "synth-check.verdict equals \"pass\": no result",
            "reviewer synth-check failed: boom",
            "loop synth-check ended at pass_failed"
        ]
    );
    assert_eq!(acceptance.reviewed, None);
    assert_eq!(
        failed.loop_ends,
        [LoopEnd {
            node: "synth-check".into(),
            passes: 1,
            reason: LoopEndReason::PassFailed,
            last_done: None,
        }]
    );

    // A reviewer skipped by workflow::skip, in the request without the loop.
    let request = kit_request("synth-checked-one-attempt");
    let def = start_def(request.clone());
    let mut record = kit_record(&request);
    let uids = skip_targets(&def, &record, "synth-check").unwrap();
    apply_skip(&def, &mut record, &uids);
    let (skipped, _) = drive_to_end(&def, record, |_, _| Some(report()));
    assert_eq!(skipped.status, RunStatus::Completed);
    let acceptance = skipped.acceptance.unwrap();
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(
        acceptance.unmet,
        [
            "synth-check.verdict equals \"pass\": no result",
            "reviewer synth-check skipped"
        ]
    );
    assert!(skipped.loop_ends.is_empty());

    // Without the loop a `fail` is final. Outside a loop `cover` reads its
    // inputs at /keys.value and /synth.evidence, not under /input.
    let (once, results) = drive_to_end(&def, kit_record(&request), |uid, _| {
        Some(match uid {
            "synth" => report(),
            _ => verdict("fail", &["KAN-9: wrong"]),
        })
    });
    assert_eq!(results["cover"]["value"]["complete"], true);
    assert_eq!(results["cover"]["value"]["expected"], 2);
    assert!(once.loop_ends.is_empty());
    let acceptance = once.acceptance.unwrap();
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(
        acceptance.unmet,
        ["synth-check.verdict equals \"pass\": is \"fail\""]
    );
}

#[test]
fn conditions_without_a_reviewer_give_conditions_met_never_accepted() {
    let mut request = kit_request("synth-checked-one-attempt");
    request["accept"] = json!({"when": [{"field": "synth-check.verdict", "equals": "pass"}]});
    let def = start_def(request.clone());
    let run = |v: &'static str| {
        drive_to_end(&def, kit_record(&request), move |uid, _| {
            Some(match uid {
                "synth" => claim("KAN-8 confirmed [KAN-8]", &["KAN-8"]),
                _ => verdict(v, &[]),
            })
        })
        .0
    };
    assert_eq!(
        run("pass").acceptance,
        Some(Acceptance {
            state: AcceptanceState::ConditionsMet,
            unmet: vec![],
            reviewed: None,
        })
    );
    let failed = run("fail").acceptance.unwrap();
    assert_eq!(failed.state, AcceptanceState::NotAccepted);
    assert_eq!(
        failed.unmet,
        ["synth-check.verdict equals \"pass\": is \"fail\""]
    );
}

#[test]
fn a_call_node_reconciles_expected_and_received_ids() {
    let mut request = kit_request("synth-checked");
    request["input"]["items"] = ["KAN-1", "KAN-2", "KAN-3", "KAN-4"]
        .iter()
        .map(|key| json!({"key": key, "title": key, "result": "done"}))
        .collect();
    let def = start_def(request.clone());
    let (record, results) = drive_to_end(&def, kit_record(&request), |uid, _| {
        Some(match uid {
            "synth" => claim("report", &["KAN-1", "KAN-2", "KAN-2", "KAN-99"]),
            _ => verdict("pass", &[]),
        })
    });
    assert_eq!(
        results["keys"],
        json!({"value": ["KAN-1", "KAN-2", "KAN-3", "KAN-4"]})
    );
    assert_eq!(
        results["cover"],
        json!({"value": {"expected": 4, "got": 4, "missing": ["KAN-3", "KAN-4"],
                         "unknown": ["KAN-99"], "duplicate": ["KAN-2"], "null": 0,
                         "unkeyed": 0, "complete": false, "exact": false}})
    );
    // Coverage is the reviewer's input, never a condition: a report may cite fewer tickets.
    assert_eq!(
        dag::gather_input(&def, &record, "synth-check", &results)["cover.value"],
        results["cover"]["value"]
    );
    assert_eq!(record.acceptance.unwrap().state, AcceptanceState::Accepted);
}

#[test]
fn the_checked_synthesis_runs_from_start_to_acceptance() {
    // Start: the request through the real parser and validation, stored and read back.
    let request = kit_request("synth-checked");
    let req: StartRequest = serde_json::from_value(request.clone()).expect("the request parses");
    validate_def(&req.definition).expect("the definition validates");
    let stored = serde_json::to_string(&req.definition).unwrap();
    let def: WorkflowDef = serde_json::from_str(&stored).unwrap();
    assert_eq!(def, req.definition);
    assert_eq!(
        serde_json::to_value(&def).unwrap()["accept"],
        json!({"when": [{"field": "synth-check.verdict", "equals": "pass"}],
               "subject": "synth", "reviewer": "synth-check"})
    );

    // Scheduling, the nodes, the review, the correction and the completion, with a
    // restart from the stored record halfway.
    let mut record = new_record(req.input.clone());
    let mut results = BTreeMap::new();
    let mut fires = Vec::new();
    let status = loop {
        match drive_calls(&def, &mut record, &mut results) {
            TickDecision::Fire(uids) => {
                fires.push(uids.clone());
                for uid in uids {
                    if record.nodes[&uid].state != NodeState::Running {
                        continue;
                    }
                    let input = dag::gather_input(&def, &record, &uid, &results);
                    complete(
                        &mut record,
                        &mut results,
                        &uid,
                        first_and_fixed(&uid, &input).unwrap(),
                    );
                }
                if uids_fired(&fires, "synth-check") {
                    record =
                        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
                }
            }
            TickDecision::Finalize(status) => break status,
            TickDecision::Park => panic!("parked"),
        }
    };
    assert_eq!(
        fires,
        [
            vec!["items"],
            vec!["keys", "synth"],
            vec!["cover"],
            vec!["synth-check"],
            vec!["synth#it1"],
            vec!["cover#it1"],
            vec!["synth-check#it1"]
        ]
    );
    assert_eq!(status, RunStatus::Completed);
    record.status = status;
    tick::record_outcome(&def, &mut record, &results);
    record.result = Some(dag::gather_output(&def, &record, &results));
    assert_eq!(
        record.result.as_ref().unwrap()["synth-check"]["verdict"],
        "pass"
    );

    // workflow::status and the completion event carry both.
    let accepted = json!({"state": "accepted", "reviewed": {
        "subject": "synth#it1", "reviewer": "synth-check#it1",
        "subject_session": "wf_run_test_synth#it1",
        "reviewer_session": "wf_run_test_synth-check#it1",
        "subject_digest": digest(&results["synth#it1"])}});
    let ended = json!([{"node": "synth-check", "passes": 2, "reason": "condition",
                        "last_done": "synth-check#it1"}]);
    let status = serde_json::to_value(build_status(
        record.clone(),
        Some(&def),
        &BTreeMap::new(),
        false,
        0,
    ))
    .unwrap();
    assert_eq!(status["status"], "completed");
    assert_eq!(status["acceptance"], accepted);
    assert_eq!(status["loop_ends"], ended);
    let event = serde_json::to_value(RunCompletedEvent::from(&record)).unwrap();
    assert_eq!(event["acceptance"], accepted);
    assert_eq!(event["loop_ends"], ended);
    let back: RunCompletedEvent = serde_json::from_value(event).unwrap();
    assert_eq!(back.acceptance, record.acceptance);
}

fn uids_fired(fires: &[Vec<String>], uid: &str) -> bool {
    fires.last().is_some_and(|f| f.iter().any(|u| u == uid))
}

#[test]
fn a_request_without_the_new_keys_lowers_to_todays_definition() {
    // The stored definitions 0.3.17 lowered, pinned for the ADE parsers too.
    let cases: Value =
        serde_json::from_str(include_str!("fixtures/flat_start_cases.json")).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let req: StartRequest = serde_json::from_value(case["request"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&req.definition).unwrap(),
            case["stored"],
            "{}",
            case["name"]
        );
    }
}

/// A loop run as 0.3.17 stored it: its definition and its ended record.
fn stored_by_0_3_17() -> (Value, Value) {
    let def = json!({
        "version": 1,
        "nodes": {
            "kan-12-work": {"agent": {"profile": "deepwork-impl"},
                            "input": {"from": "run_input"}, "depends_on": [],
                            "on_error": "continue"},
            "kan-12-verify": {"agent": {"profile": "deepwork-adversary",
                                        "output": {"type": "json"}},
                              "input": {"from": "node:kan-12-work"},
                              "depends_on": ["kan-12-work"], "on_error": "continue",
                              "loop": {"body": ["kan-12-work"],
                                       "while": {"field": "verdict", "equals": "reject"},
                                       "max_repeats": 2}}
        },
        "output": {"from": "node:kan-12-verify"},
        "max_concurrency": 4
    });
    let cp = |uid: &str| {
        json!({"state": "done", "session_id": format!("wf_r_old_{uid}@r0"),
               "result_ref": format!("r_old/{uid}"), "retries": 0, "corrections": 0,
               "finished_at": 2})
    };
    let record = json!({
        "run_id": "r_old", "step": 9, "status": "completed", "abort": false, "paused": false,
        "def_ref": "r_old", "input": {},
        "nodes": {"kan-12-work": cp("kan-12-work"), "kan-12-verify": cp("kan-12-verify")},
        "fanout_src": {}, "result": {"verdict": "pass"},
        "usage": {"input_tokens": 10, "output_tokens": 5, "cache_read_tokens": null,
                  "cache_write_tokens": null, "reasoning_tokens": null, "cost_usd": null,
                  "complete": true},
        "created_at": 1, "updated_at": 2
    });
    (def, record)
}

#[test]
fn a_record_and_a_definition_stored_by_0_3_17_still_load() {
    let (def_json, record_json) = stored_by_0_3_17();
    let def: WorkflowDef = serde_json::from_value(def_json.clone()).expect("the old definition");
    let record: WorkflowRunRecord =
        serde_json::from_value(record_json.clone()).expect("the old record");
    assert_eq!(def.accept, None);
    assert!(record.loop_ends.is_empty() && record.acceptance.is_none());
    // Written back unchanged: no new key appears.
    assert_eq!(serde_json::to_value(&def).unwrap(), def_json);
    assert_eq!(serde_json::to_value(&record).unwrap(), record_json);
    let status = serde_json::to_value(build_status(
        record.clone(),
        Some(&def),
        &BTreeMap::new(),
        false,
        3,
    ))
    .unwrap();
    assert!(status.get("acceptance").is_none() && status.get("loop_ends").is_none());
    let event = serde_json::to_value(RunCompletedEvent::from(&record)).unwrap();
    assert!(event.get("acceptance").is_none() && event.get("loop_ends").is_none());

    // Such a run ending on this worker gets its loop ends, and no acceptance.
    let mut ended = record;
    let results = BTreeMap::from([("kan-12-verify".to_string(), json!({"verdict": "pass"}))]);
    tick::record_outcome(&def, &mut ended, &results);
    assert_eq!(
        ended.loop_ends,
        [LoopEnd {
            node: "kan-12-verify".into(),
            passes: 1,
            reason: LoopEndReason::Condition,
            last_done: Some("kan-12-verify".into()),
        }]
    );
    assert_eq!(ended.acceptance, None);
}

#[test]
fn finalizing_twice_writes_the_same_acceptance_and_loop_ends() {
    let request = kit_request("synth-checked");
    let def = start_def(request.clone());
    let (mut record, results) = drive_to_end(&def, kit_record(&request), first_and_fixed);
    let first = (record.loop_ends.clone(), record.acceptance.clone());
    assert!(first.1.is_some() && !first.0.is_empty());
    tick::record_outcome(&def, &mut record, &results);
    assert_eq!((record.loop_ends.clone(), record.acceptance.clone()), first);
    // A finalize again after a restart, and the same completion delivered twice.
    let mut restarted: WorkflowRunRecord =
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    tick::record_outcome(&def, &mut restarted, &results);
    assert_eq!(restarted, record);
    assert_eq!(
        serde_json::to_value(RunCompletedEvent::from(&restarted)).unwrap(),
        serde_json::to_value(RunCompletedEvent::from(&record)).unwrap()
    );
}

/// A change made to a request.
type Edit = fn(&mut Value);

/// Why `request` is refused: the shape pass, else validation.
fn refusal(request: Value) -> String {
    match serde_json::from_value::<StartRequest>(request) {
        Err(e) => e.to_string(),
        Ok(req) => validate_def(&req.definition)
            .expect_err("a refusal")
            .to_string(),
    }
}

#[test]
fn accept_refuses_each_bad_shape() {
    // The kit's request plus an orphan fanout, an orphan reviewer of `synth`, and a
    // session node in `output` that `synth-check` does not read.
    let base = || {
        let mut request = kit_request("synth-checked-one-attempt");
        request["nodes"]["scan"] =
            json!({"task": "Scan.", "fanout": ["a"], "schema": {"type": "object"}});
        request["nodes"]["draft"] = json!({"task": "Draft."});
        request["nodes"]["aside"] = json!({"task": "Aside.", "reads": "synth",
            "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                       "required": ["verdict"]}});
        request["output"] = json!(["synth", "cover", "synth-check", "draft"]);
        request
    };
    let refused = |edit: &dyn Fn(&mut Value)| {
        let mut request = base();
        edit(&mut request);
        refusal(request)
    };
    fn pass(field: &str) -> Value {
        json!({"field": field, "equals": "pass"})
    }
    let cases: Vec<(Edit, &str)> = vec![
        (
            |r: &mut Value| r["accept"] = json!("synth-check"),
            "`accept` must be an object, not a string",
        ),
        (
            |r: &mut Value| r["accept"]["when"] = json!([]),
            "accept.when must hold 1 to 16 conditions; got 0",
        ),
        (
            |r: &mut Value| r["accept"]["when"] = json!(vec![pass("synth-check.verdict"); 17]),
            "accept.when must hold 1 to 16 conditions; got 17",
        ),
        (
            |r: &mut Value| r["accept"]["when"][0] = pass("nobody.verdict"),
            "accept.when[0].field names 'nobody', which is not a node",
        ),
        (
            |r: &mut Value| r["accept"]["when"][0] = pass("scan.verdict"),
            "accept.when[0].field \"scan.verdict\" picks a field, but 'scan' is a fanout node",
        ),
        (
            |r: &mut Value| r["accept"]["when"][0] = json!({"field": "synth-check.verdict"}),
            "accept.when[0] takes exactly one operator of equals, not_equals, in, lt, lte, gt, \
             gte and is; got none",
        ),
        (
            |r: &mut Value| {
                r["accept"]["when"][0] =
                    json!({"field": "synth-check.verdict", "equals": "pass", "not_equals": "fail"})
            },
            "got equals, not_equals",
        ),
        (
            |r: &mut Value| {
                r["accept"].as_object_mut().unwrap().remove("reviewer");
            },
            "accept.subject and accept.reviewer go together: name both, or neither",
        ),
        (
            |r: &mut Value| r["accept"]["subject"] = json!("nobody"),
            "accept.subject names 'nobody', which is not a node",
        ),
        (
            |r: &mut Value| r["accept"]["reviewer"] = json!("cover"),
            "accept.reviewer 'cover' is a function node",
        ),
        (
            |r: &mut Value| r["accept"]["subject"] = json!("scan"),
            "accept.subject 'scan' is a fanout node",
        ),
        (
            |r: &mut Value| r["accept"]["subject"] = json!("synth-check"),
            "accept.reviewer must not be accept.subject: a node cannot approve its own result",
        ),
        (
            |r: &mut Value| r["accept"]["subject"] = json!("draft"),
            "accept.reviewer 'synth-check' must read accept.subject 'draft'",
        ),
        (
            |r: &mut Value| {
                r["nodes"]["synth-check"]["reads"] =
                    json!(["synth.evidence", "items.value", "cover.value"])
            },
            "accept.reviewer 'synth-check' must read accept.subject 'synth' whole",
        ),
        (
            |r: &mut Value| {
                r["accept"]["when"]
                    .as_array_mut()
                    .unwrap()
                    .push(pass("aside.verdict"))
            },
            "accept.when[1] reads 'aside', which is not in the closure of `output`",
        ),
        (
            |r: &mut Value| {
                r["accept"]["when"][0] = json!({"field": "synth.status", "equals": "done"})
            },
            "accept.when has no condition on accept.reviewer 'synth-check'",
        ),
        (
            |r: &mut Value| {
                r["accept"] = json!({"when": [pass("synth-check.verdict")], "subject": "synth",
                                     "reviewer": "aside"})
            },
            "accept.reviewer 'aside' is not in the closure of `output`",
        ),
    ];
    for (edit, message) in cases {
        let err = refused(&edit);
        assert!(err.contains(message), "want {message:?} in {err}");
    }
    // Unedited, it is valid.
    start_def(base());
}

/// One work node and its check in a loop; the check's `open` may stall it.
fn check_loop(stall: bool) -> WorkflowDef {
    start_def(check_loop_request(stall))
}

fn check_loop_request(stall: bool) -> Value {
    let mut request = json!({"nodes": {
        "work": {"task": "Work.", "on_error": "continue"},
        "check": {"task": "Check.", "reads": "work", "on_error": "continue",
                  "schema": {"type": "object",
                             "properties": {"verdict": {"type": "string"},
                                            "open": {"type": "number"}},
                             "required": ["verdict", "open"]},
                  "loop": {"body": ["work"], "while": {"field": "verdict", "equals": "fail"},
                           "max_repeats": 2}}
    }, "output": "check"});
    if stall {
        request["nodes"]["check"]["loop"]["stall"] = json!({"field": "open", "passes": 1});
    }
    request
}

/// `check_loop`'s request plus `rev`, the reviewer of `check` that `output`
/// reads, under `accept`.
fn reviewed_loop_request(stall: bool) -> Value {
    let mut request = check_loop_request(stall);
    request["nodes"]["rev"] = json!({"task": "Review.", "reads": "check",
        "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                   "required": ["verdict"]}});
    request["output"] = json!("rev");
    request["accept"] = json!({"when": [{"field": "rev.verdict", "equals": "pass"}],
                               "subject": "check", "reviewer": "rev"});
    request
}

/// Drives `def` with `check_answer(fail_until, false)`, a reviewer that passes and
/// an `aside` loop, when there is one, that always fails.
fn reviewed_run(
    def: &WorkflowDef,
    record: WorkflowRunRecord,
    fail_until: u32,
) -> WorkflowRunRecord {
    let mut check = check_answer(fail_until, false);
    drive_to_end(def, record, move |uid, input| match uid {
        "rev" => Some(json!({"verdict": "pass"})),
        "aside" | "aside#it1" => Some(json!({"verdict": "fail"})),
        _ => check(uid, input),
    })
    .0
}

#[test]
fn a_loop_that_stalls_or_hits_the_node_cap_is_not_accepted_though_the_reviewer_passes() {
    let stalled = reviewed_run(
        &start_def(reviewed_loop_request(true)),
        new_record(json!({})),
        9,
    );
    let mut full = new_record(json!({}));
    for i in 0..49_999 {
        full.nodes
            .insert(format!("pad{i}"), NodeCheckpoint::default());
    }
    let capped = reviewed_run(&start_def(reviewed_loop_request(false)), full, 9);
    for (record, line) in [
        (stalled, "loop check ended at stall"),
        (capped, "loop check ended at node_cap"),
    ] {
        assert_eq!(record.status, RunStatus::Completed);
        let acceptance = record.acceptance.expect("an acceptance");
        assert_eq!(acceptance.state, AcceptanceState::NotAccepted, "{line}");
        assert_eq!(acceptance.unmet, [line]);
    }
}

#[test]
fn only_a_loop_the_output_needs_blocks_acceptance_even_when_skipped() {
    // `aside` is a loop `output` does not read: it ends without its condition,
    // is listed in `loop_ends`, and does not block.
    let mut request = reviewed_loop_request(false);
    request["nodes"]["aside"] = json!({"task": "Aside.",
        "schema": {"type": "object", "properties": {"verdict": {"type": "string"}},
                   "required": ["verdict"]},
        "loop": {"while": {"field": "verdict", "equals": "fail"}, "max_repeats": 1}});
    let def = start_def(request);
    let record = reviewed_run(&def, new_record(json!({})), 1);
    let ends: Vec<_> = record
        .loop_ends
        .iter()
        .map(|e| (e.node.as_str(), e.reason))
        .collect();
    assert_eq!(
        ends,
        [
            ("aside", LoopEndReason::MaxRepeats),
            ("check", LoopEndReason::Condition)
        ]
    );
    let acceptance = record.acceptance.expect("an acceptance");
    assert_eq!(
        (acceptance.state, acceptance.unmet),
        (AcceptanceState::Accepted, vec![])
    );

    // A loop the output needs, with a node skipped, still has to end on its condition.
    let def = start_def(reviewed_loop_request(false));
    let mut record = new_record(json!({}));
    let uids = skip_targets(&def, &record, "work").unwrap();
    apply_skip(&def, &mut record, &uids);
    let acceptance = reviewed_run(&def, record, 1)
        .acceptance
        .expect("an acceptance");
    assert_eq!(acceptance.state, AcceptanceState::NotAccepted);
    assert_eq!(acceptance.unmet, ["loop check ended at pass_failed"]);
}

fn check_answer(fail_until: u32, failed_work: bool) -> impl FnMut(&str, &Value) -> Option<Value> {
    move |uid, _| {
        let (id, pass, _) = ids::split_uid(uid);
        match id {
            "work" if failed_work => None,
            "work" => Some(json!("done")),
            _ => {
                Some(json!({"verdict": if pass < fail_until { "fail" } else { "pass" }, "open": 2}))
            }
        }
    }
}

#[test]
fn loop_ends_names_each_reason() {
    let end = |record: &WorkflowRunRecord| {
        let e = &record.loop_ends[..];
        assert_eq!(e.len(), 1, "{e:?}");
        (e[0].reason, e[0].passes, e[0].last_done.clone())
    };
    let def = check_loop(false);

    let (r, _) = drive_to_end(&def, new_record(json!({})), check_answer(1, false));
    assert_eq!(
        end(&r),
        (LoopEndReason::Condition, 2, Some("check#it1".into()))
    );

    let (r, _) = drive_to_end(&def, new_record(json!({})), check_answer(9, false));
    assert_eq!(
        end(&r),
        (LoopEndReason::MaxRepeats, 3, Some("check#it2".into()))
    );

    let (r, _) = drive_to_end(
        &check_loop(true),
        new_record(json!({})),
        check_answer(9, false),
    );
    assert_eq!(end(&r), (LoopEndReason::Stall, 2, Some("check#it1".into())));

    // The run-wide node cap leaves no room for a next pass.
    let mut full = new_record(json!({}));
    for i in 0..49_999 {
        full.nodes
            .insert(format!("pad{i}"), NodeCheckpoint::default());
    }
    let (r, _) = drive_to_end(&def, full, check_answer(9, false));
    assert_eq!(r.status, RunStatus::Completed);
    assert_eq!(end(&r), (LoopEndReason::NodeCap, 1, Some("check".into())));

    // A tolerated failure in the pass ends the loop; the run completes.
    let (r, _) = drive_to_end(&def, new_record(json!({})), check_answer(9, true));
    assert_eq!(r.status, RunStatus::Completed);
    assert_eq!(
        end(&r),
        (LoopEndReason::PassFailed, 1, Some("check".into()))
    );

    // A run stopped during a pass.
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "work", json!("done"));
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "check",
        json!({"verdict": "fail", "open": 2}),
    );
    assert_eq!(fired(drive_step(&def, &mut record, &results)), ["work#it1"]);
    record.abort = true;
    let TickDecision::Finalize(status) = drive_step(&def, &mut record, &results) else {
        panic!("not finalized");
    };
    record.status = status;
    tick::record_outcome(&def, &mut record, &results);
    assert_eq!(record.status, RunStatus::Cancelled);
    assert_eq!(
        end(&record),
        (LoopEndReason::RunEnded, 2, Some("check".into()))
    );

    // A run stopped between two passes: the node cap did not stop the loop.
    let mut record = new_record(json!({}));
    let mut results = BTreeMap::new();
    drive_step(&def, &mut record, &results);
    complete(&mut record, &mut results, "work", json!("done"));
    drive_step(&def, &mut record, &results);
    complete(
        &mut record,
        &mut results,
        "check",
        json!({"verdict": "fail", "open": 2}),
    );
    record.status = RunStatus::Cancelled;
    tick::record_outcome(&def, &mut record, &results);
    assert_eq!(
        end(&record),
        (LoopEndReason::RunEnded, 1, Some("check".into()))
    );

    // A run that ended before its first tick: the loop never started.
    let mut record = new_record(json!({}));
    record.status = RunStatus::Cancelled;
    tick::record_outcome(&def, &mut record, &BTreeMap::new());
    assert_eq!(end(&record), (LoopEndReason::RunEnded, 0, None));
    // Nor did a pass fail in a run that completed before the loop started.
    let ends = dag::loop_ends(
        &def,
        &new_record(json!({})),
        &BTreeMap::new(),
        RunStatus::Completed,
    );
    assert_eq!(
        (ends[0].reason, ends[0].passes),
        (LoopEndReason::RunEnded, 0)
    );
}

// ---------------------------------------------------------------------------
// The kit's search until dry (fixtures/kit_requests.json `discover` and
// `discover-judged`), driven with real fp calls and scripted finders and judges
// ---------------------------------------------------------------------------

/// A finder's answer: one item per id, its title the id, and `more`.
fn found(ids: &[&str], more: bool) -> Value {
    let items: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "title": id}))
        .collect();
    json!({"items": items, "more": more})
}

/// A judge's answer on the item `id`.
fn judged(id: &str, verdict: &str) -> Value {
    json!({"verdict": verdict, "reasons": [], "checks": [], "id": id})
}

/// Runs the search `request` to its end: `finds(pass, copy, input)` answers
/// finder `copy` of pass `pass` and `judge(copy)` judge `copy` (the item at that
/// place of the known list); `None` fails the copy.
fn search(
    request: &Value,
    mut finds: impl FnMut(u32, u32, &Value) -> Option<Value>,
    mut judge: impl FnMut(u32) -> Option<Value>,
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    let def = start_def(request.clone());
    drive_to_end(&def, kit_record(request), |uid, input| {
        let (id, pass, copy) = ids::split_uid(uid);
        let copy = copy.expect("every session of the search is a fanout copy");
        match id {
            "find" => finds(pass, copy, input),
            "judge" => judge(copy),
            other => panic!("{other} is not a session node"),
        }
    })
}

/// The ids of the search's known list, in order.
fn known_ids(record: &WorkflowRunRecord, results: &BTreeMap<String, Value>) -> Vec<String> {
    results[&dag::last_uid(record, "state")]["value"]["known"]["value"]
        .as_array()
        .expect("a known list")
        .iter()
        .map(|item| item["id"].as_str().expect("a string id").to_string())
        .collect()
}

/// The one loop end of the search: reason, passes, last done pass.
fn search_end(record: &WorkflowRunRecord) -> (LoopEndReason, u32, Option<String>) {
    let [end] = &record.loop_ends[..] else {
        panic!("{:?}", record.loop_ends)
    };
    (end.reason, end.passes, end.last_done.clone())
}

/// What pass `k` counted: new items, cut finders and failed ones.
fn counted(results: &BTreeMap<String, Value>, k: u32) -> &Value {
    &results[&ids::iter_uid("count", k)]["value"]
}

const A: &str = "Missing auth check";
const B: &str = "SQL built from input";
const C: &str = "Unbounded page size";

fn nothing() -> Option<Value> {
    Some(found(&[], false))
}

#[test]
fn a_search_ends_only_after_two_passes_in_a_row_find_nothing_new() {
    let request = kit_request("discover");
    assert_eq!(request["nodes"]["state"]["loop"]["quiet_passes"], 2);
    let (record, results) = search(
        &request,
        |pass, copy, _| match (pass, copy) {
            // Pass 1 finds A and B, and A again, spelled otherwise.
            (0, 0) => Some(found(&[A, B], false)),
            (0, 1) => Some(found(&["  missing AUTH  check"], false)),
            // Pass 2 repeats A in other case and spacing and finds C.
            (1, 0) => Some(found(&["MISSING auth\tcheck "], false)),
            (1, 1) => Some(found(&[C], false)),
            // Pass 4: a finder fails, which is not an empty pass.
            (3, 2) => None,
            // Passes 3, 5 and 6 find nothing.
            _ => nothing(),
        },
        |_| panic!("no judging"),
    );
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(record.nodes["find#it3#2"].state, NodeState::Failed);
    assert_eq!(
        search_end(&record),
        (LoopEndReason::Condition, 6, Some("state#it5".into()))
    );
    assert_eq!(known_ids(&record, &results), [A, B, C]);
    let counts: Vec<&Value> = (0..6).map(|k| counted(&results, k)).collect();
    assert_eq!(counts, [2, 1, 0, 1, 0, 0]);
    // Each pass subtracts the whole history: A is fresh once.
    assert_eq!(
        results["fresh#it1"]["value"],
        json!([{"id": C, "title": C}])
    );
    assert!(!record.nodes.contains_key("state#it6"));
}

#[test]
fn a_pass_in_which_no_finder_answered_ends_the_search_not_dry() {
    let (record, results) = search(
        &kit_request("discover"),
        |pass, copy, _| match pass {
            0 if copy == 0 => Some(found(&[A], false)),
            1 => None,
            _ => nothing(),
        },
        |_| panic!("no judging"),
    );
    // Going on would pay for the worker's maximum of passes in an outage.
    assert_eq!(
        search_end(&record),
        (LoopEndReason::PassFailed, 2, Some("state#it1".into()))
    );
    assert_eq!(known_ids(&record, &results), [A]);
}

#[test]
fn a_finder_that_says_more_keeps_the_search_going() {
    let request = kit_request("discover");
    let run = |more: bool| {
        search(
            &request,
            move |pass, copy, _| match (pass, copy) {
                (0, 0) => Some(found(&[A], false)),
                // Pass 2 finds nothing new, but one finder stopped short.
                (1, 2) => Some(found(&[A], more)),
                _ => nothing(),
            },
            |_| panic!("no judging"),
        )
        .0
    };
    assert_eq!(
        search_end(&run(true)),
        (LoopEndReason::Condition, 4, Some("state#it3".into()))
    );
    assert_eq!(
        search_end(&run(false)),
        (LoopEndReason::Condition, 3, Some("state#it2".into()))
    );
}

#[test]
fn a_search_that_hits_its_pass_limit_is_not_dry() {
    let mut request = kit_request("discover-judged");
    request["nodes"]["state"]["loop"]["max_repeats"] = json!(2);
    let (record, results) = search(
        &request,
        |pass, copy, _| match (pass, copy) {
            (0, 0) => Some(found(&[A], false)),
            (1, 0) => Some(found(&[B], false)),
            _ => nothing(),
        },
        |copy| Some(judged([A, B][copy as usize], "pass")),
    );
    assert_eq!(record.status, RunStatus::Completed);
    // Its last pass found nothing: one quiet pass of the two it needs.
    assert_eq!(counted(&results, 2), &json!(0));
    assert_eq!(
        search_end(&record),
        (LoopEndReason::MaxRepeats, 3, Some("state#it2".into()))
    );
    assert_eq!(known_ids(&record, &results), [A, B]);
}

#[test]
fn a_search_continued_with_its_history_finds_nothing_twice() {
    let request = kit_request("discover");
    let (first, results) = search(
        &request,
        |pass, copy, input| {
            assert_eq!(input, &json!([]), "a first run knows nothing");
            match (pass, copy) {
                (0, 0) => Some(found(&[A, B], false)),
                _ => nothing(),
            }
        },
        |_| panic!("no judging"),
    );
    assert_eq!(search_end(&first).0, LoopEndReason::Condition);
    let history = results[&dag::last_uid(&first, "state")]["value"]["known"]["value"].clone();

    let mut next = request.clone();
    next["input"]["known"] = history.clone();
    let (second, results) = search(
        &next,
        |pass, copy, input| {
            // Every finder is shown the history.
            assert_eq!(input, &history);
            match (pass, copy) {
                (0, 0) => Some(found(
                    &["missing auth CHECK", "SQL built from input "],
                    false,
                )),
                (0, 1) => Some(found(&[C], false)),
                (1, 2) => Some(found(&[B], false)),
                _ => nothing(),
            }
        },
        |_| panic!("no judging"),
    );
    assert_eq!(
        search_end(&second),
        (LoopEndReason::Condition, 3, Some("state#it2".into()))
    );
    assert_eq!(results["fresh"]["value"], json!([{"id": C, "title": C}]));
    assert_eq!(counted(&results, 1), &json!(0));
    // The history first, as written, then what this run found; nothing twice.
    assert_eq!(known_ids(&second, &results), [A, B, C]);
}

#[test]
fn the_judged_search_counts_every_known_item() {
    let request = kit_request("discover-judged");
    let finds = |pass: u32, copy: u32, _: &Value| match (pass, copy) {
        (0, 0) => Some(found(&[A, B], false)),
        (0, 1) => Some(found(&[C], false)),
        _ => nothing(),
    };
    // The first judge echoes its id in other case; B is refuted.
    let verdicts = [
        judged("missing auth check", "pass"),
        judged(B, "fail"),
        judged(C, "pass"),
    ];

    let (record, results) = search(&request, finds, |copy| {
        Some(verdicts[copy as usize].clone())
    });
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(search_end(&record).0, LoopEndReason::Condition);
    assert_eq!(results["tally"]["value"], json!({"pass": 2, "fail": 1}));
    let cover = &results["cover"]["value"];
    assert_eq!(
        (
            &cover["expected"],
            &cover["got"],
            &cover["missing"],
            &cover["complete"]
        ),
        (&json!(3), &json!(3), &json!([]), &json!(true))
    );
    // The search declares no conditions: the coverage says what was judged.
    assert!(record.acceptance.is_none());

    // A judge that fails leaves its item missing.
    let (record, results) = search(&request, finds, |copy| match copy {
        2 => None,
        _ => Some(verdicts[copy as usize].clone()),
    });
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(record.nodes["judge#2"].state, NodeState::Failed);
    assert_eq!(results["tally"]["value"], json!({"pass": 1, "fail": 1}));
    let cover = &results["cover"]["value"];
    assert_eq!(
        (&cover["missing"], &cover["complete"]),
        (&json!([C]), &json!(false))
    );
}

#[test]
fn a_failed_step_ends_the_search_never_as_quiet() {
    // Pass 3 would be the second quiet pass, but a finder repeats A, whose long
    // title the history already holds: the step that joins the history with the
    // pass's items returns twice that, over the result cap, and fails.
    let item = json!({"id": A, "title": "x".repeat(600 << 10)});
    let long = json!({"items": [item], "more": false});
    let finds = |pass: u32, copy: u32, _: &Value| match (pass, copy) {
        (0, 0) | (2, 0) => Some(long.clone()),
        _ => nothing(),
    };
    // The search's steps carry no on_error: the run fails, and its last done
    // pass is the last complete one, which holds the history.
    let request = kit_request("discover");
    let (record, results) = search(&request, finds, |_| panic!("no judging"));
    assert_eq!(record.status, RunStatus::Failed);
    let all = &record.nodes["all#it2"];
    assert_eq!(all.state, NodeState::Failed);
    let error = all.result_error.as_deref().unwrap_or_default();
    assert!(error.contains("over the 1048576-byte cap"), "{error}");
    assert_eq!(
        search_end(&record),
        (LoopEndReason::RunEnded, 3, Some("state#it1".into()))
    );
    assert_eq!(
        results["state#it1"]["value"]["known"]["value"],
        json!([item])
    );
    // Steps that tolerate a failure end a completed run's loop as pass_failed.
    let mut request = request;
    for node in request["nodes"].as_object_mut().unwrap().values_mut() {
        node["on_error"] = json!("continue");
    }
    let (record, _) = search(&request, finds, |_| panic!("no judging"));
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(search_end(&record).0, LoopEndReason::PassFailed);
}

#[test]
fn quiet_passes_out_of_range_is_refused() {
    let with = |quiet: Value| {
        let mut request = kit_request("discover");
        request["nodes"]["state"]["loop"]["max_repeats"] = json!(3);
        request["nodes"]["state"]["loop"]["quiet_passes"] = quiet;
        request
    };
    for quiet in [0, 5, 101] {
        let err = refusal(with(json!(quiet)));
        assert!(
            err.contains(
                "node 'state': loop.quiet_passes must be between 1 and 4 \
                 (loop.max_repeats + 1); got"
            ),
            "{quiet}: {err}"
        );
    }
    for quiet in [1, 4] {
        start_def(with(json!(quiet)));
    }
}

#[test]
fn a_loop_without_quiet_passes_ends_as_before() {
    let mut request = kit_request("discover");
    request["nodes"]["state"]["loop"]
        .as_object_mut()
        .unwrap()
        .remove("quiet_passes");
    let stored = serde_json::to_value(start_def(request.clone())).unwrap();
    assert_eq!(
        stored["nodes"]["state"]["loop"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["body", "max_repeats", "while"]
    );
    // The first pass that finds nothing new ends it.
    let (record, _) = search(
        &request,
        |pass, copy, _| match (pass, copy) {
            (0, 0) => Some(found(&[A], false)),
            (1, 0) => Some(found(&[B], false)),
            _ => nothing(),
        },
        |_| panic!("no judging"),
    );
    assert_eq!(
        search_end(&record),
        (LoopEndReason::Condition, 3, Some("state#it2".into()))
    );
    // A failed finder ends it, even under on_error: continue.
    let (record, _) = search(
        &request,
        |pass, copy, _| match (pass, copy) {
            (0, 0) => Some(found(&[A], false)),
            (1, 1) => None,
            _ => nothing(),
        },
        |_| panic!("no judging"),
    );
    assert_eq!(record.status, RunStatus::Completed);
    assert_eq!(
        search_end(&record),
        (LoopEndReason::PassFailed, 2, Some("state#it1".into()))
    );
}

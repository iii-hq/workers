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
    functions::tick::{self, TickDecision, decide},
    reconcile::{NodeOutcome, classify_terminal},
    reuse,
    types::{
        AgentSpec, FanoutSpec, InputSpec, NodeCheckpoint, NodeDef, NodeState, OutputRef, RunStatus,
        WorkflowDef, WorkflowRunRecord,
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
    (src, src_results): &(WorkflowRunRecord, BTreeMap<String, Value>),
) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
    let mut record = new_record(input);
    record.run_id = "r_new".into();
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
        max_cost_usd: None,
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

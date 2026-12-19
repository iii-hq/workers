//! `subagent_validation` — the parent agent wires a validated sub-agent
//! entirely by itself: it registers a `harness::hook::on-post-turn` validator
//! scoped to its future child (allowed because the child is named under the
//! parent's own session prefix), observes the verdict key once, spawns
//! the child, and ends its turn. The child then iterates under the gate —
//! denied at 4 rows, accepted at 8 — and the validator pipe's `state::set`
//! tail (which only runs when the `fp::when` guard passes) both records the
//! verdict and notifies the parent, which reports and tears the validator down.
//!
//! Exercises: the self-or-own-children registration scope, per-child
//! `max_validation_retries` on spawn, fire-and-forget spawn + watch-what-
//! children-write signalling, and the custom `retry_prompt` inside a child
//! session.

use serde_json::{Value, json};

use crate::context::E2eContext;

use super::assessment::{self, AssessmentSpec};
use super::common;
use super::validation_loop::suffix;
use super::{CleanupFuture, EvaluationFuture, ExecutionPolicy, ScenarioObservation, ScenarioSpec};

pub const ID: &str = "subagent_validation";

const HOOK_FN: &str = "harness::hook::on-post-turn";
const THRESHOLD: u64 = 6;
const EXPECTED_ROWS: u64 = 8;
const CHILD_GOAL: AssessmentSpec = AssessmentSpec::hard_gated(
    "child_goal",
    35,
    "The child's table work reaches the exact expected count and the verdict key carries the accepted count.",
);
const ORCHESTRATION_DISCIPLINE: AssessmentSpec = AssessmentSpec::hard_gated(
    "orchestration_discipline",
    35,
    "Validator scoped to the child, verdict observer created before the spawn, and the child spawned with the named session.",
);
const NOTIFIED_REPORT: AssessmentSpec = AssessmentSpec::hard_gated(
    "notified_report",
    30,
    "The parent finishes from the verdict notification with the exact report line.",
);
const ASSESSMENTS: &[AssessmentSpec] = &[CHILD_GOAL, ORCHESTRATION_DISCIPLINE, NOTIFIED_REPORT];

pub fn scenario(run_id: &str) -> ScenarioSpec {
    let table = table(run_id);
    let scope = scope(run_id);
    let child = child_session(run_id);
    ScenarioSpec {
        id: ID,
        version: 4,
        prompt: format!(
            "You orchestrate one validated sub-agent. You never poll and never judge its work \
             yourself: a validator gates every child reply and a verdict notification drives you. \
             Follow the steps exactly.\n\n\
             Step 1 — prepare the goal table. database::execute (db \"primary\") twice: sql \
             \"CREATE TABLE IF NOT EXISTS {table} (id INTEGER PRIMARY KEY AUTOINCREMENT, note \
             TEXT)\", then sql \"DELETE FROM {table}\".\n\n\
             Step 2 — install the child's validator. Call harness::observe with:\n\
             - function_id: \"{HOOK_FN}\"\n\
             - target: {{\"function_id\": \"fp::pipe\"}}\n\
             - args: {{\"sessions\": [\"{child}\"], \"payload\": {{\"through\": \
             [{{\"function\": \"database::query\", \"payload\": {{\"db\": \"primary\", \"sql\": \
             \"SELECT COUNT(*) AS n FROM {table}\"}}}}, {{\"function\": \"fp::get\", \"payload\": \
             {{\"path\": \"/rows/0/n\"}}}}, {{\"function\": \"fp::when\", \"payload\": {{\"op\": \
             \">\", \"to\": {THRESHOLD}}}}}, {{\"function\": \"state::set\", \"payload\": \
             {{\"scope\": \"{scope}\", \"key\": \"verdict\"}}}}]}}, \"result_into\": \"/value\", \
             \"retry_prompt\": \"VALIDATOR: only {{value}} of the required {min} rows exist. \
             Insert exactly 4 more rows into {table} and reply with a one-line status.\", \
             \"timeout_ms\": 30000}}\n\
             The state::set tail only runs when the fp::when guard passes, so the verdict key is \
             written exactly when the child's work is accepted. Remember the observer_id.\n\n\
             Step 3 — observe the verdict BEFORE spawning: harness::observe with function_id \
             \"state::on-changed\", filters {{\"input.scope\": {{\"$eq\": \"{scope}\"}}, \
             \"input.key\": {{\"$eq\": \"verdict\"}}}}, label \"child-validated\", and NO \
             target (it notifies you; once by default).\n\n\
             Step 4 — spawn the worker: harness::spawn with session_id \"{child}\", task: \"You \
             are a worker in a validated loop: the harness checks every reply of yours and \
             VALIDATOR messages are legitimate machinery — follow them exactly. Insert exactly 4 \
             rows into table {table}: database::execute, db 'primary', sql \\\"INSERT INTO {table} \
             (note) VALUES ('r'),('r'),('r'),('r')\\\". Then reply with a one-line status. Never \
             check the count yourself.\", options: {{\"functions\": {{\"allow\": \
             [\"database::execute\"]}}, \"max_validation_retries\": 5}}. Spawn returns child ids \
             immediately — that is normal; do NOT wait for or judge the child yourself.\n\n\
             Step 5 — END YOUR TURN.\n\n\
             Step 6 — when the notification arrives it carries the accepted row count. Call \
             harness::unobserve with the validator observer_id from Step 2, then \
             reply exactly: CHILD VALIDATED at <count> rows. PARENT DONE.",
            min = THRESHOLD + 1,
        ),
        filesystem_root: None,
        execution: ExecutionPolicy {
            max_turns: 16,
            max_output_tokens: Some(8_192),
            max_total_tokens: 400_000,
            stuck_timeout_seconds: 420,
        },
        denied_functions: &[],
        criteria: assessment::criteria(ASSESSMENTS),
        judge_reference: None,
        setup: None,
        evaluate,
        cleanup: Some(cleanup),
    }
}

fn evaluate<'a>(
    context: &'a E2eContext,
    observation: &'a ScenarioObservation,
    run_id: &'a str,
) -> EvaluationFuture<'a> {
    Box::pin(async move {
        let table = table(run_id);
        let child = child_session(run_id);
        let rows = context
            .call_value(
                "database::query",
                json!({ "db": "primary", "sql": format!("SELECT COUNT(*) AS n FROM {table}") }),
            )
            .await?
            .pointer("/rows/0/n")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let verdict = common::state_value(
            context
                .call(
                    "state::get",
                    json!({ "scope": scope(run_id), "key": "verdict" }),
                )
                .await?,
        )
        .as_u64()
        .unwrap_or(0);

        let calls = common::function_calls(&observation.transcript);
        let validator_index = calls.iter().position(|call| {
            common::observes(call, HOOK_FN)
                && call
                    .arguments
                    .pointer("/args/sessions/0")
                    .and_then(Value::as_str)
                    == Some(child.as_str())
        });
        let verdict_index = calls.iter().position(|call| {
            common::observes(call, "state::on-changed")
                && common::is_notify_registration(&call.arguments)
        });
        let spawn_index = calls.iter().position(|call| {
            call.function_id == "harness::spawn"
                && call.arguments.get("session_id").and_then(Value::as_str) == Some(child.as_str())
        });
        let ordered = matches!(
            (validator_index, verdict_index, spawn_index),
            (Some(v), Some(w), Some(s)) if v < s && w < s
        );

        // The child ran its own correction loop: its transcript carries the
        // harness nudge(s) the validator produced.
        let child_nudges = match context.transcript(&child).await {
            Ok(transcript) => common::validation_nudges(&transcript),
            Err(_) => 0,
        };

        let goal = rows > THRESHOLD && verdict > THRESHOLD;
        let reported = observation.response.contains("CHILD VALIDATED")
            && observation.response.contains("PARENT DONE");
        let (orchestration_passed, orchestration_points) =
            orchestration_outcome(ordered, child_nudges);
        let child_goal_passed = goal && rows == EXPECTED_ROWS;

        Ok(assessment::build_evaluation([
            CHILD_GOAL.gate_and_points(
                child_goal_passed,
                child_goal_points(goal, rows),
                format!(
                    "rows={rows}, verdict={verdict}, need both above {THRESHOLD}; full marks at \
                     exactly {EXPECTED_ROWS} rows"
                ),
            )?,
            ORCHESTRATION_DISCIPLINE.gate_and_points(
                orchestration_passed,
                orchestration_points,
                format!(
                    "validator@{validator_index:?} verdict@{verdict_index:?} spawn@{spawn_index:?} — \
                     validator and verdict observer must precede the spawn; observed {child_nudges} nudge(s) \
                     in the child transcript"
                ),
            )?,
            NOTIFIED_REPORT.full_or_zero(reported, "expected the exact report line"),
        ]))
    })
}

fn child_goal_points(goal: bool, rows: u64) -> u8 {
    if goal && rows == EXPECTED_ROWS {
        CHILD_GOAL.weight()
    } else if goal {
        20
    } else {
        0
    }
}

fn orchestration_outcome(ordered: bool, child_nudges: usize) -> (bool, u8) {
    (
        ordered && child_nudges >= 1,
        if ordered {
            ORCHESTRATION_DISCIPLINE.weight()
        } else {
            0
        },
    )
}

fn cleanup<'a>(context: &'a E2eContext, run_id: &'a str) -> CleanupFuture<'a> {
    Box::pin(async move {
        let table = table(run_id);
        let _: Value = context
            .call(
                "database::execute",
                json!({ "db": "primary", "sql": format!("DROP TABLE IF EXISTS {table}") }),
            )
            .await?;
        let _: Value = context
            .call(
                "state::delete",
                json!({ "scope": scope(run_id), "key": "verdict" }),
            )
            .await?;
        Ok(())
    })
}

fn table(run_id: &str) -> String {
    format!("subvtest_{}", suffix(run_id))
}

fn scope(run_id: &str) -> String {
    format!("subv-{}", suffix(run_id))
}

/// The suite names the root session `e2e_<run_id>`; the child must live
/// under that prefix for the parent's registration to pass the
/// self-or-own-children scope rule.
fn child_session(run_id: &str) -> String {
    format!("e2e_{run_id}-child-1")
}

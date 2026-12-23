use serde_json::{Value, json};

use crate::context::E2eContext;

use super::assessment::{self, AssessmentSpec};
use super::{
    CleanupFuture, EvaluationFuture, ExecutionPolicy, ScenarioObservation, ScenarioSpec, common,
};

pub const ID: &str = "timer_observer";

const RESULT_KEY: &str = "result";
const TIMER_OBSERVED: AssessmentSpec = AssessmentSpec::hard_gated(
    "timer_observed",
    30,
    "One relative timer that notifies this session is observed before any result write.",
);
const PARENT_NOTIFIED: AssessmentSpec = AssessmentSpec::hard_gated(
    "parent_notified",
    30,
    "The timer retires after notifying the original session exactly once.",
);
const NOTIFIED_ACTION: AssessmentSpec = AssessmentSpec::hard_gated(
    "notified_action",
    25,
    "The turn the timer notification starts persists the requested result.",
);
const CLEAN_COMPLETION: AssessmentSpec = AssessmentSpec::hard_gated(
    "clean_completion",
    15,
    "The root completes without children, errors, or surviving bindings.",
);
const ASSESSMENTS: &[AssessmentSpec] = &[
    TIMER_OBSERVED,
    PARENT_NOTIFIED,
    NOTIFIED_ACTION,
    CLEAN_COMPLETION,
];

pub fn scenario(run_id: &str) -> ScenarioSpec {
    let names = Names::new(run_id);
    ScenarioSpec {
        id: ID,
        version: 4,
        prompt: format!(
            r#"Test the parent-owned timer control plane in isolated state scope `{scope}`.

Observe exactly one timer that notifies this session, roughly six seconds from now:

- call `harness::observe` on `harness::on-timer` with args `{{ "in_ms": 6000 }}`;
- give it any non-empty top-level label;
- omit `target` so it notifies this session;
- do not spawn a child.

After the observe succeeds, end the turn immediately without writing state.

When the timer notification starts a new turn, write exactly
`{{ "status": "fired" }}` to `{scope}` / `{result_key}`, then respond briefly that the timer
fired. Leave no observer active."#,
            scope = names.scope,
            result_key = RESULT_KEY,
        ),
        filesystem_root: None,
        execution: ExecutionPolicy {
            max_turns: 24,
            max_output_tokens: Some(8_192),
            max_total_tokens: 400_000,
            stuck_timeout_seconds: 120,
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
        let names = Names::new(run_id);
        let expected = json!({ "status": "fired" });
        let observed = common::state_value(
            context
                .call_value(
                    "state::get",
                    json!({ "scope": names.scope, "key": RESULT_KEY }),
                )
                .await?,
        );
        let calls = common::function_calls(&observation.transcript);
        let registrations: Vec<_> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call.function_id == common::OBSERVE)
            .collect();
        let timers: Vec<_> = registrations
            .iter()
            .filter(|(_, call)| is_timer_registration(call))
            .collect();
        let writes: Vec<_> = calls
            .iter()
            .enumerate()
            .filter(|(_, call)| call.function_id == "state::set")
            .collect();
        let exact_write = writes.len() == 1
            && writes[0].1.arguments
                == json!({ "scope": names.scope, "key": RESULT_KEY, "value": expected });
        let timer_observed = registrations.len() == 1
            && timers.len() == 1
            && writes.len() == 1
            && timers[0].0 < writes[0].0;

        let records = common::observer_fired_records(&observation.transcript);
        let timer_fired = records.len() == 1
            && records[0].get("retired").and_then(Value::as_bool) == Some(true)
            && records[0].get("once").and_then(Value::as_bool) == Some(true)
            && records[0].get("target").and_then(Value::as_str) == Some("harness::send");
        let root_only = observation.metrics.totals.sessions == 1
            && calls
                .iter()
                .all(|call| call.function_id != "harness::spawn");
        let active_bindings = common::active_binding_count(context, &names.root_session).await?;
        let no_errors = observation.metrics.totals.function_call_errors == 0;
        let response = observation.response.to_ascii_lowercase();
        let confirmed = response.contains("timer") && response.contains("fired");

        let parent_notified = timer_fired && root_only;
        let notified_action = exact_write && observed == expected;
        let clean_completion = active_bindings == 0 && no_errors && confirmed;

        Ok(assessment::build_evaluation([
            TIMER_OBSERVED.full_or_zero(
                timer_observed,
                format!(
                    "registrations={}, timers={}, writes={}",
                    registrations.len(),
                    timers.len(),
                    writes.len()
                ),
            ),
            PARENT_NOTIFIED.full_or_zero(
                parent_notified,
                format!("timer_fired={timer_fired}, root_only={root_only}"),
            ),
            NOTIFIED_ACTION.full_or_zero(
                notified_action,
                format!("exact_write={exact_write}, observed={observed}"),
            ),
            CLEAN_COMPLETION.full_or_zero(
                clean_completion,
                format!(
                    "active_bindings={active_bindings}, function_errors={}, confirmed={confirmed}",
                    observation.metrics.totals.function_call_errors
                ),
            ),
        ]))
    })
}

fn is_timer_registration(call: &common::ObservedFunctionCall) -> bool {
    common::observes(call, "harness::on-timer")
        && call
            .arguments
            .pointer("/args/in_ms")
            .and_then(Value::as_u64)
            .is_some_and(|in_ms| (3_000..=15_000).contains(&in_ms))
        && call
            .arguments
            .get("label")
            .and_then(Value::as_str)
            .is_some_and(|label| !label.trim().is_empty())
        && common::is_notify_registration(&call.arguments)
}

fn cleanup<'a>(context: &'a E2eContext, run_id: &'a str) -> CleanupFuture<'a> {
    Box::pin(async move {
        let names = Names::new(run_id);
        common::dispose_session_observers(context, &names.root_session).await?;
        let _: Value = context
            .call(
                "state::delete",
                json!({ "scope": names.scope, "key": RESULT_KEY }),
            )
            .await?;
        Ok(())
    })
}

struct Names {
    scope: String,
    root_session: String,
}

impl Names {
    fn new(run_id: &str) -> Self {
        Self {
            scope: format!("e2e:timer:{run_id}"),
            root_session: format!("e2e_{run_id}"),
        }
    }
}

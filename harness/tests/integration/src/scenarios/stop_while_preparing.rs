//! INT-066: `harness::stop` ends a turn that waits for a slow hook before the model is
//! asked, and the turn stays stopped when a new harness process takes over.
//!
//! The controlled function is the hook, and it holds its response. The stop, the end of the
//! turn and the news of it all have to come while it is held. Before the fix the stop waited
//! for the session lock, which a preparing turn holds until its last hook has answered.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-066";
const STOPPED: &str = "Water the beds.";
const NEXT: &str = "Rake the path.";
const REPLY: &str = "raked";
const SCENARIO_MS: u64 = 60_000;
/// Longer than the whole scenario may take: a turn that waits for its hook never ends in it.
const HOOK_TIMEOUT_MS: u64 = 90_000;

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let hook = ControlledFunction::new("{{run_id}}::slow-hook", "Hook that takes its time.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "decision": "continue" }))
        .hold_response();

    Scenario::new(
        ID,
        "stop-while-preparing",
        "Stopping a turn that still waits for a hook ends it at once, and a new harness process leaves it stopped.",
        ScenarioDriver::Direct,
        model,
    )
    .setup_observe(
        "harness::hook::on-pre-turn",
        json!({ "timeout_ms": HOOK_TIMEOUT_MS, "on_error": "fail_open" }),
        hook.id(),
    )
    .send(Send::message(STOPPED).idempotency_key("{{run_id}}:integration-066"))
    .function(hook.clone())
    .stop_held_call()
    .harness_sigkill(&hook, 1, 1_500)
    .terminal_turn_statuses(["cancelled", "completed"])
    .probe_after(
        1,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": NEXT,
            "idempotency_key": "{{run_id}}:integration-066-next"
        }),
    )
    // The only model call: the stopped turn never gets one, not after the restart either.
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([Message::user(STOPPED), Message::user(NEXT)])
                    .without_tools(),
            )
            .respond(Response::text(REPLY, 12, 1)),
    )
    .scenario_timeout_ms(SCENARIO_MS)
    .verify(|run| {
        let control = &run.control;
        anyhow::ensure!(
            control["stop_response"]["stopping"] == true
                && control["status_while_held"]["status"] == "cancelled",
            "the turn was not stopped while its hook was held: {control}"
        );
        let answered = control["answered_ms"].as_u64();
        anyhow::ensure!(
            answered.is_some_and(|ms| ms < 5_000),
            "the stop took {answered:?} ms to answer"
        );
        run.expect_assistant_texts([REPLY])?;
        run.expect_message_counts(2, 1, 0)?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::scenario::FaultKind;

    #[test]
    fn the_hook_is_there_before_the_send_and_outlasts_the_stop() {
        let fixture = scenario();
        let hook = &fixture.setup_calls[0].payload;
        assert_eq!(hook["function_id"], "harness::hook::on-pre-turn");
        let target = fixture.scenario.target.as_ref().unwrap();
        assert_eq!(hook["target"], target.function_id);
        assert!(target.hold_response);
        assert_eq!(hook["args"]["timeout_ms"], HOOK_TIMEOUT_MS);
        assert!(HOOK_TIMEOUT_MS > fixture.scenario.deadlines.scenario_ms);
        let fault = fixture.scenario.fault.as_ref().unwrap();
        assert_eq!(fault.kind, FaultKind::HarnessSigkill);
        assert_eq!(fault.after_target_calls, 1);
        assert_eq!(fault.restart_delay_ms, 1_500);
        assert_eq!(fixture.expected_traces(), 2);
    }
}

//! INT-054 — a person's Stop on a parent parked on its child's report: the
//! child is cancelled, so it never reports, and the parent closes at once,
//! `cancelled` and terminal, with no new turn.
//!
//! The stop waits until the child's request entered its gate, so the child's
//! generation is consumed before the stop cancels it; the gate opens only after
//! the stop, so the child's answer reaches a cancelled turn and is dropped.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Reply with a short greeting.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-054";
    const MESSAGE: &str = "Spawn a child and wait for its reply.";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "stop-parent-waiting-on-child",
        "A person's Stop on a parent parked on its child's report cancels the child and closes \
         the parent at once, with no notification and no new turn.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-054")
            .allow_id(SPAWN),
    )
    .match_any_dispatch()
    // The stop cancels the child mid-generation, so its router call ends in an error span.
    .expects_child_failure()
    .terminal_turn_statuses(["completed"])
    .parked_completions(1)
    .terminal_outside_traces("cancelled")
    .expect_traces(1)
    .call_at_gate_after_parked(
        1,
        "child-hold",
        "harness::stop",
        json!({ "session_id": "{{session_id}}", "quiet_deadlines": true }),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-spawn",
                SPAWN,
                json!({ "task": TASK, "session_id": "{{run_id}}-child" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK }] }),
                    ])
                    .tools_subset([]),
            )
            .gate("child-hold")
            .respond(Response::text("never sent", 4, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("waiting", 4, 1)),
    )
    .verify(|run| {
        anyhow::ensure!(
            run.notifications().is_empty(),
            "a stopped parent must hear nothing from its cancelled child: {:?}",
            run.notifications()
        );
        anyhow::ensure!(
            run.status.get("status").and_then(Value::as_str) == Some("cancelled"),
            "a stopped parent must end cancelled: {}",
            run.status
        );
        anyhow::ensure!(
            run.status.get("expects_wake").and_then(Value::as_bool) == Some(false),
            "a stopped parent must expect no wake: {}",
            run.status
        );
        anyhow::ensure!(
            run.generations_consumed == 3,
            "the stop must start no new turn: {} generations consumed",
            run.generations_consumed
        );
        let child_cancelled = run.traces.spans().any(|span| {
            span.attribute("iii.session.id")
                .is_some_and(|s| s != run.session_id)
                && span.attribute("iii.turn.status") == Some("cancelled")
        });
        anyhow::ensure!(
            child_cancelled,
            "the stop must cancel the parked parent's child: no child step span ended cancelled"
        );
        let transcript = serde_json::to_string(&run.transcript)?;
        anyhow::ensure!(
            !transcript.contains("never sent"),
            "the cancelled child's answer must reach no one: {transcript}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_stops_at_the_childs_gate_before_releasing_it() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 0);
        assert_eq!(fixture.script.generations.len(), 3);
        assert_eq!(fixture.probe_actions.len(), 1);
        let action = &fixture.probe_actions[0];
        assert_eq!(action.after_parked, Some(1));
        assert_eq!(
            action.payload["call"]["function_id"],
            json!("harness::stop")
        );
    }
}

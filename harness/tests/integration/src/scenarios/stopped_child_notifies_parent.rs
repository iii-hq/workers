//! INT-078: a spawned child that is stopped alone: its parent, parked on the
//! child's report, is notified once, `status=cancelled`, and goes on in a turn
//! of its own. The stop comes from no chat, so the report names nobody.
//!
//! The stop waits until the child's request entered its gate; the gate opens
//! only after it, so the child's answer reaches a cancelled turn.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Reply with the number 42.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-078";
    const MESSAGE: &str = "Ask the reader for the number.";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "stopped-child-notifies-parent",
        "A child that is stopped alone notifies the parent parked on its report once, and the \
         parent goes on in a turn of its own.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-078")
            .allow_id(SPAWN),
    )
    .match_any_dispatch()
    // The stop cancels the child mid-generation, so its router call ends in an error span.
    .expects_child_failure()
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(1)
    .call_at_gate_after_parked(
        1,
        "reader-hold",
        "harness::stop",
        json!({ "session_id": "{{run_id}}-reader" }),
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
                json!({
                    "task": TASK,
                    "session_id": "{{run_id}}-reader",
                    "display": { "name": "Reader" }
                }),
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
            .gate("reader-hold")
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
            .respond(Response::text("spawned the reader", 10, 2)),
    )
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("going on without the reader", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["spawned the reader", "going on without the reader"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1
                && notifications[0].starts_with("[notification] child ended: session ")
                && notifications[0].contains("status=cancelled")
                && notifications[0].contains("Reader was stopped and did not finish its task")
                && notifications[0].contains("do not start this task again"),
            "the stopped child must notify its parent once: {notifications:?}"
        );
        // The engine itself delivered the report, as for a child that finished.
        let activations = run
            .spans_named("execute harness::observer::deliver")
            .into_iter()
            .filter_map(|span| span.invocation_input())
            .filter(|input| input["function_id"] == json!("harness::child-report"))
            .count();
        anyhow::ensure!(
            activations == 1,
            "one engine activation of the report observer expected: {activations}"
        );
        anyhow::ensure!(
            run.status.get("observing").and_then(Value::as_bool) == Some(false),
            "the delivered report must leave the parent no longer observing: {}",
            run.status
        );
        let transcript = serde_json::to_string(&run.transcript)?;
        anyhow::ensure!(
            !transcript.contains("never sent"),
            "the stopped child's answer must reach no one: {transcript}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_stops_the_child_at_its_gate_and_expects_the_parents_next_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 4);
        assert_eq!(fixture.probe_actions.len(), 1);
        assert_eq!(fixture.probe_actions[0].after_parked, Some(1));
    }
}

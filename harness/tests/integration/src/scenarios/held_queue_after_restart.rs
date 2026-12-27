//! INT-060: a message that waits behind a turn when the harness dies is held
//! by the next harness process. The turn goes on and ends without it, and only
//! `harness::resume_queued` sends it.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::evidence_data::message_text;
use crate::fixtures::ScenarioFixture;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-060";
    const MESSAGE: &str = "Call the recorder once.";
    // Too short to name the chat's language: a send that does waits for the
    // step that is running, which is what serves it here.
    const QUEUED: &str = "And then?";
    const CALL_ID: &str = "call-1";
    const FIRST_TEXT: &str = "recovered";
    const SECOND_TEXT: &str = "nothing yet";

    let model = Model::scripted("fixture-model");
    let record = ControlledFunction::new(
        "{{run_id}}::record",
        "Record one integration fixture value.",
    )
    .request_schema(json!({
        "type": "object",
        "additionalProperties": false,
        "properties": { "value": { "type": "string" } },
        "required": ["value"]
    }))
    .returns_text("recorded")
    .hold_response();
    let history = [
        Message::user(MESSAGE),
        json!({ "role": "assistant", "content": [{ "type": "function_call", "id": CALL_ID }] }),
        json!({ "role": "function_result", "function_call_id": CALL_ID, "is_error": true }),
        Message::assistant_text(FIRST_TEXT, &model, 20, 2),
        Message::user(QUEUED),
    ];

    Scenario::new(
        ID,
        "held-queue-after-restart",
        "A message queued behind a turn stays held when a new harness process takes over, and is sent by Resume alone.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-060")
            .allow_function(&record),
    )
    .function(record.clone())
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_exact_after_controls([TODO], [record.tool()]),
            )
            .parked_message_held_on_restart(QUEUED, "{{run_id}}:integration-060-queued")
            .respond(Response::function_call(
                CALL_ID,
                &record,
                json!({ "value": "expected" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(history[..3].iter().cloned())
                    .tools_exact_after_controls([TODO], [record.tool()]),
            )
            .respond(Response::text(FIRST_TEXT, 20, 2)),
    )
    // Step 0: a turn of its own.
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(history)
                    .tools_exact_after_controls([TODO], [record.tool()]),
            )
            .respond(Response::text(SECOND_TEXT, 30, 2)),
    )
    .harness_sigkill(&record, 1, 1_500)
    .terminal_turns(2)
    .probe_after_matching(
        1,
        "harness::status",
        json!({ "session_id": "{{session_id}}", "verbose": true }),
        json!({
            "status": "completed",
            "queued": [{
                "held": true,
                "message": { "content": [{ "type": "text", "text": QUEUED }] }
            }]
        }),
    )
    .probe_after_matching(
        1,
        "harness::resume_queued",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "resumed": 1 }),
    )
    // The send's and Resume's; reading the status starts no turn.
    .expect_traces(2)
    .scenario_timeout_ms(60_000)
    .verify(|run| {
        run.expect_assistant_texts([FIRST_TEXT, SECOND_TEXT])?;
        run.expect_message_counts(2, 3, 1)?;
        run.expect_target_calls(1)?;
        run.expect_no_duplicate_messages()?;

        // Written when it was released, not when the first turn went on.
        let said: Vec<String> = run
            .transcript
            .iter()
            .filter_map(|item| item.get("message"))
            .map(message_text)
            .filter(|text| [FIRST_TEXT, QUEUED, SECOND_TEXT].contains(&text.as_str()))
            .collect();
        anyhow::ensure!(
            said == [FIRST_TEXT, QUEUED, SECOND_TEXT],
            "the held message is not between the two replies: {said:?}"
        );
        Ok(())
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::scenario::FaultKind;

    #[test]
    fn queues_a_persons_message_before_the_call_that_dies_with_the_harness() {
        let fixture = scenario();
        let fault = fixture.scenario.fault.as_ref().unwrap();
        assert_eq!(fault.kind, FaultKind::HarnessSigkill);
        assert_eq!(fault.after_target_calls, 1);

        let queued = &fixture.script.generations[0]
            .on_serve
            .as_ref()
            .unwrap()
            .steer;
        assert!(queued.hold_on_restart);
        assert!(queued.idempotency_key.is_some());

        let called: Vec<_> = (fixture.probe_actions.iter())
            .map(|action| (action.after_turns, action.function_id.as_str()))
            .collect();
        assert_eq!(
            called,
            [(1, "harness::status"), (1, "harness::resume_queued")]
        );
        assert_eq!(fixture.expected_traces(), 2);
    }
}

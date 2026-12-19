//! INT-057 — a `harness::todo` list with no open item, beside reply text,
//! ends the turn on that reply.
//!
//! The first generation answers in text and, in the same message, closes its
//! list. The turn loop answers the call and ends the turn with no further
//! model call: a second `router::chat` is an `unexpected_call` that fails the
//! turn.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-057";
const MESSAGE: &str = "The login form rejects valid emails; fix it.";
const REPLY: &str = "The email check now accepts plus addresses.";

pub(super) fn scenario() -> ScenarioFixture {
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
    .returns_text("recorded");

    Scenario::new(
        ID,
        "todo-ends-turn",
        "A harness::todo list with every item completed, beside reply text, is answered by the \
         turn loop and ends the turn on the reply with one model call.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-057")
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
            .respond(Response::text_and_function_call_raw(
                REPLY,
                "call-todo",
                TODO,
                json!({ "items": [{ "label": "Fix the form", "status": "completed" }] }),
                8,
                6,
            )),
    )
    .verify(|run| {
        anyhow::ensure!(
            run.generations_consumed == 1,
            "expected one router call (the turn ends on the reply), got {}",
            run.generations_consumed
        );
        let results = run.function_results(TODO);
        anyhow::ensure!(
            results.len() == 1,
            "expected one harness::todo result, got {}",
            results.len()
        );
        anyhow::ensure!(
            results[0]["is_error"] == json!(false),
            "the harness::todo call failed: {}",
            results[0]
        );
        run.expect_assistant_texts([REPLY])?;
        let status = &run.status["todo"]["items"][0]["status"];
        anyhow::ensure!(
            status == "completed",
            "harness::status does not hold the closed list: {}",
            run.status["todo"]
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_one_reply_that_closes_its_list() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 1);
        let script = serde_json::to_string(&fixture.script.generations[0]).unwrap();
        assert!(script.contains(TODO), "{script}");
        assert!(script.contains("Fix the form"), "{script}");
        assert!(script.contains("plus addresses"), "{script}");
    }
}

//! UI-010 — after `/clear` in the Console, the next request holds nothing from before.

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "UI-010";
    const FIRST_MESSAGE: &str = "Remember the word lantern.";
    const FIRST_TEXT: &str = "I will remember lantern.";
    const SECOND_MESSAGE: &str = "Which word was it?";
    const SECOND_TEXT: &str = "No word was said in this session.";

    Scenario::new(
        ID,
        "console-fresh-session",
        "After a turn, the Console sends /clear and then a message: the chat keeps what was \
         said, and the request of the second turn holds the new message alone.",
        ScenarioDriver::Playground,
        Model::scripted("fixture-model"),
    )
    .send(Send::message(FIRST_MESSAGE).idempotency_key("{{run_id}}:ui-010"))
    .terminal_turns(2)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(FIRST_MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::text(FIRST_TEXT, 10, 6)),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("agent_call")
                    // Exact: one more message from before, and nothing is answered.
                    .messages_exact([Message::user(SECOND_MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::text(SECOND_TEXT, 10, 8)),
    )
    .scenario_timeout_ms(60_000)
    .verify(|run| {
        run.expect_assistant_texts([FIRST_TEXT, SECOND_TEXT])?;
        run.expect_message_counts(2, 2, 0)?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

//! UI-080 — the row at the end of a chat, with the real shell behind it.
//!
//! Driven by Playwright (`ade/web/e2e/waiting-row.spec.ts`): after the conversation's one
//! turn the test starts commands in it through the real `ide` worker, and the Console shows
//! and stops them. INT-080 holds the harness alone to the same.

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const SET_DESCRIPTION: &str = "harness::set-description";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "UI-080";
    const MESSAGE: &str = "Say hello.";

    Scenario::new(
        ID,
        "console-waiting-row",
        "The Console shows at the end of a chat what the real shell runs for it, and stops it.",
        ScenarioDriver::Playground,
        Model::scripted("fixture-model"),
    )
    .shell()
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:ui-080")
            .allow_id(SET_DESCRIPTION),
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
            .respond(Response::text("Hello.", 4, 2)),
    )
    .verify(|run| run.expect_no_duplicate_messages())
    .build()
}

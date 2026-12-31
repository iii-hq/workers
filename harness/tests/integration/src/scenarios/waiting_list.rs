//! INT-089 — what a chat waits for, with the real shell.
//!
//! The run's conversation answers one message. The probe then starts commands in it
//! through the real `ide` worker and reads `harness::waiting::list` as a client does: once,
//! and again only when `harness::on-waiting-changed` rings. One command ends by itself, one
//! is stopped, and one opens a port, turns into a server and is stopped as that.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::{ScenarioFixture, WAITING_LIST_ACTION};

const SET_DESCRIPTION: &str = "harness::set-description";
const HELLO: &str = "Say hello.";
const HELLO_REPLY: &str = "Hello.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-089";

    Scenario::new(
        ID,
        "waiting-list",
        "The list of what a chat waits for names the commands the real shell runs for it, \
         rings when one ends, becomes a server or is stopped, and stops one.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .shell()
    .send(
        Send::message(HELLO)
            .idempotency_key("{{run_id}}:integration-080")
            .allow_id(SET_DESCRIPTION),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(HELLO)])
                    .tools_subset([]),
            )
            .respond(Response::text(HELLO_REPLY, 4, 2)),
    )
    .probe_after(1, WAITING_LIST_ACTION, json!({}))
    .expect_traces(1)
    .verify(|run| {
        run.expect_assistant_texts([HELLO_REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

//! INT-070 — a side chat of an ACP agent's conversation runs in that agent.
//!
//! The run's own conversation is iii's and answers one message. The probe then
//! talks to the runner's scripted agent through the real acp-client
//! (`harness::send { harness: "acp-scripted" }`), picks the agent's mode
//! `auto`, opens a side chat (`harness::side-chat::open`) and asks in it. The
//! agent answers with what it got: the side chat's agent, a process of its
//! own, runs in `auto` and has the conversation's messages in its prompt.
//! Nothing reaches the conversation, and the router serves none of it.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::{ACP_SIDE_CHAT_ACTION, ScenarioFixture};

const SET_DESCRIPTION: &str = "harness::set-description";
const HELLO: &str = "Say hello.";
const HELLO_REPLY: &str = "Hello.";
const MESSAGE: &str = "The webhook retries five times; explain why.";
const SIDE_MESSAGE: &str = "Why five attempts and not eight?";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-070";

    Scenario::new(
        ID,
        "acp-side-chat",
        "A side chat of a conversation with an ACP agent runs in that agent, in the mode picked \
         in the conversation and with its messages, and writes nothing into it.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .acp_agent()
    .send(
        Send::message(HELLO)
            .idempotency_key("{{run_id}}:integration-070")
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
    .probe_after(
        1,
        ACP_SIDE_CHAT_ACTION,
        json!({ "message": MESSAGE, "side_message": SIDE_MESSAGE }),
    )
    // The floor counts the run's own session; the agent's two are others.
    .expect_traces(1)
    .verify(|run| {
        run.expect_assistant_texts([HELLO_REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

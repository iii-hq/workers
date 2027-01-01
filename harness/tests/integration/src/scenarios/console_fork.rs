//! UI-015 — a chat the Console forks goes on by itself, on the same prefix.
//!
//! Driven by Playwright (`ade/web/e2e/fork.spec.ts`). The Console sends the
//! first message itself, so that both chats run with the options a person's
//! have; it then forks the chat at the reply (`harness::fork`) and sends
//! `SIDE_MESSAGE` in the copy. The run waits until the router served that second
//! generation (`await_generations`).
//!
//! `verify` is INT-046's, without the notice that only a side chat gets: the
//! copy's router request carries the original's system prompt, system sections
//! and tools, its history starts with the original's up to the reply, nothing
//! reaches the original, and exactly two generations ran.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send, Tool};
use super::side_chat_same_prefix::{MESSAGE, REPLY, SET_DESCRIPTION, SIDE_REPLY, verify_copy};
use crate::fixtures::ScenarioFixture;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "UI-015";

    // The Console words the prompt; `verify` holds that both are the same.
    let request = || {
        Request::new()
            .turn_request_step(0)
            .system_prompt_regex("agent_call")
            .tools_subset([Tool::named("agent_call")])
    };
    Scenario::new(
        ID,
        "console-fork",
        "The Console sends a message, forks the chat at the reply and sends in the copy: the \
         copy's request carries the original's system prompt, system sections, tools and history, \
         nothing reaches the original, and the run makes two model calls.",
        ScenarioDriver::Playground,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:ui-015")
            .allow_id(SET_DESCRIPTION)
            .agent_call(),
    )
    .generation(
        Generation::new(1)
            .expect(request().messages_exact([Message::user(MESSAGE)]))
            .respond(Response::text(REPLY, 10, 6)),
    )
    .generation(
        Generation::new(2)
            .expect(request().messages_subset([
                Message::user(MESSAGE),
                json!({ "role": "assistant",
                        "content": [{ "type": "text", "text": REPLY }] }),
            ]))
            .respond(Response::text(SIDE_REPLY, 12, 6)),
    )
    // The copy is not the tracked session: its turn completes where no observer
    // of the run listens, so the run waits on the router instead.
    .await_generations()
    // The browser makes two copies in one run and stops it when it is done.
    .scenario_timeout_ms(60_000)
    .verify(|run| verify_copy(run, 0))
    .build()
}

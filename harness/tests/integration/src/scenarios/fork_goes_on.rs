//! INT-071 — a forked chat goes on by itself, on the original's prompt cache.
//!
//! The conversation runs one turn. The probe then types a draft in it, forks it
//! (`harness::fork`) with other words waiting in the copy, asks for the same
//! fork again, and sends a message in the copy. The copy holds the messages, its
//! words and a title of its own; the same key makes no second copy; the original
//! keeps its entries and its draft. The copy's first router request carries the
//! original's system prompt, system sections and tools, and its history starts
//! with the original's: `verify` is INT-046's, which holds the same of a side
//! chat.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Model, Scenario, Send};
use super::side_chat_same_prefix::{
    MESSAGE, SET_DESCRIPTION, SIDE_MESSAGE, conversation_generation, side_chat_generation,
    verify_side_chat,
};
use crate::fixtures::{FORK_ACTION, ScenarioFixture};

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-071";

    Scenario::new(
        ID,
        "fork-goes-on",
        "A fork of a conversation holds its messages and the words it was made with, answers the \
         next message with the conversation's system prompt, tools and history, and adds nothing \
         to the conversation, whose own draft stays.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-071")
            .allow_id(SET_DESCRIPTION),
    )
    .generation(conversation_generation())
    .probe_after(
        1,
        FORK_ACTION,
        json!({ "draft": "Try it with a queue instead.", "message": SIDE_MESSAGE }),
    )
    .generation(side_chat_generation())
    // The copy's turn traces under its own session, not the run's.
    .expect_traces(1)
    .verify(verify_side_chat)
    .build()
}

//! INT-060 — a conversation hears when what it may call changes, both ways.
//! The list a session starts with is frozen into its system prompt; a later
//! turn under another policy used to say nothing of an open one, and the
//! model went on refusing work it could do by then (D-87).
//!
//! Turn 1 may only record. Turn 2 may call everything but `state::delete`,
//! and its first request ends by saying that the list is over and what holds
//! now. Turn 3 runs under the same policy and hears nothing. Turn 4 is back to
//! the first list, and hears that. The system prompt never changes.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::evidence_data::message_text;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-060";
const FIRST: &str = "Look at the fixture.";
const OPEN: &str = "Now change it.";
const SAME: &str = "Change it once more.";
const BACK: &str = "Only look again.";
const OVER: &str = "What you may call has changed: every earlier list of functions";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let record = ControlledFunction::new(
        "{{run_id}}::record",
        "Record one integration fixture value.",
    )
    .returns_text("recorded");
    let reads = json!({ "allow": ["{{run_id}}::record"], "expose": "agent_call" });
    let open = json!({ "allow": ["*"], "deny": ["state::delete"], "expose": "agent_call" });
    let send = |key: &str, message: &str, functions: &Value| {
        json!({
            "session_id": "{{session_id}}",
            "message": message,
            "idempotency_key": format!("{{{{run_id}}}}:integration-060-{key}"),
            "options": { "functions": functions }
        })
    };
    let turn = |ordinal: u64, said: &str, reply: &str| {
        Generation::new(ordinal)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("(?s).+")
                    .messages_subset([Message::user(FIRST)])
                    .tools_subset([]),
            )
            .respond(Response::text(reply, 10, said.len() as u64))
    };

    Scenario::new(
        ID,
        "policy-change-notice",
        "A turn under a wider policy than the session's first tells the model that the earlier list no longer holds and what does now; the next turn under the same policy says nothing, and one back under the first list says so.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(FIRST)
            .idempotency_key("{{run_id}}:integration-060")
            .agent_call()
            .allow_function(&record),
    )
    .function(record.clone())
    .terminal_turns(4)
    .probe_after(1, "harness::send", send("b", OPEN, &open))
    .probe_after(2, "harness::send", send("c", SAME, &open))
    .probe_after(3, "harness::send", send("d", BACK, &reads))
    .generation(turn(1, FIRST, "looked"))
    .generation(turn(2, OPEN, "changed"))
    .generation(turn(3, SAME, "changed again"))
    .generation(turn(4, BACK, "looked again"))
    .verify(|run| {
        run.expect_assistant_texts(["looked", "changed", "changed again", "looked again"])?;
        let openers: Vec<Value> = run
            .step_zero_requests()
            .into_iter()
            .filter(|request| request["session_id"] == run.session_id.as_str())
            .collect();
        anyhow::ensure!(openers.len() == 4, "{} turns, not 4", openers.len());
        // What each turn's first request says of the policy, in the order it was said.
        let told = |request: &Value| -> Vec<String> {
            request["messages"]
                .as_array()
                .into_iter()
                .flatten()
                .map(message_text)
                .filter(|text| text.contains(OVER))
                .collect()
        };
        let told: Vec<Vec<String>> = openers.iter().map(told).collect();
        anyhow::ensure!(
            told.iter().map(Vec::len).eq([0, 1, 1, 2]),
            "told of the policy {:?} times",
            told.iter().map(Vec::len).collect::<Vec<_>>()
        );
        anyhow::ensure!(
            told[1][0].contains(
                "allows every function except these, which are denied: state::delete."
            ) && !told[1][0].contains("allows ONLY"),
            "the wider policy: {:?}",
            told[1][0]
        );
        anyhow::ensure!(
            told[3][1].contains("Your dispatch policy allows ONLY these functions:")
                && told[3][1].contains("::record"),
            "back to the first list: {:?}",
            told[3][1]
        );
        anyhow::ensure!(
            openers
                .iter()
                .all(|request| request["system_prompt"] == openers[0]["system_prompt"]),
            "the system prompt changed"
        );
        // The tools follow the policy; nothing already said does.
        let rewritten: Vec<_> = run
            .append_only_violations()
            .into_iter()
            .filter(|(_, what)| what != "tools changed")
            .collect();
        anyhow::ensure!(rewritten.is_empty(), "rewritten: {rewritten:?}");
        Ok(())
    })
    .build()
}

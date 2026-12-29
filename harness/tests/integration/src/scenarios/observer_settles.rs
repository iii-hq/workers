//! INT-093 — "and settle this once X has happened": an observer whose target
//! is `harness::settle` settles the conversation it belongs to, through the
//! real `session::settle`, and no turn starts for it.
//!
//! The event is an ordinary one, a key in the state store. It names another
//! conversation, which must not matter.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SETTLE: &str = "harness::settle";
const ON_CHANGED: &str = "state::on-changed";
const SCOPE: &str = "e2e-093";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-093";
    const MESSAGE: &str = "Settle this once the release is out.";

    let model = Model::scripted("fixture-model");
    let record =
        ControlledFunction::new("{{run_id}}::record", "Record that a conversation settled.")
            .request_schema(json!({ "type": "object" }))
            .returns_text("recorded");
    let rule = json!({
        "function_id": ON_CHANGED,
        "filters": { "input.scope": { "$eq": SCOPE } },
        "target": { "function_id": SETTLE },
        "once": true
    });

    Scenario::new(
        ID,
        "observer-settles",
        "An observer whose target is harness::settle settles its own conversation when its event \
         comes, and no turn starts.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-093")
            .allow_id(OBSERVE)
            .allow_id(SETTLE)
            // An agent observes only what its policy allows.
            .allow_id(ON_CHANGED),
    )
    .function(record.clone())
    // It takes no args; the run has no other conversation.
    .probe_observe_after(1, "session::on-settled-changed", Value::Null, record.id())
    .probe_after(
        1,
        "state::set",
        json!({ "scope": SCOPE, "key": "release", "value": { "session_id": "s_other" } }),
    )
    .await_target_calls(1)
    // The one turn that made the rule.
    .expect_traces(1)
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
                "call-observe",
                OBSERVE,
                rule,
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
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result",
                                "function_call_id": "call-observe", "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("I will.", 10, 2)),
    )
    .verify(|run| {
        run.expect_target_calls(1)?;
        let told = &run.target_calls[0]["input"];
        anyhow::ensure!(
            told["session_id"] == run.session_id && told["settled"] == true && told["by"] == "rule",
            "the rule did not settle its own conversation: {told}"
        );
        run.expect_assistant_texts(["I will."])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_event_comes_after_the_only_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 2);
        assert_eq!(fixture.await_target_calls, Some(1));
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(fixture.probe_actions.len(), 2);
        assert!(
            fixture
                .probe_actions
                .iter()
                .all(|action| action.after_turns == 1)
        );
    }
}

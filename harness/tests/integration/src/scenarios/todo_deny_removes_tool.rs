//! INT-059 — a deny on `harness::todo` takes the tool away.
//!
//! The send allows a recorder and denies `harness::todo`: the tool is not
//! offered, the policy line names it as deny-listed, and a forged call is
//! refused by policy without storing a list.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-059";
const MESSAGE: &str = "Fix the login form without a plan.";
const REPLY: &str = "The login form is fixed.";
const DENIED_PROMPT: &str = "(?s)Deny-listed on top: harness::todo\\.";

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
        "todo-deny-removes-tool",
        "A deny on harness::todo keeps it out of the tools and names it as deny-listed in the \
         policy line; a forged call is refused by policy and no list is stored.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-059")
            .allow_function(&record)
            .deny_id(TODO),
    )
    .function(record.clone())
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_regex(DENIED_PROMPT)
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_exact([record.tool()]),
            )
            .respond(Response::function_call_raw(
                "call-todo",
                TODO,
                json!({ "items": [{ "label": "Fix the form", "status": "in_progress" }] }),
                8,
                6,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_regex(DENIED_PROMPT)
                    .messages_subset([Message::user(MESSAGE)])
                    .tools_exact([record.tool()]),
            )
            .respond(Response::text(REPLY, 12, 4)),
    )
    .verify(|run| {
        let results = run.function_results(TODO);
        anyhow::ensure!(
            results.len() == 1,
            "expected one harness::todo result, got {}",
            results.len()
        );
        anyhow::ensure!(
            results[0]["details"]["error"] == "policy_denied",
            "the forged harness::todo call was not refused by policy: {}",
            results[0]
        );
        anyhow::ensure!(
            run.status.get("todo").is_none(),
            "a denied harness::todo call stored a list: {}",
            run.status["todo"]
        );
        run.expect_target_calls(0)?;
        run.expect_assistant_texts([REPLY])
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::script::JsonMatcherV1;

    #[test]
    fn denies_the_list_tool_on_the_wire_and_in_the_prompt() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let policy = fixture.scenario.send.options.functions.as_ref().unwrap();
        assert_eq!(policy.deny, [TODO]);
        assert_eq!(policy.allow, ["{{run_id}}::record"]);
        assert_eq!(fixture.script.generations.len(), 2);
        for generation in &fixture.script.generations {
            let JsonMatcherV1::Regex { pattern } = &generation.match_.system_prompt else {
                panic!("the denied prompt is matched by regex")
            };
            assert!(
                regex::Regex::new(pattern).unwrap().is_match(
                    "allows ONLY these functions: x. Deny-listed on top: harness::todo. "
                )
            );
        }
    }
}

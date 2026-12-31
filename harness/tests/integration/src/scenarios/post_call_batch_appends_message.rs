//! INT-074 — a `harness::hook::on-post-call-batch` observer is asked once for
//! a reply with two calls, with both of them, and the message it adds with
//! `mutations.append_messages` stands after both results in the next request.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const ON_POST_CALL_BATCH: &str = "harness::hook::on-post-call-batch";
const SET: &str = "state::set";
const FIRST_CALL: &str = "call-first";
const SECOND_CALL: &str = "call-second";
const ADDED: &str = "The linter found nothing in either value.";
const FINAL_TEXT: &str = "both values are written";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-074";
    const MESSAGE: &str = "Write both values.";

    let model = Model::scripted("fixture-model");
    let hook = ControlledFunction::new("{{run_id}}::lint", "Lints what a reply's calls wrote.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({
            "decision": "continue",
            "mutations": { "append_messages": [Message::user(ADDED)] }
        }));
    let write = |key: &str| json!({ "scope": "{{run_id}}", "key": key, "value": { "ok": true } });

    Scenario::new(
        ID,
        "post-call-batch-appends-message",
        "A post-call-batch hook is asked once for a reply with two calls, and the model reads \
         its message after both results.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-074")
            .allow_id(SET),
    )
    .expect_traces(1)
    // The first reply waits until the hook is active.
    .probe_observe_after(0, ON_POST_CALL_BATCH, json!({}), hook.id())
    .probe_after(0, GATE_ACTION, json!({ "gate": "hook-active" }))
    .function(hook)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .gate("hook-active")
            .respond(Response::function_calls_raw(
                vec![
                    (FIRST_CALL, SET, write("first")),
                    (SECOND_CALL, SET, write("second")),
                ],
                16,
                8,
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
                        json!({ "role": "function_result", "function_call_id": FIRST_CALL,
                                "is_error": false }),
                        json!({ "role": "function_result", "function_call_id": SECOND_CALL,
                                "is_error": false }),
                        Message::user(ADDED),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text(FINAL_TEXT, 24, 5)),
    )
    .verify(|run| {
        run.expect_assistant_texts([FINAL_TEXT])?;
        run.expect_target_calls(1)?;
        let asked = &run.target_calls[0];
        let calls: Vec<&str> = asked["calls"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|call| call["id"].as_str())
            .collect();
        anyhow::ensure!(
            calls == [FIRST_CALL, SECOND_CALL],
            "the hook must get both calls of the reply: {asked}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::script::JsonMatcherV1;

    #[test]
    fn pins_the_hooks_message_after_both_results() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let JsonMatcherV1::Subset { expected, .. } = &fixture.script.generations[1].match_.messages
        else {
            panic!("the history must be a positional subset")
        };
        let roles: Vec<&str> = expected
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|message| message["role"].as_str())
            .collect();
        assert_eq!(
            roles,
            [
                "user",
                "assistant",
                "function_result",
                "function_result",
                "user"
            ]
        );
        assert_eq!(expected[4]["content"][0]["text"], ADDED);
    }
}

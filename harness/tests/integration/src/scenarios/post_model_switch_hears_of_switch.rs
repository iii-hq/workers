//! INT-076 — a `harness::hook::on-post-model-switch` observer hears once of a
//! turn that took another model than the last one had, with both models and
//! the new turn. The turn's request goes to the new model.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;
use crate::types::script::JsonMatcherV1;

const ON_POST_MODEL_SWITCH: &str = "harness::hook::on-post-model-switch";
const MODEL: &str = "fixture-model";
const OTHER_MODEL: &str = "other-model";
const PROVIDER: &str = "scripted";
const FIRST_TEXT: &str = "ready";
const SECOND_TEXT: &str = "still ready";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-076";
    const FIRST_MESSAGE: &str = "Say ready.";
    const SECOND_MESSAGE: &str = "Go on with the other model.";

    let model = Model::scripted(MODEL);
    let hook = ControlledFunction::new("{{run_id}}::note_switch", "Notes every model switch.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "decision": "continue" }));

    let mut fixture = Scenario::new(
        ID,
        "post-model-switch-hears-of-switch",
        "A post-model-switch hook hears once of the turn that took another model, with both \
         models.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(FIRST_MESSAGE)
            .idempotency_key("{{run_id}}:integration-076")
            .without_functions(),
    )
    // The scripted catalog has one model. Without these limits
    // context-manager falls back to 8k for the other one, too few for the
    // default prompt.
    .stand_in_function(
        "router::models::budget",
        json!({
            "model": model,
            "effective_max_output_tokens": model.max_output_tokens
        }),
    )
    .terminal_turns(2)
    .expect_traces(2)
    .await_target_calls(1)
    .probe_observe_after(1, ON_POST_MODEL_SWITCH, json!({}), hook.id())
    .probe_after(
        1,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": SECOND_MESSAGE,
            "model": OTHER_MODEL,
            "provider": PROVIDER,
            "idempotency_key": "{{run_id}}:integration-076-b"
        }),
    )
    .function(hook)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(FIRST_MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::text(FIRST_TEXT, 8, 2)),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        Message::user(FIRST_MESSAGE),
                        json!({ "role": "assistant" }),
                        Message::user(SECOND_MESSAGE),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text(SECOND_TEXT, 12, 3)),
    )
    .verify(|run| {
        run.expect_assistant_texts([FIRST_TEXT, SECOND_TEXT])?;
        run.expect_target_calls(1)?;
        let told = &run.target_calls[0];
        anyhow::ensure!(
            told["session_id"] == json!(run.session_id)
                && told["turn_id"] == json!(run.turn_id)
                && told["switch"]
                    == json!({
                        "from": { "model": MODEL, "provider": PROVIDER },
                        "to": { "model": OTHER_MODEL, "provider": PROVIDER }
                    }),
            "the hook must get the new turn and both models: {told}"
        );
        run.expect_no_duplicate_messages()
    })
    .build();
    // The builder expects the scenario's one model in every request.
    fixture.script.generations[1].match_.model = JsonMatcherV1::Exact {
        expected: json!(OTHER_MODEL),
        normalize: None,
    };
    fixture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_hook_before_the_switch_and_expects_the_other_model() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert_eq!(fixture.await_target_calls, Some(1));
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.after_turns, action.function_id.as_str()))
            .collect();
        assert_eq!(
            actions,
            [(1, crate::fixtures::OBSERVE_ACTION), (1, "harness::send")]
        );
        let models: Vec<_> = fixture
            .script
            .generations
            .iter()
            .map(|generation| {
                let JsonMatcherV1::Exact { expected, .. } = &generation.match_.model else {
                    panic!("the model must be exact")
                };
                expected.as_str()
            })
            .collect();
        assert_eq!(models, [Some(MODEL), Some(OTHER_MODEL)]);
    }
}

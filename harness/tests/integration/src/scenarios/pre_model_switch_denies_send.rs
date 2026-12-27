//! INT-077 — a `harness::hook::on-pre-model-switch` observer that answers
//! `deny` refuses the send that names another model: the caller reads
//! `model_switch_refused` with the hook's reason, and the conversation keeps
//! its one turn. The hook is asked once, with both models.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

const ON_PRE_MODEL_SWITCH: &str = "harness::hook::on-pre-model-switch";
const FUNCTION_CALL: &str = "harness::function::call";
const SEND: &str = "harness::send";
const CALLER: &str = "{{run_id}}-caller";
const MODEL: &str = "fixture-model";
const OTHER_MODEL: &str = "other-model";
const PROVIDER: &str = "scripted";
const REASON: &str = "This chat stays on its model.";
const REPLY: &str = "ready";
const REFUSED_MESSAGE: &str = "Go on with the other model.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-077";
    const MESSAGE: &str = "Say ready.";

    let hook = ControlledFunction::new("{{run_id}}::keep_model", "Refuses every model switch.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "decision": "deny", "reason": REASON }));

    Scenario::new(
        ID,
        "pre-model-switch-denies-send",
        "A pre-model-switch hook that denies refuses the send that names another model, and \
         nothing of it reaches the conversation.",
        ScenarioDriver::Direct,
        Model::scripted(MODEL),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-075")
            .without_functions(),
    )
    // The caller's turn record: its policy allows the send.
    .setup_call(
        "state::set",
        json!({
            "scope": "harness_turn",
            "key": CALLER,
            "value": {
                "turn_id": "t-caller", "session_id": CALLER, "status": "completed",
                "step": 0, "turn_count": 1, "depth": 0,
                "options": {
                    "model": MODEL, "max_turns": 4,
                    "functions": { "allow": [SEND] }
                },
                "created_at": 1, "updated_at": 1
            }
        }),
        json!({}),
    )
    .expect_traces(1)
    .probe_observe_after(1, ON_PRE_MODEL_SWITCH, json!({}), hook.id())
    // A probe call that fails ends the run. `harness::function::call` answers
    // with the failure as a result instead.
    .probe_after_matching(
        1,
        FUNCTION_CALL,
        json!({
            "session_id": CALLER,
            "call": {
                "id": "call-send",
                "function_id": SEND,
                "arguments": {
                    "session_id": "{{session_id}}",
                    "message": REFUSED_MESSAGE,
                    "model": OTHER_MODEL,
                    "provider": PROVIDER
                }
            }
        }),
        json!({
            "is_error": true,
            "details": { "error": {
                "code": "model_switch_refused",
                "message": format!(
                    "{SEND}: A hook stopped the switch to {OTHER_MODEL}: {REASON}"
                )
            } }
        }),
    )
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
            .respond(Response::text(REPLY, 8, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts([REPLY])?;
        run.expect_target_calls(1)?;
        let asked = &run.target_calls[0];
        anyhow::ensure!(
            asked["session_id"] == json!(run.session_id)
                && asked["turn_id"] == json!(run.turn_id)
                && asked["switch"]
                    == json!({
                        "from": { "model": MODEL, "provider": PROVIDER },
                        "to": { "model": OTHER_MODEL, "provider": PROVIDER }
                    }),
            "the hook must get the conversation's last turn and both models: {asked}"
        );
        anyhow::ensure!(
            run.status["turn_id"] == json!(run.turn_id),
            "the refused send must start no turn: {}",
            run.status
        );
        anyhow::ensure!(
            !json!(run.transcript).to_string().contains(REFUSED_MESSAGE),
            "the refused message must not be in the transcript: {:?}",
            run.transcript
        );
        let requests = run.router_evidence["calls"].as_array().map_or(0, Vec::len);
        anyhow::ensure!(
            requests == 1,
            "only the first turn may ask the model, got {requests} requests"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_hook_before_the_send_and_expects_its_refusal() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 1);
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.after_turns, action.function_id.as_str()))
            .collect();
        assert_eq!(
            actions,
            [(1, crate::fixtures::OBSERVE_ACTION), (1, FUNCTION_CALL)]
        );
        let send = &fixture.probe_actions[1];
        assert_eq!(send.payload["call"]["arguments"]["model"], OTHER_MODEL);
        assert!(send.expected_output.is_some());
    }
}

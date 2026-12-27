//! INT-073 — a `harness::hook::on-pre-subagent` observer that answers `deny`
//! starts no sub-agent: the session the spawn names never exists, and the
//! parent's model reads the hook's reason as the call's error.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const ON_PRE_SUBAGENT: &str = "harness::hook::on-pre-subagent";
const SPAWN: &str = "harness::spawn";
const CALL_ID: &str = "call-spawn";
const CHILD: &str = "{{run_id}}-reader";
const REASON: &str = "No sub-agents during a release.";
const FINAL_TEXT: &str = "the reader may not start";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-073";
    const MESSAGE: &str = "Ask the reader for the number.";

    let model = Model::scripted("fixture-model");
    let hook = ControlledFunction::new("{{run_id}}::refuse", "Refuses every sub-agent.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "decision": "deny", "reason": REASON }));

    Scenario::new(
        ID,
        "pre-subagent-denies-spawn",
        "A pre-subagent hook that denies starts no sub-agent, and the parent's model reads why.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-073")
            .allow_id(SPAWN),
    )
    .expect_traces(1)
    // The first reply waits until the hook is active.
    .probe_observe_after(0, ON_PRE_SUBAGENT, json!({}), hook.id())
    .probe_after(0, GATE_ACTION, json!({ "gate": "hook-active" }))
    // `null`: session-manager knows no such session.
    .probe_after_matching(
        1,
        "session::get",
        json!({ "session_id": CHILD }),
        Value::Null,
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
            .gate("hook-active")
            .respond(Response::function_call_raw(
                CALL_ID,
                SPAWN,
                json!({ "task": "Reply with the number 42.", "session_id": CHILD }),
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
                        json!({ "role": "function_result", "function_call_id": CALL_ID,
                                "is_error": true }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text(FINAL_TEXT, 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts([FINAL_TEXT])?;
        run.expect_target_calls(1)?;
        let read = &run.router_evidence["calls"][1]["request"]["messages"];
        anyhow::ensure!(
            read.to_string().contains(REASON),
            "the parent's model must read the hook's reason: {read}"
        );
        anyhow::ensure!(
            run.status["children"] == json!([]),
            "the parent must have no sub-agent: {}",
            run.status
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_hook_before_the_spawn_and_looks_for_the_session_after_the_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.after_turns, action.function_id.as_str()))
            .collect();
        assert_eq!(
            actions,
            [
                (0, crate::fixtures::OBSERVE_ACTION),
                (0, GATE_ACTION),
                (1, "session::get")
            ]
        );
        assert!(fixture.probe_actions[2].expected_output.is_some());
    }
}

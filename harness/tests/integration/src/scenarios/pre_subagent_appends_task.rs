//! INT-072 — what a `harness::hook::on-pre-subagent` observer adds with
//! `mutations.append_task` is part of the task the sub-agent starts with. The
//! hook is asked once, with the task as the parent wrote it and the parent's
//! session.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const ON_PRE_SUBAGENT: &str = "harness::hook::on-pre-subagent";
const SPAWN: &str = "harness::spawn";
const CALL_ID: &str = "call-spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Reply with the number 42.";
const ADDED: &str = "Answer in one line.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-072";
    const MESSAGE: &str = "Ask the reader for the number.";

    let model = Model::scripted("fixture-model");
    let hook = ControlledFunction::new("{{run_id}}::add_rule", "Adds a rule to every task.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({
            "decision": "continue",
            "mutations": { "append_task": ADDED }
        }));

    Scenario::new(
        ID,
        "pre-subagent-appends-task",
        "A pre-subagent hook is asked once per spawn, and the sub-agent's first request holds \
         the task with the hook's addition.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-072")
            .allow_id(SPAWN),
    )
    .match_any_dispatch()
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(1)
    // The first reply waits until the hook is active.
    .probe_observe_after(0, ON_PRE_SUBAGENT, json!({}), hook.id())
    .probe_after(0, GATE_ACTION, json!({ "gate": "hook-active" }))
    .release_gate_after_parked(1, "reader-hold")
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
                json!({ "task": TASK, "session_id": "{{run_id}}-reader" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([Message::user(&format!("{TASK}\n\n{ADDED}"))])
                    .tools_subset([]),
            )
            .gate("reader-hold")
            .respond(Response::text("42", 10, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result", "function_call_id": CALL_ID,
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("spawned the reader", 10, 2)),
    )
    // The child's report starts the parent's last turn.
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("the reader says 42", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["spawned the reader", "the reader says 42"])?;
        run.expect_target_calls(1)?;
        let asked = &run.target_calls[0];
        anyhow::ensure!(
            asked["session_id"] == json!(run.session_id)
                && asked["subagent"]["task"] == json!(TASK)
                && asked["subagent"]["function_call_id"] == json!(CALL_ID),
            "the hook must get the parent's session, its call and the task: {asked}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observes_the_hook_before_the_spawn_and_pins_the_added_text() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| action.function_id.as_str())
            .collect();
        assert_eq!(
            actions,
            [crate::fixtures::OBSERVE_ACTION, GATE_ACTION, GATE_ACTION]
        );
        let child = serde_json::to_string(&fixture.script.generations[1].match_).unwrap();
        assert!(child.contains(ADDED), "{child}");
    }
}

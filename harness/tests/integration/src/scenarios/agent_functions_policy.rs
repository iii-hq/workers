//! INT-050 — an agent profile's `functions_policy` is ENFORCED, not advice:
//! the profile allows only `state::get`, the send asks for everything
//! (`options.functions: { allow: ["*"] }`, what a workflow node sends), and
//! the harness clamps the session to the profile's list.
//!
//! The model first tries `state::set` — outside the profile's allow-list — and
//! must get a policy denial (`is_error: true`); before MOT-6004 the profile key
//! was ignored, the write was dispatched, and generation 2's matcher never
//! matches. It then calls `state::get`, which the profile allows, and that
//! call must succeed: the clamp narrows to the profile's list, it does not
//! deny everything.
//!
//! Both calls are made under the target's own name with the target's own
//! arguments; the history the model gets back records each one as the
//! `agent_call` it ran as, `{function, payload}` under the same call id.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const PROFILE: &str = "---
name: Read-only check
description: Enforced function policy fixture.
functions_policy:
  allow:
    - state::get
---
You may only read state.
";

const PROMPT_REGEX: &str = "(?s)^You may only read state\\.";
const REPLY: &str = "read only";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-050";
    const MESSAGE: &str = "Write the probe key, then read it back.";

    let model = Model::scripted("fixture-model");
    let key = json!({ "scope": "{{run_id}}-ro", "key": "probe" });
    let mut write = key.clone();
    write["value"] = json!("written");

    Scenario::new(
        ID,
        "agent-functions-policy",
        "A send running as a directory profile whose `functions_policy` allows only \
         `state::get` is clamped to it although the send allows everything (`allow: [\"*\"]`): \
         `state::set` is denied by policy and `state::get` still runs.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-050")
            .agent("ro-check")
            .agent_call()
            .allow_id("*"),
    )
    .agent_file("ro-check.md", PROFILE)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(PROMPT_REGEX)
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-set",
                "state::set",
                write.clone(),
                8,
                4,
            )),
    )
    // THE GATE: the write is outside the profile's allow-list.
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex(PROMPT_REGEX)
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-set", "function_id": "agent_call",
                              "arguments": { "function": "state::set", "payload": write } }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-set",
                                "is_error": true }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-get",
                "state::get",
                key.clone(),
                8,
                4,
            )),
    )
    // The read the profile allows still runs.
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(2)
                    .system_prompt_regex(PROMPT_REGEX)
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result", "function_call_id": "call-set" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-get", "function_id": "agent_call",
                              "arguments": { "function": "state::get", "payload": key } }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-get",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text(REPLY, 8, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts([REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_runs_as_the_profile_with_an_allow_everything_send() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_turn_statuses, ["completed"]);
        assert_eq!(fixture.script.generations.len(), 3);
        assert_eq!(fixture.agent_files.len(), 1);
        assert!(fixture.agent_files[0].1.contains("functions_policy:"));
        assert_eq!(
            fixture.scenario.send.options.agent.as_deref(),
            Some("ro-check")
        );
        let functions = fixture.scenario.send.options.functions.as_ref().unwrap();
        assert_eq!(functions.allow, ["*"]);
    }
}

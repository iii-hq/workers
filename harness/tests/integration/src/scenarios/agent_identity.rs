//! INT-026 — agent-profile identity, end to end (MOT-4485): a send naming
//! `options.agent` (and OMITTING `options.functions`) runs as the directory
//! profile, and the same profile resolution works spawn-side:
//!   * the parent's prompt IS the profile body, resolved server-side from
//!     the run's `agents/lead.md` — no prompt fields on the send, and no
//!     built-in identity underneath (the regexes anchor the body at `^`);
//!   * the omitted policy defaults to the configured baseline (`allow: *`),
//!     which is what lets the spawn dispatch at all;
//!   * the spawn (`agent: coder`) seeds a child whose prompt is the coder
//!     profile resolved through its `extends: lead` — the lead body first,
//!     then the coder body — applied spawn-side, no `options.system_prompt`
//!     anywhere. This is the inheritance chain running through the real
//!     directory binary.
//!
//! The child runs in its own session (untracked by the floor); its generation
//! being consumed with the chain-resolved prompt is the evidence the
//! spawn-side resolution ran.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const SPAWN: &str = "harness::spawn";

const LEAD_PROFILE: &str = "---
name: Lead
description: Orchestrator test profile.
---
You are the integration lead. Delegate the task to your coder and report.
";

const CODER_PROFILE: &str = "---
name: Coder
description: Implementation test profile.
icon: code
extends: lead
---
Do the one task you are given, then stop.
";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-026";
    const MESSAGE: &str = "Have the coder say hello.";

    let model = Model::scripted("fixture-model");

    let coder_args = json!({
        "task": "Say hello, then stop.",
        "agent": "coder",
        "session_id": "{{run_id}}-coder"
    });

    Scenario::new(
        ID,
        "agent-identity",
        "A send running as a directory agent profile (no functions policy on the wire) \
         spawns through harness::spawn: the profile prompt is the whole identity, and the \
         coder profile (extends: lead) seeds the child with the chain-resolved prompt.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-026")
            .agent("lead")
            .omit_functions(),
    )
    .agent_file("lead.md", LEAD_PROFILE)
    .agent_file("coder.md", CODER_PROFILE)
    // The child's opening step races the parent's post-spawn step — every
    // generation here is uniquely matchable (step + prompt), so dispatch by
    // match instead of arrival order.
    .match_any_dispatch()
    // The first turn parks on the child's report, which notifies it once.
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(1)
    // Hold the child until its parent parked, so the report notifies a parked turn.
    .release_gate_after_parked(1, "coder-hold")
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    // The profile body IS the prompt: anchored, nothing
                    // built-in in front of it.
                    .system_prompt_regex("(?s)^You are the integration lead\\.")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-coder",
                SPAWN,
                coder_args,
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    // The LEAF profile resolved through `extends: lead`:
                    // parent body first, own body after, nothing in front.
                    .system_prompt_regex(
                        "(?s)^You are the integration lead\\..*Do the one task you are given",
                    )
                    .messages_subset([json!({ "role": "user" })])
                    .tools_subset([]),
            )
            .gate("coder-hold")
            .respond(Response::text("hello from the coder", 10, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex("^You are the integration lead\\.")
                    .messages_subset([
                        json!({ "role": "user" }),
                        // The direct `harness::spawn` call is recorded as the
                        // `agent_call` it ran as (the profile exposes the wrapper).
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-coder",
                              "function_id": "agent_call", "arguments": { "function": SPAWN } }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-coder",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("delegated to the coder", 10, 2)),
    )
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("^You are the integration lead\\.")
                    .messages_subset([
                        json!({ "role": "user" }),
                        // The direct `harness::spawn` call is recorded as the
                        // `agent_call` it ran as (the profile exposes the wrapper).
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-coder",
                              "function_id": "agent_call", "arguments": { "function": SPAWN } }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-coder" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("the coder said hello", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["delegated to the coder", "the coder said hello"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1 && notifications[0].contains("hello from the coder"),
            "the child's report must notify the parent once with its reply: {notifications:?}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_declares_the_profile_files_and_the_child_generation() {
        let fixture = scenario();
        fixture.validate().unwrap();
        // One primary terminal turn; the coder's turn runs in its own session
        // and chains into the send's trace (spawned from inside the turn).
        assert_eq!(fixture.expected_turn_statuses, ["completed", "completed"]);
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.expected_traces(), 1);
        // Four generations: two parent (spawn, final), one child, one notified parent.
        assert_eq!(fixture.script.generations.len(), 4);
        assert_eq!(fixture.agent_files.len(), 2);
        // The send carries the agent id and NO functions policy — the
        // harness-side default is part of what this scenario pins.
        assert_eq!(fixture.scenario.send.options.agent.as_deref(), Some("lead"));
        assert!(fixture.scenario.send.options.functions.is_none());
    }
}

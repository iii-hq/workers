//! INT-018 — an in-turn spawn that names an EXISTING session is confined to
//! the caller's own tree.
//!
//! Models are not RNGs: two runs of the same prompt re-invent the same
//! "random" child session id, and without the reuse guard the second run's
//! spawn silently appended its task to the first run's child — old transcript
//! carried over, console still nested under the original parent. The fixture
//! drives both halves of the contract through the public path:
//!
//!   1. a setup call of the runner plants `{{run_id}}-taken`, owned by
//!      `{{run_id}}-other-run` (an agent writes no session), and the agent finds
//!      it with `session::get`;
//!   2. spawn into it → `is_error: true` naming the owner (the gen-3 matcher;
//!      silent reuse would answer `is_error: false` and never match), and no
//!      turn ever starts in the taken session — a hijack turn would reach the
//!      scripted router as an unmatched generation and fail the run;
//!   3. spawn `{{run_id}}-fresh` → created, reported `reused: false`;
//!   4. spawn `{{run_id}}-fresh` AGAIN → own-child reuse is allowed, reported
//!      with the reuse note + `reused: true`, and the second task arrives as
//!      a new turn on top of the child's retained transcript (the gen-7
//!      matcher pins task one, its reply, and task two in one history).
//!
//! Each child turn's end notifies the parent with its report, so the parent re-tasks
//! from the turn the first report started, and the second report arrives as its own
//! notification: one per spawn, none deduped.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

const GET: &str = "session::get";
const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";

const TASK_ONE: &str = "First assignment: reply done.";
const TASK_TWO: &str = "Second assignment: record the value retasked, then reply done.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-018";
    const MESSAGE: &str = "Look at a taken session, then exercise spawn reuse.";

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
        "spawn-reuse-guard",
        "An in-turn spawn into another owner's existing session is refused naming the owner; \
         re-spawning its own child is allowed and reported as reuse.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-018")
            // Expansion renders the policy prompt line in sorted id order.
            .allow_id(SPAWN)
            .allow_function(&record)
            .allow_id(GET),
    )
    // The foreign-owned session: this is exactly how a colliding id comes to
    // exist in the wild (an earlier run created it).
    .setup_call(
        "session::ensure",
        json!({
            "session_id": "{{run_id}}-taken",
            "metadata": { "parent_session_id": "{{run_id}}-other-run" }
        }),
        json!({ "created": true }),
    )
    // Parent and child turns are independently scheduled. Match each request
    // by its strict contract instead of relying on queue arrival order.
    .match_any_dispatch()
    // Only the parent's turns are tracked: each child turn's report notifies the
    // parent, so turns one and two park and turn three is the terminal one.
    .await_target_calls(1)
    .terminal_turn_statuses(["completed", "completed", "completed"])
    .parked_completions(2)
    .expect_traces(1)
    // Hold each child turn until the parent parked on its report.
    .release_gate_after_parked(1, "first-hold")
    .release_gate_after_parked(2, "retask-hold")
    .function(record.clone())
    // Parent step 0: the session is there.
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-look",
                GET,
                json!({ "session_id": "{{run_id}}-taken" }),
                8,
                4,
            )),
    )
    // Parent step 1: the collision — spawn into the taken session.
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-look", "function_id": GET }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-look",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-collide",
                SPAWN,
                json!({
                    "session_id": "{{run_id}}-taken",
                    "task": "hijack attempt — this task must never start a turn"
                }),
                8,
                4,
            )),
    )
    // THE GATE: the collision must come back as an error. Before the guard,
    // this spawn succeeded silently (is_error: false) — this matcher would
    // never match — and the hijack turn's router request had no generation to
    // serve it.
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(2)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-collide" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-collide",
                                "is_error": true }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-fresh",
                SPAWN,
                json!({ "session_id": "{{run_id}}-fresh", "task": TASK_ONE }),
                8,
                4,
            )),
    )
    // The fresh child's opening step, held until its parent parked on its
    // report, so the report notifies a parked turn.
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK_ONE }] }),
                    ])
                    .tools_subset([]),
            )
            .gate("first-hold")
            .respond(Response::text("first assignment done", 10, 2)),
    )
    // Parent step 3: the fresh spawn settled; the turn parks on its report.
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(3)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-fresh" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-fresh",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("fresh child spawned", 10, 2)),
    )
    // Parent turn 2, notified by the first report: re-task the OWN child by its
    // explicit id — the allowed reuse (retry/re-task flows must keep working).
    .generation(
        Generation::new(6)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(parent_history(9))
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-retask",
                SPAWN,
                json!({ "session_id": "{{run_id}}-fresh", "task": TASK_TWO }),
                8,
                4,
            )),
    )
    // The reuse semantics made visible: the child's SECOND turn assembles the
    // retained transcript — task one, its reply, then task two appended.
    .generation(
        Generation::new(7)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK_ONE }] }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK_TWO }] }),
                    ])
                    .tools_subset([]),
            )
            .gate("retask-hold")
            .respond(Response::function_call(
                "call-record",
                &record,
                json!({ "value": "retasked" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(8)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-record" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-record",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("retask done", 10, 2)),
    )
    // Parent turn 2, step 1: the re-task settled without error; it parks on
    // the second report.
    .generation(
        Generation::new(9)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset({
                        let mut history = parent_history(9);
                        history.push(json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-retask" }
                        ] }));
                        history.push(json!({ "role": "function_result",
                            "function_call_id": "call-retask", "is_error": false }));
                        history
                    })
                    .tools_subset([]),
            )
            .respond(Response::text("own child re-tasked", 10, 2)),
    )
    // Parent turn 3, notified by the second report.
    .generation(
        Generation::new(10)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(parent_history(13))
                    .tools_subset([]),
            )
            .respond(Response::text("collision refused; own child re-tasked", 16, 3)),
    )
    .verify(|run| {
        run.expect_assistant_texts([
            "fresh child spawned",
            "own child re-tasked",
            "collision refused; own child re-tasked",
        ])?;
        // One report per child turn: the re-task's report is not deduped.
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 2
                && notifications[0].contains("first assignment done")
                && notifications[1].contains("retask done"),
            "each child turn must report once, in order: {notifications:?}"
        );
        run.expect_target_calls(1)?;
        anyhow::ensure!(
            run.target_calls[0] == json!({ "value": "retasked" }),
            "recorder payload {:?} != retasked",
            run.target_calls[0]
        );
        let transcript = serde_json::to_string(&run.transcript).unwrap_or_default();
        // The refusal is diagnosable from the parent transcript alone: it
        // names the taken id, the owner, and the remedy.
        for needle in [
            "already exists and belongs to parent",
            "-taken",
            "-other-run",
            "omit session_id",
        ] {
            anyhow::ensure!(
                transcript.contains(needle),
                "refusal evidence missing {needle:?} in the parent transcript"
            );
        }
        // Reuse is reported exactly once — on the re-task, never on the
        // fresh spawn.
        anyhow::ensure!(
            transcript.matches("already existed").count() == 1,
            "expected exactly one reuse note in the parent transcript"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

/// The parent's history as roles only: the opening user message, then
/// assistant and reply pairs, a report closing each parked turn.
fn parent_history(len: usize) -> Vec<serde_json::Value> {
    // The reports land at 8 (after turn 1) and 12 (after turn 2).
    (0..len)
        .map(|i| match i {
            0 | 8 | 12 => json!({ "role": "user" }),
            i if i % 2 == 1 => json!({ "role": "assistant" }),
            _ => json!({ "role": "function_result" }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::expand_compiled_fixture;
    use crate::types::script::JsonMatcherV1;

    #[test]
    fn fixture_prompt_sorts_expanded_allowed_function_ids() {
        let fixture = scenario();
        let expanded =
            expand_compiled_fixture(&fixture.compiled(), "ir123456789abc", "session-123").unwrap();

        assert!(
            expanded
                .system_prompt
                .contains("harness::spawn, harness::todo, ir123456789abc::record, session::get")
        );
    }

    #[test]
    fn fixture_pins_the_refusal_and_the_own_child_reuse() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.await_target_calls, Some(1));
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(fixture.script.generations.len(), 10);
        assert_eq!(fixture.setup_calls.len(), 1);
        assert_eq!(
            fixture.script.dispatch,
            crate::types::script::RouterDispatchV1::MatchAny
        );

        // The collision gate is load-bearing: silent reuse answers
        // `is_error: false` and can never satisfy generation 3.
        let gate = serde_json::to_string(&fixture.script.generations[2].match_.messages).unwrap();
        assert!(gate.contains("call-collide"), "{gate}");
        assert!(gate.contains("\"is_error\":true"), "{gate}");

        // Both spawns of the child name the same explicit session id.
        let script = serde_json::to_string(&fixture.script.generations).unwrap();
        assert_eq!(script.matches("{{run_id}}-fresh").count(), 2, "{script}");

        for (generation, expected) in [(6, "0$"), (7, "1$"), (9, "0$")] {
            assert!(matches!(
                &fixture.script.generations[generation].match_.request_id,
                JsonMatcherV1::Regex { pattern } if pattern.ends_with(expected)
            ));
        }
    }
}

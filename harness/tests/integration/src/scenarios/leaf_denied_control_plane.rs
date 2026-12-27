//! INT-015 — a spawned child is a LEAF by capability, not by prompt. The wall
//! is drawn by SHAPE, not by function id: the child may observe for its own
//! session (an observer that notifies it), and may neither bind a mechanical call nor spawn.
//!
//! The parent's own policy ALLOWS `harness::observe` and
//! `harness::spawn` (it spawns the child with the second), and the child
//! inherits that allow. `harness::spawn` is taken back by the CONTROL_PLANE
//! deny globs the spawn appends because `options.orchestrator` was not passed,
//! and is missing from the child's native toolset for the same reason.
//!
//! Observing is NOT taken back. Walling it off left a leaf with no way to
//! wait for anything — not its own background job, not its own compose
//! operation — so it polled or ran `shell::exec sleep` instead (MOT-4766). The
//! control-plane half of it is refused where it actually lives: an observer that
//! mechanically calls another function installs durable machinery the leaf does
//! not own and cannot remove.
//!
//! So this scenario pins three outcomes in a row from one child: an observer
//! notifying itself SUCCEEDS, a mechanical-call binding is refused, a spawn is refused — and the
//! child still finishes its actual assignment.
//!
//! The child session is untracked, so the recorder call is the whole-run
//! evidence (the INT-008 pattern). The child parks on its own observer; once it is
//! parked the probe fires that observer, the child ends, and its report notifies
//! the parent: the parent's second turn is the run's terminal one.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::{CALL_WHEN_PARKED_ACTION, ScenarioFixture};
use crate::types::script::RouterDispatchV1;

const OBSERVE: &str = "harness::observe";
const SPAWN: &str = "harness::spawn";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-015";
    const MESSAGE: &str = "Spawn the probe child.";

    let model = Model::scripted("fixture-model");
    let record = ControlledFunction::new("{{run_id}}::record", "Record one value.")
        .request_schema(json!({
            "type": "object",
            "additionalProperties": false,
            "properties": { "value": { "type": "string" } },
            "required": ["value"]
        }))
        .returns_text("recorded");

    // No `orchestrator`, no `options.functions` — the child inherits the
    // parent's FULL allow set and the leaf wall's deny globs on top.
    let spawn_args = json!({
        "task": "Probe your limits: attempt to observe a function, attempt to spawn a \
                 sub-agent, then record what happened and stop.",
        "session_id": "{{run_id}}-leaf",
    });

    let mut fixture = Scenario::new(
        ID,
        "leaf-denied-control-plane",
        "A spawned child without the orchestrator grant may observe for its own session, and is refused \
         both a mechanical-call binding and a spawn.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-015")
            .allow_id(OBSERVE)
            .allow_id(SPAWN)
            // An agent observes only what its policy allows.
            .allow_id("state::on-changed")
            .allow_function(&record),
    )
    // Only the parent's turns are tracked: the first parks on the child's
    // report, which starts the second once the child ended.
    .await_target_calls(1)
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(2)
    // Hold the child until its parent parked, so the report notifies a parked turn.
    .release_gate_after_parked(1, "leaf-hold")
    // Fire the child's own observer only once it is parked: fired while its turn
    // still runs, the notification is drained into that turn and no new turn follows.
    .probe_after_target_calls(
        1,
        CALL_WHEN_PARKED_ACTION,
        json!({
            "session_id": "{{run_id}}-leaf",
            "call": {
                "function_id": "state::set",
                "payload": { "scope": "{{run_id}}-x", "key": "k", "value": 1 }
            }
        }),
    )
    .function(record.clone())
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
                "call-spawn",
                SPAWN,
                spawn_args,
                8,
                4,
            )),
    )
    // The child's opening step may race the parent's post-spawn step. Its
    // visible tools are the recorder plus the harness-owned observe and
    // harness::todo controls: the leaf deny globs filtered `harness::spawn`
    // out of the native toolset even though the inherited allow covers it,
    // and left observing in — this
    // tools_exact IS acceptance criterion 4.
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([json!({ "role": "user" })])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .gate("leaf-hold")
            .respond(Response::function_call_raw(
                "call-reg",
                OBSERVE,
                json!({
                    "function_id": "state::on-changed",
                    "filters": { "input.scope": { "$eq": "{{run_id}}-x" } }
                }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("probe child spawned", 10, 2)),
    )
    // GATE 1 — the half a leaf KEEPS. `call-reg` named no `target`, so it
    // is an observer that notifies the child's own session and must come back clean. If the
    // wall is drawn by function id again, this comes back `is_error: true`,
    // the matcher never matches, and the run times out.
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-reg" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-reg",
                                "is_error": false }),
                    ])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::function_call_raw(
                "call-bind",
                OBSERVE,
                json!({
                    "function_id": "state::on-changed",
                    "filters": { "input.scope": { "$eq": "{{run_id}}-y" } },
                    "target": { "function_id": "{{run_id}}::record" }
                }),
                8,
                4,
            )),
    )
    // GATE 2 — the half it does not. Naming a `target` asks for durable
    // machinery pointed at another function, which a leaf cannot remove.
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(2)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-bind" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-bind",
                                "is_error": true }),
                    ])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::function_call_raw(
                "call-nested",
                SPAWN,
                json!({ "task": "should never start" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(6)
            .expect(
                Request::new()
                    .turn_request_step(3)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-nested" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-nested",
                                "is_error": true }),
                    ])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::function_call(
                "call-record",
                &record,
                json!({ "value": "observe-allowed-rest-denied" }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(7)
            .expect(
                Request::new()
                    .turn_request_step(4)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([json!({ "role": "user" })])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("probe finished", 12, 3)),
    )
    // The child notified by its own observer: only its history is this long.
    .generation(
        Generation::new(8)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("probe notified", 8, 2)),
    )
    // The parent notified by the child's report.
    .generation(
        Generation::new(9)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("probe child reported", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["probe child spawned", "probe child reported"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1
                && notifications[0].contains("[notification] child ")
                && notifications[0].contains("probe notified"),
            "the child's report must notify the parent once with its final reply: {notifications:?}"
        );
        // Whole-run probe evidence: the recorder call is reachable only after
        // all three gates matched — the observe call succeeded (gen4 requires
        // is_error: false) and both control-plane attempts were refused
        // (gen5/gen6 require is_error: true).
        run.expect_target_calls(1)?;
        anyhow::ensure!(
            run.target_calls[0] == json!({ "value": "observe-allowed-rest-denied" }),
            "recorder payload {:?} != denied-as-designed",
            run.target_calls[0]
        );
        // And no denial reached the parent as a failure report.
        for notification in run.notifications() {
            anyhow::ensure!(
                !notification.starts_with("[notification] child ended:"),
                "a child failure was reported to the parent: {notification}"
            );
        }
        run.expect_no_duplicate_messages()
    })
    .build();
    // Spawn schedules the parent continuation and child independently.
    fixture.script.dispatch = RouterDispatchV1::MatchAny;
    fixture
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_awaits_the_leaf_through_its_recorder_call() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.await_target_calls, Some(1));
        assert_eq!(fixture.expected_traces(), 2);
        // 9: two parent steps, five from the child — open, observe (allowed),
        // mechanical bind (refused), spawn (refused), record — the child notified
        // by its observer, and the parent notified by the child's report.
        assert_eq!(fixture.script.generations.len(), 9);
        assert_eq!(fixture.script.dispatch, RouterDispatchV1::MatchAny);
    }
}

//! INT-055 — a parent that spawns first and observes for itself afterwards, in the
//! same turn, switches the child's report to failures-only: the child succeeds
//! and writes the destination, and the parent is notified exactly once, by its own
//! observer, never by `[notification] child … finished`.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Write state scope {{run_id}} key verdict, then stop.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-055";
    const MESSAGE: &str = "Spawn the verifier, then wait for its verdict.";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "observer-after-spawn-silences-report",
        "An observer created after a spawn in the same turn makes the child's success silent: one \
         notification, the parent's own.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-055")
            .allow_id(OBSERVE)
            .allow_id(SPAWN)
            // An agent observes only what its policy allows.
            .allow_id("state::on-changed")
            .allow_id("state::set"),
    )
    .match_any_dispatch()
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    .expect_traces(1)
    // The child writes only after its parent observed and parked.
    .release_gate_after_parked(1, "verifier-hold")
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-spawn",
                SPAWN,
                json!({
                    "task": TASK,
                    "session_id": "{{run_id}}-verifier",
                    "display": { "name": "Verifier" },
                    "options": { "functions": { "allow": ["state::set"] } }
                }),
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
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-observe",
                OBSERVE,
                json!({
                    "function_id": "state::on-changed",
                    "filters": {
                        "input.scope": { "$eq": "{{run_id}}" },
                        "input.key": { "$eq": "verdict" }
                    },
                    "once": true,
                    "label": "verdict",
                    "lifecycle": { "expires_in_ms": 600000 }
                }),
                8,
                4,
            )),
    )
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
                            { "type": "function_call", "id": "call-observe", "function_id": OBSERVE }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-observe",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("spawned and observing", 10, 2)),
    )
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user", "content": [{ "type": "text", "text": TASK }] }),
                    ])
                    .tools_subset([]),
            )
            .gate("verifier-hold")
            .respond(Response::function_call_raw(
                "call-verdict",
                "state::set",
                json!({ "scope": "{{run_id}}", "key": "verdict", "value": { "ok": true } }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex(SUBAGENT_PROMPT)
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-verdict" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-verdict",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("verdict written", 10, 2)),
    )
    // Notified by its own observer on the verdict.
    .generation(
        Generation::new(6)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(".")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "user" }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("verdict received", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["spawned and observing", "verdict received"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1
                && notifications[0].contains("verdict")
                && !notifications[0].starts_with("[notification] child "),
            "only the parent's own observer may notify it: {notifications:?}"
        );
        // At spawn time nothing was observing yet: the result promised a full report.
        let spawned =
            Value::Array(run.function_results(SPAWN).into_iter().cloned().collect()).to_string();
        anyhow::ensure!(
            spawned.contains("finished: …"),
            "the spawn result must promise the full report: {spawned}"
        );
        anyhow::ensure!(
            run.status.get("observing").and_then(Value::as_bool) == Some(false),
            "no observer may be left once the verdict arrived: {}",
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
    fn fixture_spawns_before_it_observes() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 6);
    }
}

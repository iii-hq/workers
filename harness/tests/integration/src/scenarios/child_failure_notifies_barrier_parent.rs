//! INT-053 — a parent that observed for itself before spawning gets a
//! failures-only report: the child's failure still notifies it, as
//! `[notification] child ended: … status=failed`, and the parent keeps waiting
//! on its own observer, which then ends the run.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SPAWN: &str = "harness::spawn";
const SUBAGENT_PROMPT: &str = "You are an iii agent";
const TASK: &str = "Verify the build, then write state scope {{run_id}} key verdict.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-053";
    const MESSAGE: &str = "Wait for the verdict and spawn the verifier.";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "child-failure-notifies-barrier-parent",
        "A parent waiting on its own observer hears only its child's failure, then ends on \
         its own observer's notification.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-053")
            .allow_id(OBSERVE)
            .allow_id(SPAWN)
            // An agent observes only what its policy allows.
            .allow_id("state::on-changed")
            .allow_id("state::set"),
    )
    .match_any_dispatch()
    .expects_child_failure()
    // Turn 1 parks on its own observer, turn 2 (the failure report) parks again,
    // and turn 3 (the verdict) is the terminal one.
    .terminal_turn_statuses(["completed", "completed", "completed"])
    .parked_completions(2)
    .expect_traces(2)
    .release_gate_after_parked(1, "verifier-hold")
    .probe_after_parked(
        2,
        "state::set",
        json!({ "scope": "{{run_id}}", "key": "verdict", "value": { "ok": false } }),
    )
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
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-observe", "function_id": OBSERVE }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-observe",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-spawn",
                SPAWN,
                json!({
                    "task": TASK,
                    "session_id": "{{run_id}}-verifier",
                    "display": { "name": "Verifier" }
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
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("observing and spawned", 10, 2)),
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
            .fails("scripted child failure"),
    )
    // Notified by the failure report; its own observer still holds the turn open.
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(notified_history(7))
                    .tools_subset([]),
            )
            .respond(Response::text("child failed; still waiting", 10, 2)),
    )
    // Notified by its own observer on the verdict.
    .generation(
        Generation::new(6)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset(notified_history(9))
                    .tools_subset([]),
            )
            .respond(Response::text("done", 4, 1)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["observing and spawned", "child failed; still waiting", "done"])?;
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 2
                && notifications[0].starts_with("[notification] child ended: session ")
                && notifications[0].contains("status=failed")
                && notifications[1].contains("verdict"),
            "the failure report, then the parent's own observer: {notifications:?}"
        );
        let spawned =
            Value::Array(run.function_results(SPAWN).into_iter().cloned().collect()).to_string();
        anyhow::ensure!(
            spawned.contains("only a failed or max_turns end"),
            "the spawn result must say only a failure reports: {spawned}"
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

/// The parent's history when notified: three steps of turn 1, then alternating
/// replies and notifications.
fn notified_history(len: usize) -> Vec<Value> {
    (0..len)
        .map(|i| match i {
            0 | 6 | 8 => json!({ "role": "user" }),
            i if i % 2 == 1 => json!({ "role": "assistant" }),
            _ => json!({ "role": "function_result" }),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_fails_the_child_and_then_writes_the_verdict() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.script.generations.len(), 6);
        let failed = &fixture.script.generations[3];
        assert_eq!(failed.failure.as_deref(), Some("scripted child failure"));
        assert_eq!(
            fixture
                .probe_actions
                .iter()
                .map(|action| (action.after_parked, action.function_id.as_str()))
                .collect::<Vec<_>>(),
            [
                (Some(1), crate::fixtures::GATE_ACTION),
                (Some(2), "state::set")
            ]
        );
    }
}

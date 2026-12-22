//! INT-005 — the parent-owned control plane, end to end over the state
//! medium: the top-level agent observes with a barrier-gated observer, DIRECTLY
//! spawns a leaf worker, and parks; the leaf writes the shared state keys;
//! the barrier admits the final arrival and ONE notification reaches the
//! parent, which completes the run.
//!
//! It pins the three claims of a parent-owned control plane:
//!   * no observer ever creates an agent — the only spawn is the parent's own
//!     direct `harness::spawn` call;
//!   * a successful leaf's outcome flows only through the medium — the
//!     parent's transcript gains exactly one `[notification]` (the barrier
//!     payload); its failures-only report stays silent, and only a failed or
//!     `max_turns` leaf would add `[notification] child ended: …`;
//!   * the leaf runs on the shared identity and needs no observer
//!     knowledge — its generations are plain task → `state::set` writes.
//!
//! The leaf runs in its own session (untracked by the probe), so its turns
//! appear nowhere in the primary floor; its generations being consumed and
//! the parent actually being NOTIFIED are the evidence it ran and wrote.
//!
//! A successful leaf in barrier mode is silent: its report is failures-only.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SPAWN: &str = "harness::spawn";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-005";
    const MESSAGE: &str = "Run the two-item pipeline.";

    let model = Model::scripted("fixture-model");

    // ONE barrier-gated once observer over both item keys: skip at 1/2, allow at
    // 2/2 with the accumulated arrivals as the notification payload. The completion
    // condition is the PARENT's choice, expressed as data — the spec's
    // "barrier, or another explicit aggregate".
    let register_args = json!({
        "function_id": "state::on-changed",
        "filters": { "input.scope": { "$eq": "{{run_id}}" } },
        "label": "pipeline-gate",
        "conditions": [{
            "function_id": "state::barrier",
            "config": { "id": "{{run_id}}-gate", "expect": ["items-1", "items-2"] }
        }]
    });

    // The leaf's whole world: one self-contained task naming the destination.
    // No observer vocabulary, no parent, no siblings. Its policy is narrowed
    // to the single function the task needs.
    let spawn_args = json!({
        "task": "Write state scope {{run_id}} key items-1 value {\"item\":1,\"status\":\"done\"}, \
                 then key items-2 value {\"item\":2,\"status\":\"done\"}. Then stop.",
        "session_id": "{{run_id}}-leaf",
        "options": { "functions": { "allow": ["state::set"] } }
    });

    Scenario::new(
        ID,
        "direct-spawn-leaf-pipeline",
        "The parent observes with a barrier, spawns a leaf directly, parks, and is notified \
         exactly once by the leaf's state writes.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-005")
            .allow_id(OBSERVE)
            .allow_id(SPAWN)
            // The barrier is a CONDITION on the observer below, and a binding may
            // only gate itself with functions its registrant could call
            // directly — so the observing session must hold `state::barrier`
            // itself or `harness::observe` refuses the binding.
            // Declared in sorted order: the harness renders the policy prompt
            // line sorted, while this list is joined in insertion order.
            .allow_id("state::barrier")
            // An agent observes only what its policy allows.
            .allow_id("state::on-changed")
            .allow_id("state::set"),
    )
    // Parent and child turns are independently scheduled. Match each request
    // by its strict contract instead of relying on queue arrival order.
    .match_any_dispatch()
    // The observe-and-spawn turn completes PARKED (the barrier observer is active);
    // the notified turn is the single terminal one.
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    // One trace: the leaf's turn is queued from the parent's, the state
    // worker calls `state::on-changed` inside the leaf's `state::set`, and
    // iii delivers that call to the observer in the same trace, so the
    // notified parent turn continues the trace its first turn opened.
    .expect_traces(1)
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
                "call-observe",
                OBSERVE,
                register_args,
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request()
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
                spawn_args,
                8,
                4,
            )),
    )
    // The leaf's opening step and the parent's post-spawn step may arrive in
    // either order; match-any dispatch keeps both strict without inventing a
    // scheduler guarantee.
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([json!({ "role": "user" })])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-w1",
                "state::set",
                json!({ "scope": "{{run_id}}", "key": "items-1",
                        "value": { "item": 1, "status": "done" } }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(2)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-observe", "function_id": OBSERVE }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-observe",
                                "is_error": false }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-spawn", "function_id": SPAWN }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-spawn",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("wired and spawned", 10, 2)),
    )
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-w1" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-w1",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-w2",
                "state::set",
                json!({ "scope": "{{run_id}}", "key": "items-2",
                        "value": { "item": 2, "status": "done" } }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(6)
            .expect(
                Request::new()
                    .turn_request_step(2)
                    .system_prompt_regex("You are an iii agent")
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant" }),
                        json!({ "role": "function_result" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-w2" }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-w2",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("both items written", 10, 2)),
    )
    // The barrier-admitted notification: the parent's notified turn. Binding retirement
    // (once) races the turn start, so match the prompt loosely (INT-008 way).
    .generation(
        Generation::new(7)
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
            .respond(Response::text("pipeline complete", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["wired and spawned", "pipeline complete"])?;

        // The observer set no deadline, so it got the default and its result says so.
        let observed =
            Value::Array(run.function_results(OBSERVE).into_iter().cloned().collect()).to_string();
        anyhow::ensure!(
            observed.contains("one-shot observer expires in 10 minutes"),
            "an observer created without a deadline must get the default one: {observed}"
        );

        // Exactly one notification, carrying the barrier's aggregate — both
        // arrivals — because the condition's payload REPLACED the raw event.
        let notifications = run.notifications();
        anyhow::ensure!(
            notifications.len() == 1,
            "the barrier must admit exactly ONE notification, got {}: {notifications:?}",
            notifications.len()
        );
        anyhow::ensure!(
            notifications[0].contains("items-1") && notifications[0].contains("items-2"),
            "the notification must carry the barrier's accumulated arrivals: {}",
            notifications[0]
        );

        // No second channel: the leaf succeeded, so its failures-only report stays silent.
        for notification in &notifications {
            anyhow::ensure!(
                !notification.contains("[notification] child "),
                "a successful leaf reported to its barrier parent: {notification}"
            );
        }

        // Two delivery records: the 1/2 arrival skipped by the barrier, and
        // the delivered 2/2 notification that retired the once binding.
        let records: Vec<&Value> = run
            .transcript
            .iter()
            .filter(|item| {
                item.get("custom")
                    .and_then(|c| c.get("custom_type"))
                    .and_then(Value::as_str)
                    == Some("observer_fired")
            })
            .collect();
        anyhow::ensure!(
            records.len() == 2,
            "expected a skip record and a delivered record, got {}",
            records.len()
        );
        let data = |r: &Value| r.get("custom").and_then(|c| c.get("data")).cloned();
        let skipped = records
            .iter()
            .filter_map(|r| data(r))
            .filter(|d| d.get("retired").and_then(Value::as_bool) == Some(false))
            .count();
        let retired = records
            .iter()
            .filter_map(|r| data(r))
            .filter(|d| d.get("retired").and_then(Value::as_bool) == Some(true))
            .count();
        anyhow::ensure!(
            skipped == 1 && retired == 1,
            "expected one barrier skip + one retiring delivery"
        );

        // The park resolved: no observer left, nothing expected.
        anyhow::ensure!(
            run.status.get("observing").and_then(Value::as_bool) == Some(false),
            "the session must not be observing after the barrier fired: {}",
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
    fn fixture_declares_the_park_and_the_leaf_generations() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_turn_statuses.len(), 2);
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(
            fixture.script.dispatch,
            crate::types::script::RouterDispatchV1::MatchAny
        );
        // Seven generations: three parent, three leaf, one notified parent. The
        // leaf's are consumed in its own session — the floor's
        // all-generations-consumed check is what proves the leaf ran.
        assert_eq!(fixture.script.generations.len(), 7);
        assert!(
            fixture.probe_actions.is_empty(),
            "the leaf writes the medium itself"
        );
    }
}

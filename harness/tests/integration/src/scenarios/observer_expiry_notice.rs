//! INT-017 — an observer whose lifecycle deadline passes WITHOUT FIRING
//! notifies its owner with the news, and the session un-parks.
//!
//! This pins the parked-forever hole found in the reactive discovery run: a
//! coordinator observed a state key nothing ever wrote, once, and
//! slept next to a finished run indefinitely. Two defects compounded:
//!
//! * `expires_at` on an observer protected nothing — expiry was only consulted at
//!   claim time, so with no fire ever arriving the deadline never mattered;
//! * `session_observing` counted exhausted bindings, so even an EXPIRED
//!   observer kept its session non-terminal forever.
//!
//! The fix under test: the binding's own deadline timer retires it at
//! `expires_at` (delete-first, so it can never race a real fire — and no
//! periodic sweep is involved), injects a `[notification]` naming the
//! watch, the deadline, and the finality, and writes the same `observer_fired`
//! record every delivery outcome writes. The notified turn then completes
//! TERMINAL — proven here by the run finishing at all, since the completion
//! waiter only counts terminal turns.
//!
//! Shape: the observe turn is a PARKED completion (`terminal: false` — the first
//! in the suite), declared via `parked_completions(1)`; the expiry notification
//! starts an externally initiated turn with its own trace. The binding's deadline is a
//! relative `expires_in_ms` (the contract's only form — resolved server-side
//! at registration); the timer fires at that instant, with no harness knob.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send, TODO,
};
use crate::fixtures::ScenarioFixture;

const OBSERVE: &str = "harness::observe";
const SCOPE: &str = "e2e-012";
const KEY: &str = "never";
/// Relative to REGISTRATION (server-side resolution), so a slow machine can
/// never lose the window to boot: the deadline starts counting only once the
/// observe call lands. Comfortably inside the 60s scenario deadline; the binding's
/// timer fires at it.
const EXPIRES_IN_MS: u64 = 12_000;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-017";
    const MESSAGE: &str = "Observe something doomed.";

    let model = Model::scripted("fixture-model");
    // Never called — exposes a native tool so every generation pins
    // `tools_exact` the way the sibling scenarios do.
    let record = ControlledFunction::new("{{run_id}}::record", "Record one value.")
        .request_schema(json!({
            "type": "object",
            "additionalProperties": false,
            "properties": { "value": { "type": "string" } },
            "required": ["value"]
        }))
        .returns_text("recorded");

    // A one-shot observer that NOTIFIES, on a state key NOTHING will ever write — the discovery
    // run's exact shape — with the lifecycle deadline the fix makes real.
    let register_args = json!({
        "function_id": "state::on-changed",
        "filters": { "input.scope": { "$eq": SCOPE }, "input.key": { "$eq": KEY } },
        "once": true,
        "label": "doomed",
        "lifecycle": { "expires_in_ms": EXPIRES_IN_MS }
    });

    Scenario::new(
        ID,
        "observer-expiry-notice",
        "A once observer whose lifecycle deadline passes without firing notifies its owner and the \
         parked session goes terminal.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-012")
            .allow_id(OBSERVE)
            // An agent observes only what its policy allows.
            .allow_id("state::on-changed")
            .allow_function(&record),
    )
    // The observe turn completes PARKED (active unexpired observer ⇒ terminal: false);
    // only the turn the expiry notice starts is terminal.
    .terminal_turn_statuses(["completed", "completed"])
    .parked_completions(1)
    // The send's trace plus the externally initiated expiry notification's.
    .expect_traces(2)
    .function(record.clone())
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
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
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("observing and parked", 10, 2)),
    )
    // The turn the expiry notice starts: a fresh externally initiated turn
    // carrying the observer-lost notification as its user message. The expiry's observer
    // disposal changes the registry, but not the functions this session may
    // call (OBSERVE and `record`), so no registry-changed notice may reach
    // it. Advisory tail messages are invisible to matchers (the scripted
    // router strips them — their timing is stack noise elsewhere), so the
    // notice's absence is asserted over the raw router evidence in verify
    // instead of a message gate here.
    .generation(
        Generation::new(3)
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
                    .tools_exact_after_controls([OBSERVE, TODO], [record.tool()]),
            )
            .respond(Response::text("expiry noted", 10, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["observing and parked", "expiry noted"])?;

        // The agent chose this deadline, so nothing tells it about the default.
        let observed =
            Value::Array(run.function_results(OBSERVE).into_iter().cloned().collect()).to_string();
        anyhow::ensure!(
            !observed.contains("one-shot observer expires in"),
            "an observer with its own deadline must not hear about the default: {observed}"
        );

        // No registry-changed notice reached the provider: the registry moved,
        // but nothing this session may call did (matchers never see
        // advisories; the raw router evidence keeps them).
        let notice_delivered = run
            .router_evidence
            .get("calls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|call| call.get("request")?.get("messages")?.as_array())
            .flatten()
            .any(|message| {
                message
                    .get("content")
                    .and_then(Value::as_array)
                    .and_then(|blocks| blocks.first())
                    .and_then(|block| block.get("text"))
                    .and_then(Value::as_str)
                    .is_some_and(|text| text.starts_with("NOTE: the function registry changed"))
            });
        anyhow::ensure!(
            !notice_delivered,
            "a registry change outside the session's permitted functions must not reach the \
             provider as a registry-changed notice"
        );

        // Exactly one notification, and it must carry everything the notified
        // session needs to act without a lookup: the watch, the zero-fire
        // fact, and the finality.
        let notifications: Vec<String> = run
            .transcript
            .iter()
            .filter_map(|item| {
                let msg = item.get("message")?;
                if msg.get("role").and_then(Value::as_str) != Some("user") {
                    return None;
                }
                let text: String = msg
                    .get("content")
                    .and_then(Value::as_array)?
                    .iter()
                    .filter_map(|b| b.get("text").and_then(Value::as_str))
                    .collect();
                text.contains("[notification]").then_some(text)
            })
            .collect();
        anyhow::ensure!(
            notifications.len() == 1,
            "expected exactly 1 observer-lost notification, got {}: {notifications:?}",
            notifications.len()
        );
        let notice = &notifications[0];
        for needle in [
            "observer expired without firing",
            SCOPE,
            KEY,
            "0 fires",
            "Nothing else will notify this session about it",
        ] {
            anyhow::ensure!(
                notice.contains(needle),
                "notification must mention {needle:?}: {notice}"
            );
        }

        // The durable record: same custom_type as every delivery outcome,
        // with the expiry note, on the derived e_obsexpired_* entry id.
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
            records.len() == 1,
            "expected exactly 1 observer_fired record, got {}",
            records.len()
        );
        let data = records[0]
            .get("custom")
            .and_then(|c| c.get("data"))
            .cloned()
            .unwrap_or(Value::Null);
        anyhow::ensure!(
            data.get("retired").and_then(Value::as_bool) == Some(true),
            "an expired binding must record retirement: {data}"
        );
        anyhow::ensure!(
            data.get("once").and_then(Value::as_bool) == Some(true),
            "the record must carry the observer's once flag: {data}"
        );
        let note = data.get("note").and_then(Value::as_str).unwrap_or_default();
        anyhow::ensure!(
            note.contains("expired without firing"),
            "the record's note must name the expiry: {data}"
        );
        anyhow::ensure!(
            data.get("scope").and_then(Value::as_str) == Some(SCOPE)
                && data.get("key").and_then(Value::as_str) == Some(KEY),
            "the record must carry the watch from the registration: {data}"
        );
        if let Some(id) = records[0]
            .get("entry_id")
            .or_else(|| records[0].get("id"))
            .and_then(Value::as_str)
        {
            anyhow::ensure!(
                id.starts_with("e_obsexpired_"),
                "expiry record id must be the derived e_obsexpired_* form, got {id}"
            );
        }

        // The un-park, from the durable status: with the binding retired the
        // session is no longer observing — the exact flag that kept the
        // discovery run's coordinator looking alive-but-parked forever.
        anyhow::ensure!(
            run.status.get("observing").and_then(Value::as_bool) == Some(false),
            "the session must not be observing after the expiry notice: {}",
            run.status
        );
        anyhow::ensure!(
            run.status
                .get("observers")
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty),
            "no active observer may survive its expiry: {}",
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
    fn fixture_declares_the_park_and_the_notification_trace() {
        let fixture = scenario();
        fixture.validate().unwrap();
        // Two completions, ONE terminal: the observe turn parks.
        assert_eq!(fixture.expected_turn_statuses.len(), 2);
        assert_eq!(fixture.expected_terminal_turns, 1);
        // No probes — the notification is the deadline timer's, externally initiated.
        assert!(fixture.probe_actions.is_empty());
        assert_eq!(fixture.expected_traces(), 2);
        // No cadence knob: the deadline is a timer, not a tuned sweep.
        assert!(fixture.harness_env.is_empty());
    }
}

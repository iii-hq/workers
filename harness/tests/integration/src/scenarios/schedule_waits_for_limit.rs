//! INT-090 — a schedule whose model is at its usage limit waits, and then runs
//! once.
//!
//! The chat's own turn fails at a usage limit that ends a little later. A
//! schedule that goes to that chat every two seconds is made while the limit
//! holds. Cron asks the harness at the first of its times, says that it waits and
//! until when, and sends nothing; the times after it join the wait. Its one run
//! (`max_fires`) starts after the limit is over, which `verify` reads from the
//! time the model was asked again.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};

const ID: &str = "INT-090";
const MESSAGE: &str = "Summarize the release notes.";
const PROMPT: &str = "Sort the new issues.";
const SORTED: &str = "Three issues sorted.";
const SCHEDULE: &str = "00000000000000000000000000000090";
/// Long enough for some of the schedule's times to pass.
const LIMIT_MS: u64 = 20_000;

pub(super) fn scenario() -> ScenarioFixture {
    Scenario::new(
        ID,
        "schedule-waits-for-limit",
        "A schedule whose chat is at its provider's usage limit says that it waits and until \
         when, sends nothing meanwhile, and runs once when the limit is over.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-090")
            .without_functions(),
    )
    .terminal_turn_statuses(["failed", "completed"])
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools(),
            )
            .respond(Response::usage_limit("usage limit reached", "five_hour", 0))
            .limit_resets_in_ms(LIMIT_MS),
    )
    .generation(
        // The run's prompt ends with the time, so `verify` checks its text.
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex("(?s).+")
                    .messages_subset([json!({ "role": "user" }), json!({ "role": "user" })])
                    .without_tools(),
            )
            .respond(Response::text(SORTED, 12, 6)),
    )
    .other_harness_steps([
        Step::call_until(
            "limited",
            "harness::usage-limits::check",
            json!({ "session_id": "{{session_id}}" }),
            json!({ "ready": false, "reason": "limit", "provider_named": true }),
        ),
        Step::call(
            "created",
            "cron::schedules::create",
            json!({
                "id": SCHEDULE,
                "name": "Morning triage",
                "expression": "*/2 * * * * *",
                "max_fires": 1,
                "target": { "agent": { "prompt": PROMPT, "session_id": "{{session_id}}" } },
            }),
        ),
        Step::call_until(
            "waits",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "waiting": { "reason": "limit" } } }),
        ),
        Step::call_until(
            "ran",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "last": { "status": "ok" } } }),
        ),
        Step::call(
            "history",
            "cron::runs::list",
            json!({ "id": SCHEDULE, "limit": 20 }),
        ),
    ])
    .scenario_timeout_ms(90_000)
    .expect_traces(2)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([SORTED])?;
    let control = &run.control;

    let until = control["limited"]["until_ms"].as_u64();
    let waiting = &control["waits"]["schedule"]["waiting"];
    anyhow::ensure!(
        until.is_some() && waiting["until"].as_u64() == until && waiting["provider_named"] == true,
        "the schedule waits otherwise than for the limit, which ends at {until:?}: {waiting}"
    );
    let ran = &control["ran"]["schedule"];
    anyhow::ensure!(
        ran["waiting"].is_null() && ran["fired"] == 1,
        "the schedule did not run once, or waits on: {ran}"
    );
    let runs = control["history"]["runs"].as_array();
    let passed_over: Vec<&Value> = runs
        .into_iter()
        .flatten()
        .filter(|entry| entry["waited_for"] == "limit")
        .collect();
    let [entry] = passed_over.as_slice() else {
        anyhow::bail!("the history tells of the wait otherwise than once: {passed_over:?}")
    };
    anyhow::ensure!(
        entry["status"] == "skipped" && entry["count"].as_u64() >= Some(3),
        "the times that passed: {entry}"
    );

    // The agent hears nothing of the wait: its prompt, and what time it is.
    let users: Vec<String> = run
        .transcript
        .iter()
        .map(|item| &item["message"])
        .filter(|message| message["role"] == "user")
        .map(message_text)
        .collect();
    let [first, prompt] = users.as_slice() else {
        anyhow::bail!("expected the person's message and one run's prompt: {users:?}")
    };
    anyhow::ensure!(
        first == MESSAGE
            && prompt.starts_with(&format!("{PROMPT}\n\n(It is now "))
            && !prompt.contains("planned for"),
        "the chat got something else: {users:?}"
    );

    let asked = run.traces.spans_named("execute router::chat");
    let asked_at_ms = asked
        .iter()
        .map(|span| span.start_time_unix_nano / 1_000_000)
        .max();
    anyhow::ensure!(
        asked.len() == 2 && asked_at_ms >= until,
        "the limit is over at {until:?}, the model was asked {} times, last at {asked_at_ms:?}",
        asked.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schedule_is_made_while_the_limit_holds_and_has_one_run() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_turn_statuses, ["failed", "completed"]);
        let limited = &fixture.script.generations[0];
        assert_eq!(limited.limit_resets_in_ms, Some(LIMIT_MS));
        let Some(crate::fixtures::ScenarioIntervention::OtherHarness { steps }) =
            &fixture.intervention
        else {
            panic!("no steps");
        };
        let labels: Vec<_> = steps
            .iter()
            .map(|step| match step {
                Step::Call { label, .. } | Step::CallUntil { label, .. } => label.as_str(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(labels, ["limited", "created", "waits", "ran", "history"]);
        let Step::Call { payload, .. } = &steps[1] else {
            panic!("{:?}", steps[1]);
        };
        assert_eq!(payload["max_fires"], 1);
    }
}

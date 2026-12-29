//! INT-097 — a scheduled run that finds nobody signed in to its provider waits,
//! and is tried again without a second prompt.
//!
//! A person's message in another chat is answered first. Then a schedule sends
//! its prompt to a chat of its own, and the model refuses it: the sign-in ran
//! out. The send said that nobody sits in front of it, so the harness keeps the
//! turn and cron says what its run waits for. Somebody has signed in again and
//! asks for a run: the same one goes on, and its agent has the prompt once.
//! The next run finds the sign-in gone again, and a pause ends its wait.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};
use crate::types::frames::ErrorKind;

const ID: &str = "INT-097";
const MESSAGE: &str = "Summarize the release notes.";
const SUMMARY: &str = "The release adds waiting for a sign-in.";
const PROMPT: &str = "Sort the new issues.";
const SORTED: &str = "Three issues sorted.";
const SCHEDULE: &str = "00000000000000000000000000000092";
const CHAT: &str = "cron-00000000000000000000000000000092";
const MODEL: &str = "fixture-model";

/// The run's prompt ends with the time, so `verify` checks its text.
fn of_the_run() -> Request {
    Request::new()
        .turn_request_step(0)
        .without_provider()
        .system_prompt_regex("(?s).+")
        .messages_subset([json!({ "role": "user" })])
        // What an agent of its own may call is no part of this.
        .tools_subset([])
}

pub(super) fn scenario() -> ScenarioFixture {
    Scenario::new(
        ID,
        "schedule-waits-for-sign-in",
        "A scheduled run whose provider wants a new sign-in says that it waits for one, and is \
         tried again by hand as the same run, without a second prompt; a pause ends such a wait.",
        ScenarioDriver::Direct,
        Model::scripted(MODEL),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-092")
            .without_functions(),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools(),
            )
            .respond(Response::text(SUMMARY, 12, 6)),
    )
    .generation(
        Generation::new(2)
            .expect(of_the_run())
            .respond(Response::startup_error(
                "the sign-in ran out",
                ErrorKind::AuthExpired,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(of_the_run())
            .respond(Response::text(SORTED, 12, 6)),
    )
    .generation(
        Generation::new(4)
            .expect(of_the_run())
            .respond(Response::startup_error(
                "the sign-in ran out",
                ErrorKind::AuthExpired,
            )),
    )
    .other_harness_steps([
        Step::call_until(
            "answered",
            "harness::status",
            json!({ "session_id": "{{session_id}}" }),
            json!({ "status": "completed" }),
        ),
        Step::call(
            "created",
            "cron::schedules::create",
            json!({
                "id": SCHEDULE,
                "name": "Morning triage",
                "expression": "0 0 3 1 1 *",
                "target": { "agent": { "prompt": PROMPT, "model": MODEL } },
            }),
        ),
        Step::call("started", "cron::schedules::run", json!({ "id": SCHEDULE })),
        Step::call_until(
            "waits",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "running": 1, "waiting": { "reason": "signed_out" } } }),
        ),
        Step::call(
            "tried_again",
            "cron::schedules::run",
            json!({ "id": SCHEDULE }),
        ),
        Step::call_until(
            "ran",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "running": 0, "last": { "status": "ok" } } }),
        ),
        Step::call("chat", "session::messages", json!({ "session_id": CHAT })),
        Step::call("next", "cron::schedules::run", json!({ "id": SCHEDULE })),
        Step::call_until(
            "waits_again",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "running": 1, "waiting": { "reason": "signed_out" } } }),
        ),
        Step::call(
            "paused",
            "cron::schedules::pause",
            json!({ "id": SCHEDULE }),
        ),
        Step::call_until(
            "ended",
            "cron::schedules::get",
            json!({ "id": SCHEDULE }),
            json!({ "schedule": { "running": 0, "last": { "status": "failed" } } }),
        ),
        Step::call("left", "harness::status", json!({ "session_id": CHAT })),
    ])
    .scenario_timeout_ms(90_000)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([SUMMARY])?;
    let control = &run.control;

    let id = &control["started"]["run"]["id"];
    let waiting = &control["waits"]["schedule"]["waiting"];
    anyhow::ensure!(
        id.is_string() && waiting["run_id"] == *id && waiting["until"].is_i64(),
        "the run {id} is not what waits: {waiting}"
    );
    anyhow::ensure!(
        control["tried_again"]["run"]["id"] == *id,
        "another run was started: {}",
        control["tried_again"]
    );
    let ran = &control["ran"]["schedule"];
    anyhow::ensure!(
        ran["last"]["id"] == *id && ran["waiting"].is_null() && ran["fires"] == 1,
        "the schedule waits on, or ran more than once: {ran}"
    );

    let messages = control["chat"]["messages"].as_array();
    let texts = |role: &str| -> Vec<String> {
        let messages = messages.into_iter().flatten().map(|item| &item["message"]);
        let of_role = messages.filter(|message| message["role"] == role);
        of_role.map(message_text).collect()
    };
    let prompts = texts("user");
    let [prompt] = prompts.as_slice() else {
        anyhow::bail!("expected the run's prompt once: {prompts:?}")
    };
    anyhow::ensure!(
        prompt.starts_with(PROMPT) && texts("assistant").contains(&SORTED.to_string()),
        "the schedule's chat: {}",
        control["chat"]
    );

    let next = &control["next"]["run"]["id"];
    let ended = &control["ended"]["schedule"];
    anyhow::ensure!(
        next != id && control["waits_again"]["schedule"]["waiting"]["run_id"] == *next,
        "the next run {next} is not what waits: {}",
        control["waits_again"]
    );
    anyhow::ensure!(
        ended["last"]["id"] == *next && ended["waiting"].is_null() && ended["enabled"] == false,
        "the pause did not end the wait: {ended}"
    );
    anyhow::ensure!(
        control["left"]["status"] == "failed" && control["left"]["waiting_for_provider"].is_null(),
        "the harness goes on with the run: {}",
        control["left"]
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_is_refused_and_answered_and_the_next_one_refused() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.script.generations.len(), 4);
        assert_eq!(CHAT, format!("cron-{SCHEDULE}"));
    }
}

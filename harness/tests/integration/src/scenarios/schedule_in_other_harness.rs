//! INT-060 — a saved schedule starts an agent of another harness.
//!
//! Two stand-in harnesses hold each turn until the scenario ends it; cron,
//! the harness and session-manager are the real ones. The schedule's first
//! run makes its chat in `stand-in-code`. The chat then moves to
//! `stand-in-review` (`harness::switch`), and the runs go on there although
//! the schedule still names the first: the harness refuses that send with
//! `harness_mismatch`, which cron reads. A turn that fails there fails its
//! run. While a person's turn is held, the last run sends nothing and
//! the queue stays empty.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};

const ID: &str = "INT-060";
const MESSAGE: &str = "Return the fixture phrase.";
const TEXT: &str = "fixture complete";

const CODE: &str = "stand-in-code";
const REVIEW: &str = "stand-in-review";
const SCHEDULE: &str = "00000000000000000000000000000060";
const CHAT: &str = "cron-00000000000000000000000000000060-stand-in-code";

const PROMPT: &str = "Sort the new issues.";
const SORTED: &str = "Three issues sorted.";
const SORTED_THERE: &str = "Two more issues sorted.";
const STUCK: &str = "The issue list did not open.";
const FAILURE: &str = "the issue tracker is away";
const PERSON: &str = "Compare the two oldest issues.";
const COMPARED: &str = "They describe the same fault.";
const LATE_PROMPT: &str = "Close the stale issues.";

pub(super) fn scenario() -> ScenarioFixture {
    Scenario::new(
        ID,
        "schedule-in-other-harness",
        "A saved schedule runs an agent of another harness, goes on where its chat was moved, \
         fails with its agent's turn, and leaves a busy chat alone.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .stand_in_harness(CODE)
    .stand_in_harness(REVIEW)
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-060")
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
            .respond(Response::text(TEXT, 8, 2)),
    )
    .other_harness_steps([
        Step::call(
            "created",
            "cron::schedules::create",
            json!({
                "id": SCHEDULE,
                "name": "Morning triage",
                "expression": "0 0 3 1 1 *",
                "target": { "agent": { "prompt": PROMPT, "harness": CODE } },
            }),
        ),
        Step::run_reaches(SCHEDULE, CODE),
        Step::turn_completes(CODE, SORTED),
        Step::run_ends("first_run", SCHEDULE),
        Step::call("first_chat", "session::get", json!({ "session_id": CHAT })),
        Step::call(
            "first_messages",
            "session::messages",
            json!({ "session_id": CHAT }),
        ),
        Step::call(
            "moved",
            "harness::switch",
            json!({ "session_id": CHAT, "harness": REVIEW }),
        ),
        Step::run_reaches(SCHEDULE, REVIEW),
        Step::turn_completes(REVIEW, SORTED_THERE),
        Step::run_ends("moved_run", SCHEDULE),
        Step::run_reaches(SCHEDULE, REVIEW),
        Step::turn_fails(REVIEW, STUCK, FAILURE),
        Step::run_ends("failed_run", SCHEDULE),
        Step::call(
            "held",
            "harness::send",
            json!({ "session_id": CHAT, "message": PERSON }),
        ),
        // The first send can ask a busy chat even with less than 15 seconds
        // left. The run has no time for a second try.
        Step::call(
            "shortened",
            "cron::schedules::update",
            json!({
                "id": SCHEDULE,
                "timeout_ms": 4_000,
                "target": { "agent": { "prompt": LATE_PROMPT, "harness": CODE } },
            }),
        ),
        Step::call("started", "cron::schedules::run", json!({ "id": SCHEDULE })),
        Step::run_ends_with_empty_queue("late_run", SCHEDULE, CHAT),
        Step::call(
            "while_held",
            "harness::status",
            json!({ "session_id": CHAT, "verbose": true }),
        ),
        Step::turn_completes(REVIEW, COMPARED),
        Step::call(
            "after_held",
            "harness::status",
            json!({ "session_id": CHAT, "verbose": true }),
        ),
        Step::call("last_chat", "session::get", json!({ "session_id": CHAT })),
        Step::call(
            "last_messages",
            "session::messages",
            json!({ "session_id": CHAT }),
        ),
    ])
    // Cron first looks at a turn after five seconds, so each run takes as long.
    .scenario_timeout_ms(60_000)
    .verify(verify)
    .build()
}

/// A prompt of the schedule's, which each run ends with what time it is.
fn but_for_the_time(text: String) -> String {
    match text.split_once("\n\n(It is now ") {
        Some((PROMPT, time)) if time.contains(" UTC time.") => PROMPT.to_string(),
        _ if text == PROMPT => "a run that does not say what time it is".to_string(),
        _ => text,
    }
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([TEXT])?;
    run.expect_message_counts(1, 1, 0)?;

    let control = &run.control;
    let expect = |what: &str, actual: &Value, expected: Value| {
        anyhow::ensure!(actual == &expected, "{what}: {actual} != {expected}");
        Ok(())
    };
    let texts = |label: &str| -> Vec<String> {
        let messages = control[label]["messages"].as_array();
        let messages = messages.into_iter().flatten();
        messages
            .map(|item| but_for_the_time(message_text(&item["message"])))
            .collect()
    };
    let given = |harness: &str| -> Vec<(String, String)> {
        let turns = control["turns"][harness].as_array();
        let turns = turns.into_iter().flatten();
        turns
            .map(|turn| {
                let chat = turn["session_id"].as_str().unwrap_or_default();
                let text = but_for_the_time(message_text(&turn["message"]));
                (chat.to_string(), text)
            })
            .collect()
    };
    let in_chat = |texts: &[&str]| -> Vec<(String, String)> {
        let chat = |text: &&str| (CHAT.to_string(), text.to_string());
        texts.iter().map(chat).collect()
    };

    // The first run: a chat of the schedule's own, in the harness it names.
    let first = &control["first_run"];
    expect("first run", &first["status"], json!("ok"))?;
    expect("first run's chat", &first["session_id"], json!(CHAT))?;
    let chat = &control["first_chat"]["meta"];
    expect("the chat's harness", &chat["harness"], json!(CODE))?;
    let messages = texts("first_messages");
    anyhow::ensure!(
        messages == [PROMPT, SORTED],
        "the chat after the first run: {messages:?}"
    );

    // The moved chat: the next run goes on in it, and there.
    let moved = &control["moved_run"];
    expect("moved run", &moved["status"], json!("ok"))?;
    expect("moved run's chat", &moved["session_id"], json!(CHAT))?;
    let chat = &control["last_chat"]["meta"];
    expect("the moved chat's harness", &chat["harness"], json!(REVIEW))?;

    let failed = &control["failed_run"];
    expect("failed run", &failed["status"], json!("failed"))?;
    expect("failed run's error", &failed["error"], json!(FAILURE))?;

    // The held turn never gets the late prompt, even after it finishes.
    let late = &control["late_run"];
    expect("late run", &late["status"], json!("failed"))?;
    expect(
        "late run's error",
        &late["error"],
        json!(
            "the prompt was not sent: its chat wasn't free (something ran or a message waited there) after 4 s"
        ),
    )?;
    for (label, status) in [("while_held", "running"), ("after_held", "completed")] {
        let chat = &control[label];
        expect(label, &chat["status"], json!(status))?;
        anyhow::ensure!(
            chat["queued"].as_array().is_none_or(Vec::is_empty),
            "{label}: a prompt still waits: {}",
            chat["queued"]
        );
    }

    let code = given(CODE);
    anyhow::ensure!(code == in_chat(&[PROMPT]), "{CODE} was given {code:?}");
    let review = given(REVIEW);
    anyhow::ensure!(
        review == in_chat(&[PROMPT, PROMPT, PERSON]),
        "{REVIEW} was given {review:?}"
    );
    let messages = texts("last_messages");
    anyhow::ensure!(
        messages
            == [
                PROMPT,
                SORTED,
                PROMPT,
                SORTED_THERE,
                PROMPT,
                STUCK,
                PERSON,
                COMPARED
            ],
        "the chat at the end: {messages:?}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::ScenarioIntervention;

    fn steps(fixture: &mut ScenarioFixture) -> &mut Vec<Step> {
        match fixture.intervention.as_mut() {
            Some(ScenarioIntervention::OtherHarness { steps }) => steps,
            other => panic!("no other-harness steps: {other:?}"),
        }
    }

    #[test]
    fn the_schedule_names_the_first_harness_in_every_run() {
        let mut fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.stand_in_harnesses, [CODE, REVIEW]);
        assert_eq!(fixture.expected_traces(), 1);
        assert_eq!(CHAT, format!("cron-{SCHEDULE}-{CODE}"));
        let named: Vec<_> = steps(&mut fixture)
            .iter()
            .filter_map(|step| match step {
                Step::Call { payload, .. } => payload.pointer("/target/agent/harness").cloned(),
                _ => None,
            })
            .collect();
        assert_eq!(named, [CODE, CODE]);
    }

    #[test]
    fn a_step_needs_its_stand_in_and_a_label_of_its_own() {
        let mut fixture = scenario();
        fixture.stand_in_harnesses.pop();
        let error = fixture.validate().unwrap_err().to_string();
        assert!(error.contains("names no stand-in"), "{error}");

        for taken in ["first_run", "turns"] {
            let mut fixture = scenario();
            steps(&mut fixture).push(Step::run_ends(taken, SCHEDULE));
            let error = fixture.validate().unwrap_err().to_string();
            assert!(error.contains("is used twice"), "{error}");
        }
    }
}

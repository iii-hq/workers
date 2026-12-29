//! INT-082 — a scheduled run that finds nothing is quiet, and only then.
//!
//! The agent is a stand-in harness that ends each turn with what the scenario
//! says; cron, the harness and session-manager are the real ones. The same
//! sentence, "Nothing to report.", makes a run quiet, does not while a
//! sub-agent of the chat still works or when it ended during the run, and does
//! again in the run after. A finding is never quiet. A run whose time is up while its agent asks a
//! person says that this is what it waited for.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};

const ID: &str = "INT-082";
const MESSAGE: &str = "Return the fixture phrase.";
const TEXT: &str = "fixture complete";

const CODE: &str = "stand-in-code";
const SCHEDULE: &str = "00000000000000000000000000000082";
const CHAT: &str = "cron-00000000000000000000000000000082-stand-in-code";
const SUB_AGENT: &str = "stand-in-code-sub-agent";

const PROMPT: &str = "Look at the failed builds.";
const NOTHING: &str = "Nothing to report.";
const FOUND: &str = "Two builds are red.";

pub(super) fn scenario() -> ScenarioFixture {
    let sub_agent_is = |label: &str, status: &str| {
        let status = json!({ "session_id": SUB_AGENT, "status": status });
        Step::call(label, "session::set-status", status)
    };
    let run = |label: &str, answer: &str| {
        [
            Step::run_reaches(SCHEDULE, CODE),
            Step::turn_completes(CODE, answer),
            Step::run_ends(label, SCHEDULE),
        ]
    };
    let mut steps = vec![Step::call(
        "created",
        "cron::schedules::create",
        json!({
            "id": SCHEDULE,
            "name": "Failed builds",
            "expression": "0 0 3 1 1 *",
            "target": { "agent": { "prompt": PROMPT, "harness": CODE, "quiet": true } },
        }),
    )];
    steps.extend(run("nothing", NOTHING));
    // As a worker keeps its agent's own sub-agent: a chat below this one.
    steps.push(Step::call(
        "sub_agent",
        "session::ensure",
        json!({
            "session_id": SUB_AGENT,
            "harness": CODE,
            "metadata": { "agent": CODE, "parent_session_id": CHAT },
        }),
    ));
    steps.push(sub_agent_is("at_work", "working"));
    steps.extend(run("nothing_yet", NOTHING));
    // It ends first, and what it found hasn't reached the agent yet.
    steps.extend([
        Step::run_reaches(SCHEDULE, CODE),
        sub_agent_is("done", "done"),
        Step::turn_completes(CODE, NOTHING),
        Step::run_ends("nothing_known_yet", SCHEDULE),
    ]);
    steps.extend(run("nothing_after_all", NOTHING));
    steps.extend(run("finding", FOUND));
    steps.extend([
        Step::call(
            "shortened",
            "cron::schedules::update",
            json!({ "id": SCHEDULE, "timeout_ms": 12_000 }),
        ),
        Step::run_reaches(SCHEDULE, CODE),
        Step::turn_asks(CODE, "Which build matters most?"),
        Step::run_ends("asking", SCHEDULE),
        Step::turn_completes(CODE, FOUND),
    ]);
    Scenario::new(
        ID,
        "quiet-schedule",
        "A saved schedule's run is quiet when its agent found nothing and no sub-agent \
         worked, and says so when it waited for a person.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .stand_in_harness(CODE)
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-082")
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
    .other_harness_steps(steps)
    // Cron first looks at a turn after five seconds, so each run takes as long.
    .scenario_timeout_ms(100_000)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([TEXT])?;
    run.expect_message_counts(1, 1, 0)?;

    let control = &run.control;
    for (label, quiet) in [
        ("nothing", true),
        ("nothing_yet", false),
        ("nothing_known_yet", false),
        ("nothing_after_all", true),
        ("finding", false),
    ] {
        let run = &control[label];
        anyhow::ensure!(
            run["status"] == "ok" && (run["quiet"] == true) == quiet && run["session_id"] == CHAT,
            "{label}: {run}"
        );
    }
    let asking = &control["asking"];
    let error = asking["error"].as_str().unwrap_or_default();
    anyhow::ensure!(
        asking["status"] == "failed"
            && error.starts_with("it waited for a person's answer in its chat")
            && asking["quiet"] != true,
        "the run that asked: {asking}"
    );

    let turns = control["turns"][CODE].as_array();
    let given: Vec<String> = turns
        .into_iter()
        .flatten()
        .map(|turn: &Value| message_text(&turn["message"]))
        .collect();
    anyhow::ensure!(
        given.len() == 6
            && (given.iter()).all(|text| text.starts_with(PROMPT) && text.contains(NOTHING)),
        "{CODE} was given {given:?}"
    );
    Ok(())
}

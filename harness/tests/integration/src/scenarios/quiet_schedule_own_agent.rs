//! INT-088 — a quiet schedule whose runs iii's own agent works on.
//!
//! INT-082 has a stand-in harness; here the harness itself runs the turns, with
//! the scripted router for a model. "Nothing to report." beside
//! `harness::set-description` is quiet, because that call ends the turn like
//! the sentence alone. A finding is not. A run that asks the person
//! (`harness::ask`) goes on until its time is up, and then says that this is
//! what it waited for. The question it left open holds up no later run.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::{OtherHarnessStep as Step, ScenarioFixture};

const ID: &str = "INT-088";
const MESSAGE: &str = "Return the fixture phrase.";
const TEXT: &str = "fixture complete";
const MODEL: &str = "fixture-model";

const SCHEDULE: &str = "00000000000000000000000000000088";
const CHAT: &str = "cron-00000000000000000000000000000088";

const PROMPT: &str = "Look at the failed builds.";
const NOTHING: &str = "Nothing to report.";
const FOUND: &str = "Two builds are red.";

pub(super) fn scenario() -> ScenarioFixture {
    let run = |label: &str| {
        [
            Step::call(
                &format!("{label}_started"),
                "cron::schedules::run",
                json!({ "id": SCHEDULE }),
            ),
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
            "target": { "agent": { "prompt": PROMPT, "model": MODEL, "quiet": true } },
        }),
    )];
    steps.extend(run("nothing"));
    steps.extend(run("finding"));
    steps.push(Step::call(
        "shortened",
        "cron::schedules::update",
        json!({ "id": SCHEDULE, "timeout_ms": 12_000 }),
    ));
    let chat_is = |label: &str| Step::call(label, "harness::status", json!({ "session_id": CHAT }));
    steps.extend(run("asking"));
    steps.push(chat_is("chat_that_asked"));
    steps.extend(run("nothing_after_the_question"));
    steps.push(chat_is("chat_at_the_end"));

    // One model call a run: each opens its own turn in the schedule's chat.
    let answers = |ordinal: u64, response: Response| {
        Generation::new(ordinal)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .without_provider()
                    .system_prompt_regex("(?s).+")
                    .messages_subset([json!({ "role": "user" })])
                    .tools_subset([]),
            )
            .respond(response)
    };
    // A schedule's agent has every function, behind the one wrapper.
    let question = json!({
        "function": "harness::ask",
        "description": "Ask which build matters",
        "payload": { "questions": [ {
            "header": "Builds",
            "question": "Which build matters most?",
            "options": [{ "label": "The release" }, { "label": "The nightly one" }]
        } ] },
    });
    let description = json!({ "description": "Watching the builds", "work_remains": false });

    Scenario::new(
        ID,
        "quiet-schedule-own-agent",
        "A saved schedule's run in iii's own agent is quiet when it found nothing, also with a \
         description set beside the answer, and says so when it waited for a person.",
        ScenarioDriver::Direct,
        Model::scripted(MODEL),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-088")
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
    .generation(answers(
        2,
        Response::text_and_function_call_raw(
            NOTHING,
            "call-describe",
            "harness::set-description",
            description,
            8,
            6,
        ),
    ))
    .generation(answers(3, Response::text(FOUND, 8, 4)))
    .generation(answers(
        4,
        Response::function_call_raw("call-ask", "agent_call", question, 8, 4),
    ))
    .generation(answers(5, Response::text(NOTHING, 8, 4)))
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
        ("finding", false),
        ("nothing_after_the_question", true),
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

    // A run's prompt is no answer: the question is still the person's.
    for label in ["chat_that_asked", "chat_at_the_end"] {
        let chat = &control[label];
        anyhow::ensure!(chat["open_asks"] == 1, "{label}: {chat}");
    }

    // Each run's request ends with one prompt more than the one before.
    let told: Vec<usize> = run.router_evidence["calls"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|call| &call["request"])
        .filter(|request| request["session_id"] == CHAT)
        .map(prompts)
        .collect();
    anyhow::ensure!(
        told == [1, 2, 3, 4],
        "prompts in the requests of iii's agent: {told:?}"
    );
    Ok(())
}

/// How many prompts of a quiet run a request has.
fn prompts(request: &Value) -> usize {
    let messages = request["messages"].as_array();
    messages
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "user")
        .map(message_text)
        .filter(|text| text.starts_with(PROMPT) && text.contains(NOTHING))
        .count()
}

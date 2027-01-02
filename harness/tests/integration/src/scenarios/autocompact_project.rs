//! INT-082 — a project's own autocompact size holds for the conversations in
//! its folders, while the global setting is off.
//!
//! A setup call creates a project with the size 20k. The send works in a
//! folder of it, so the conversation joins the project before its turn. The
//! third turn bills 21,000 input tokens, past the project's size: the turn
//! compacts before it completes, and the record, the start notice and the
//! status name the project as the level that decided.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-082";
const PROJECT: &str = "Warehouse";
const FOLDER: &str = "/tmp/iii-integration-warehouse";
const SETTING: u64 = 20_000;
const FIRST_MESSAGE: &str = "Plan the warehouse migration.";
const SECOND_MESSAGE: &str = "List the risks of the cutover.";
const THIRD_MESSAGE: &str = "Draft the rollback steps.";
const FIRST_TEXT: &str = "The migration runs in three waves.";
const SECOND_TEXT: &str = "The cutover risks are data drift and downtime.";
const THIRD_TEXT: &str = "Rollback restores the snapshot and replays the queue.";
const SUMMARY: &str = "The user plans a warehouse migration in three waves.";
/// The third step's billed input and output: past the project's size.
const THIRD_INPUT: u64 = 21_000;
const THIRD_OUTPUT: u64 = 40;

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let turn = |messages: Vec<Value>| {
        Request::new()
            .turn_request_step(0)
            // The project's folder is the working directory that the prompt names.
            .system_prompt_regex("(?s).+")
            .messages_exact(messages)
            .without_tools()
    };
    let autocompact = json!({ "mode": "tokens", "tokens": SETTING });

    Scenario::new(
        ID,
        "autocompact-project",
        "With the global setting off, a conversation in the folder of a project whose size is 20k \
         joins that project and compacts at the end of the turn that billed 21k input tokens; the \
         record, the start notice and the status name the project's rule.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .setup_call(
        "harness::projects::create",
        json!({
            "name": PROJECT,
            "color": "teal",
            "folders": [FOLDER],
            "autocompact": autocompact
        }),
        json!({
            "project": {
                "name": PROJECT,
                "color": "teal",
                "folders": [FOLDER],
                "account": { "mode": "global" },
                "autocompact": autocompact,
                "skip_permissions": { "mode": "inherit" }
            },
            "moved": 0
        }),
    )
    .send(
        Send::message(FIRST_MESSAGE)
            .idempotency_key("{{run_id}}:integration-082")
            .metadata(json!({ "fs_scope": { "root": format!("{FOLDER}/app") } })),
    )
    .terminal_turns(3)
    .expect_traces(3)
    .probe_after(
        1,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": SECOND_MESSAGE,
            "idempotency_key": "{{run_id}}:integration-082-b"
        }),
    )
    .probe_after(
        2,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": THIRD_MESSAGE,
            "idempotency_key": "{{run_id}}:integration-082-c"
        }),
    )
    .probe_after_matching(
        3,
        "harness::projects::list",
        json!({ "version": 2 }),
        json!({
            "version": 2,
            "revision": 1,
            "projects": [{ "name": PROJECT, "autocompact": autocompact }]
        }),
    )
    .generation(
        Generation::new(1)
            .expect(turn(vec![Message::user(FIRST_MESSAGE)]))
            .respond(Response::text(FIRST_TEXT, 12, 6)),
    )
    .generation(
        Generation::new(2)
            .expect(turn(vec![
                Message::user(FIRST_MESSAGE),
                Message::assistant_text(FIRST_TEXT, &model, 12, 6),
                Message::user(SECOND_MESSAGE),
            ]))
            .respond(Response::text(SECOND_TEXT, 30, 8)),
    )
    .generation(
        Generation::new(3)
            .expect(turn(vec![
                Message::user(FIRST_MESSAGE),
                Message::assistant_text(FIRST_TEXT, &model, 12, 6),
                Message::user(SECOND_MESSAGE),
                Message::assistant_text(SECOND_TEXT, &model, 30, 8),
                Message::user(THIRD_MESSAGE),
            ]))
            .respond(Response::text(THIRD_TEXT, THIRD_INPUT, THIRD_OUTPUT)),
    )
    // context-manager's summariser, at the end of the third turn.
    .generation(
        Generation::new(4)
            .expect(Request::summary())
            .respond(Response::text(SUMMARY, 90, 14)),
    )
    .verify(verify)
    .build()
}

fn custom<'a>(run: &'a RunEvidence, kind: &str) -> Vec<&'a Value> {
    run.transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == kind)
        .map(|item| &item["custom"]["data"])
        .collect()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([FIRST_TEXT, SECOND_TEXT, THIRD_TEXT])?;
    run.expect_message_counts(3, 3, 0)?;
    run.expect_no_duplicate_messages()?;

    // The send put the conversation into the project of its folder.
    let project_id = run
        .meta_updates
        .iter()
        .find_map(|update| update["metadata"]["project_id"].as_str())
        .ok_or_else(|| {
            anyhow::anyhow!("the conversation joined no project: {:?}", run.meta_updates)
        })?;
    anyhow::ensure!(
        project_id.starts_with("prj_"),
        "unexpected project id: {project_id}"
    );
    let rule = json!({ "scope": "project", "project_id": project_id, "project_name": PROJECT });

    let records = custom(run, "compaction");
    let [record] = records.as_slice() else {
        anyhow::bail!("expected one compaction record, found {records:?}")
    };
    anyhow::ensure!(
        record["summary"] == SUMMARY
            && record["trigger"] == "auto"
            && record["threshold_tokens"] == SETTING
            && record["rule"] == rule
            && record["context_before"] == THIRD_INPUT + THIRD_OUTPUT,
        "unexpected compaction record: {record}"
    );
    let notices = custom(run, "notice");
    let [started] = notices.as_slice() else {
        anyhow::bail!("expected the start notice alone, found {notices:?}")
    };
    anyhow::ensure!(
        started["message"] == "Auto-compacting at 20k…" && started["rule"] == rule,
        "unexpected start notice: {started}"
    );
    let context = &run.status["context"];
    anyhow::ensure!(
        context["compacted"] == true
            && context["autocompact"]["setting_tokens"] == SETTING
            && context["autocompact"]["rule"] == rule,
        "unexpected context snapshot: {context}"
    );
    Ok(())
}

//! INT-085 — the summary written in the background (`compaction.background`)
//! against the context-manager the stack runs.
//!
//! Autocompact is on at its 20k floor, as in INT-049, and the first message
//! is long (about 10k tokens). The third step bills 18,000 input tokens, past
//! 85 % of the setting: the harness has the summary written beside the turn,
//! asked for in the conversation's own request, and tells nobody. The fourth step bills 24,200, past the setting: the
//! conversation is compacted with that summary, at the end of the turn, or
//! (when the summary is not there yet) before the fifth step, whose request
//! is too close to the model's limit to go out without it. Either way there
//! is one summary, no "Auto-compacting" notice, and the fifth request already
//! opens with the summary.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-085";
const SETTING: u64 = 20_000;
/// With the sections a summary has to have when it is asked for in the
/// conversation's own request.
const SUMMARY: &str = "## Goal\n- A warehouse migration in three waves.\n\n## Progress\n### Done\n- The plan and its risks.\n\n## Next Steps\n- The announcement.\n\n## Relevant Files\n- (none)";
const MESSAGES: [&str; 5] = [
    "Plan the warehouse migration.",
    "List the risks of the cutover.",
    "Draft the rollback steps.",
    "Name an owner for each wave.",
    "Write the announcement.",
];
const TEXTS: [&str; 5] = [
    "The migration runs in three waves.",
    "The cutover risks are data drift and downtime.",
    "Rollback restores the snapshot and replays the queue.",
    "Each wave has its own owner.",
    "The announcement goes out on Monday.",
];
/// What each step bills as input.
const INPUTS: [u64; 5] = [12_000, 12_100, 18_000, 24_200, 9_000];
const OUTPUT: u64 = 40;

fn first_message() -> String {
    let shelves = "Shelf 12 holds boxed parts. ".repeat(1_500);
    format!("{} {}", MESSAGES[0], shelves.trim_end())
}

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let first = first_message();
    let request = || Request::new().turn_request_step(0).without_tools();
    // Everything up to the `n`th message, word for word.
    let history = |n: usize| {
        let mut messages = Vec::new();
        for at in 0..=n {
            let text = if at == 0 { &first } else { MESSAGES[at] };
            messages.push(Message::user(text));
            if at < n {
                let reply = Message::assistant_text(TEXTS[at], &model, INPUTS[at], OUTPUT);
                messages.push(reply);
            }
        }
        messages
    };

    let mut scenario = Scenario::new(
        ID,
        "background-summary",
        "With autocompact on at 20k and compaction.background on, the summary is written beside \
         the conversation once a step billed 18k input tokens, and becomes the compaction record \
         after a step billed 24k: one summariser request, no start notice, and the next turn \
         opens with the summary.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    // The summary and the fourth turn go to the model side by side.
    .match_any_dispatch()
    .setup_call(
        "harness::chat-settings::set",
        json!({ "patch": {
            "autocompact": { "mode": "tokens", "tokens": SETTING },
            "compaction": { "background": true },
        } }),
        json!({ "settings": {
            "autocompact": { "mode": "tokens", "tokens": SETTING },
            "compaction": { "background": true },
        } }),
    )
    .send(
        Send::message(&first)
            .idempotency_key("{{run_id}}:integration-085")
            .without_functions(),
    )
    .terminal_turns(5)
    .expect_traces(5);
    for (at, message) in MESSAGES.iter().enumerate().skip(1) {
        scenario = scenario.probe_after(
            at,
            "harness::send",
            json!({
                "session_id": "{{session_id}}",
                "message": message,
                "idempotency_key": format!("{{{{run_id}}}}:integration-085-{at}"),
            }),
        );
    }
    for at in 0..4 {
        scenario = scenario.generation(
            Generation::new(at as u64 + 1)
                .expect(
                    request()
                        .system_prompt_sha256("{{system_prompt_sha256}}")
                        .messages_exact(history(at)),
                )
                .respond(Response::text(TEXTS[at], INPUTS[at], OUTPUT)),
        );
    }
    scenario
        .generation(
            Generation::new(5)
                .expect(
                    // The conversation's own prompt: the provider reads it from its cache.
                    Request::summary().system_prompt_sha256("{{system_prompt_sha256}}"),
                )
                .respond(Response::text(SUMMARY, 11_000, 14)),
        )
        .generation(
            Generation::new(6)
                .expect(
                    request()
                        .system_prompt_regex(&format!("(?s){}", regex::escape(SUMMARY)))
                        // Which messages stay is `verify`'s to say.
                        .messages_subset([]),
                )
                .respond(Response::text(TEXTS[4], INPUTS[4], OUTPUT)),
        )
        .verify(verify)
        .build()
}

fn customs<'a>(run: &'a RunEvidence, kind: &str) -> Vec<&'a Value> {
    run.transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == kind)
        .map(|item| &item["custom"]["data"])
        .collect()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts(TEXTS)?;
    run.expect_message_counts(5, 5, 0)?;
    run.expect_no_duplicate_messages()?;
    anyhow::ensure!(
        run.generations_consumed == 6 && run.generations_total == 6,
        "{} of {} scripted generations consumed",
        run.generations_consumed,
        run.generations_total
    );

    let records = customs(run, "compaction");
    let [record] = records.as_slice() else {
        anyhow::bail!("expected one compaction record, found {records:?}")
    };
    let before = record["context_before"].as_u64().unwrap_or_default();
    let after = record["context_after"].as_u64().unwrap_or_default();
    anyhow::ensure!(
        record["summary"] == SUMMARY
            && (record["trigger"] == "auto" || record["trigger"] == "inline")
            && record["threshold_tokens"] == SETTING
            && before >= INPUTS[3] + OUTPUT
            && after > 0
            && after < SETTING,
        "unexpected compaction record: {record}"
    );
    let notices = customs(run, "notice");
    anyhow::ensure!(notices.is_empty(), "nobody waited, yet: {notices:?}");

    // The last request opens after the summarised head and has the rest.
    let calls = run.router_evidence["calls"].as_array();
    let last = calls
        .into_iter()
        .flatten()
        .map(|call| &call["request"])
        .rfind(|request| request.get("request_id").is_some())
        .map(|request| request["messages"].to_string())
        .unwrap_or_default();
    anyhow::ensure!(
        !last.contains(MESSAGES[0]) && MESSAGES[2..].iter().all(|text| last.contains(text)),
        "the last request is not the tail: {}",
        last.chars().take(400).collect::<String>()
    );
    Ok(())
}

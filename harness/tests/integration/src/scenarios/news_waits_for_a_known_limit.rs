//! INT-101 — a message nobody sits in front of isn't sent into a usage limit that
//! is known: its turn waits for the end of it without asking the provider.
//!
//! The first turn fails with a usage limit that ends a little later. The setting
//! `limits.carry_on` is off, so the conversation stays there. Then a message with
//! `options.carry_on` comes, as from a schedule. The model is not asked for it: the
//! conversation waits for the time that was named, and then both messages get
//! their one reply.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const MESSAGE: &str = "Summarize the release notes.";
const NEWS: &str = "The build is done.";
const REPLY: &str = "The release is built and summarized.";
/// Long enough for the second message to come while the limit holds.
const LIMIT_MS: u64 = 20_000;

fn request() -> Request {
    Request::new()
        .turn_request_step(0)
        .system_prompt_sha256("{{system_prompt_sha256}}")
        .without_tools()
}

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-101";
    Scenario::new(
        ID,
        "news-waits-for-a-known-limit",
        "A message nobody sits in front of waits for the end of a usage limit the harness \
         already knows of, without asking the provider, and is answered once when it is over.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(Send::message(MESSAGE).idempotency_key("{{run_id}}:integration-101"))
    .terminal_turn_statuses(["failed", "failed", "completed"])
    .parked_completions(1)
    .generation(
        Generation::new(1)
            .expect(request().messages_exact([Message::user(MESSAGE)]))
            .respond(Response::usage_limit("usage limit reached", "five_hour", 0))
            .limit_resets_in_ms(LIMIT_MS),
    )
    .probe_after_matching(
        1,
        "harness::usage-limits::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "waits": [{ "state": "off" }] }),
    )
    .probe_after(
        1,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": NEWS,
            "idempotency_key": "{{run_id}}:integration-101-news",
            "options": { "carry_on": true },
        }),
    )
    .probe_after_parked_matching(
        1,
        "harness::usage-limits::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "waits": [{ "state": "waiting", "by": "send" }] }),
    )
    .generation(
        Generation::new(2)
            .expect(request().messages_exact([Message::user(MESSAGE), Message::user(NEWS)]))
            .respond(Response::text(REPLY, 12, 6)),
    )
    .scenario_timeout_ms(90_000)
    .expect_traces(3)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([REPLY])?;
    let (users, _, _) = run.message_counts();
    anyhow::ensure!(users == 2, "expected two user messages, found {users}");
    run.expect_no_duplicate_messages()?;
    let errors: Vec<_> = run
        .transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == "error")
        .map(|item| &item["custom"]["data"])
        .collect();
    let [met, known] = errors.as_slice() else {
        anyhow::bail!("expected two failed turns: {errors:?}")
    };
    let resets_at_ms = met["details"]["resets_at_ms"].as_u64();
    for error in [met, known] {
        anyhow::ensure!(
            error["code"] == "llm.usage_limit"
                && error["details"]["resets_at_ms"].as_u64() == resets_at_ms,
            "a turn failed for another reason than the one limit: {errors:?}"
        );
    }
    let asked = run.traces.spans_named("execute router::chat");
    let asked_at_ms = asked
        .iter()
        .map(|span| span.start_time_unix_nano / 1_000_000)
        .max();
    anyhow::ensure!(
        asked.len() == 2 && resets_at_ms.is_some() && asked_at_ms >= resets_at_ms,
        "it did not wait for the limit: over at {resets_at_ms:?}, the model was asked {} times, \
         last at {asked_at_ms:?}",
        asked.len()
    );
    anyhow::ensure!(
        run.status["status"] == "completed" && run.status["waiting_for_limit"].is_null(),
        "the conversation still stands at its limit: {}",
        run.status
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_message_comes_while_the_limit_holds() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(
            fixture.expected_turn_statuses,
            ["failed", "failed", "completed"]
        );
        let limited = &fixture.script.generations[0];
        assert_eq!(limited.limit_resets_in_ms, Some(LIMIT_MS));
        let news = &fixture.probe_actions[1];
        assert_eq!(
            (news.after_turns, news.function_id.as_str()),
            (1, "harness::send")
        );
        assert_eq!(news.payload["options"]["carry_on"], true);
    }
}

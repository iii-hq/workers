//! INT-075 — a conversation at its provider's usage limit carries on by itself
//! once the limit is over, also when the harness died meanwhile.
//!
//! The first turn fails with a usage limit that ends a little later. The
//! setting `limits.carry_on` is switched on then, so the conversation waits.
//! While it does, the harness is killed and a new process started. Nobody
//! sends anything any more: the new process finds the wait in the state worker,
//! runs the failed answer again when the limit is over, once, and the same user
//! message gets its reply.

use serde_json::json;

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::{RESTART_HARNESS_ACTION, ScenarioFixture};

const MESSAGE: &str = "Summarize the release notes.";
const REPLY: &str = "The release adds waiting at a limit.";
/// Long enough for the new process to be up before the limit is over.
const LIMIT_MS: u64 = 20_000;

fn request() -> Request {
    Request::new()
        .turn_request_step(0)
        .system_prompt_sha256("{{system_prompt_sha256}}")
        .messages_exact([Message::user(MESSAGE)])
        .without_tools()
}

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-075";
    Scenario::new(
        ID,
        "usage-limit-carries-on",
        "A conversation that hit its provider's usage limit waits, survives a harness that dies \
         meanwhile, and runs the failed answer again by itself, once, when the limit is over.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(Send::message(MESSAGE).idempotency_key("{{run_id}}:integration-075"))
    .terminal_turn_statuses(["failed", "completed"])
    .generation(
        Generation::new(1)
            .expect(request())
            .respond(Response::usage_limit("usage limit reached", "five_hour", 0))
            .limit_resets_in_ms(LIMIT_MS),
    )
    .probe_after(
        1,
        "harness::chat-settings::set",
        json!({ "patch": { "limits": { "carry_on": true } } }),
    )
    .probe_after_matching(
        1,
        "harness::usage-limits::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "waits": [{ "state": "waiting", "by": "setting" }] }),
    )
    .probe_after(1, RESTART_HARNESS_ACTION, json!({ "down_ms": 1_500 }))
    .probe_after_matching(
        1,
        "harness::usage-limits::list",
        json!({ "session_id": "{{session_id}}" }),
        json!({ "waits": [{ "state": "waiting", "by": "setting" }] }),
    )
    .generation(
        Generation::new(2)
            .expect(request())
            .respond(Response::text(REPLY, 12, 6)),
    )
    .scenario_timeout_ms(90_000)
    .expect_traces(2)
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([REPLY])?;
    // One user message: the answer is run again, the message is not sent again.
    let (users, _, _) = run.message_counts();
    anyhow::ensure!(users == 1, "expected one user message, found {users}");
    run.expect_no_duplicate_messages()?;
    let errors: Vec<_> = run
        .transcript
        .iter()
        .filter(|item| item["custom"]["custom_type"] == "error")
        .map(|item| &item["custom"]["data"])
        .collect();
    let [error] = errors.as_slice() else {
        anyhow::bail!("expected one failed turn: {errors:?}")
    };
    anyhow::ensure!(
        error["code"] == "llm.usage_limit",
        "the first turn failed for another reason: {error}"
    );
    let resets_at_ms = error["details"]["resets_at_ms"].as_u64();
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
    fn the_harness_dies_while_the_conversation_waits_and_nobody_sends_again() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_turn_statuses, ["failed", "completed"]);
        let limited = &fixture.script.generations[0];
        assert_eq!(limited.limit_resets_in_ms, Some(LIMIT_MS));
        let actions: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.after_turns, action.function_id.as_str()))
            .collect();
        assert_eq!(
            actions,
            [
                (1, "harness::chat-settings::set"),
                (1, "harness::usage-limits::list"),
                (1, RESTART_HARNESS_ACTION),
                (1, "harness::usage-limits::list"),
            ]
        );
    }
}

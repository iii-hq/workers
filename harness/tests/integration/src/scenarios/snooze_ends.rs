//! INT-100 — whoever observes hears that a snooze is over.
//!
//! After its only turn the conversation is put to sleep for two seconds
//! through the real `session::snooze`. Nobody does anything then: when the
//! time has come, session-manager calls `session::on-meta-updated` once more by
//! itself, across the engine, with `metadata.snoozed.woke_at` set.
//!
//! `{{now_plus_…ms}}` is resolved when the call is made, not when the run
//! starts, so a slow turn doesn't use the two seconds up.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::fixtures::ScenarioFixture;

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-100";
    const MESSAGE: &str = "Say hello.";

    let model = Model::scripted("fixture-model");
    let record =
        ControlledFunction::new("{{run_id}}::record", "Record a change of the conversation.")
            .request_schema(json!({ "type": "object" }))
            .returns_text("recorded");

    Scenario::new(
        ID,
        "snooze-ends",
        "An observer of session::on-meta-updated hears that a snooze is over when its time has \
         come, without anybody calling anything.",
        ScenarioDriver::Direct,
        model,
    )
    .send(Send::message(MESSAGE).idempotency_key("{{run_id}}:integration-100"))
    .function(record.clone())
    // It takes no args; the run has no other conversation.
    .probe_observe_after(1, "session::on-meta-updated", Value::Null, record.id())
    .probe_after(
        1,
        "session::snooze",
        json!({ "session_id": "{{session_id}}", "until": "{{now_plus_2000ms}}" }),
    )
    // Asleep, then over.
    .await_target_calls(2)
    // Neither the observer nor the snooze makes a turn.
    .expect_traces(1)
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(MESSAGE)])
                    .tools_subset([]),
            )
            .respond(Response::text("Hello.", 8, 2)),
    )
    .verify(|run| {
        run.expect_target_calls(2)?;
        let changes: Vec<&Value> = run.target_calls.iter().map(|call| &call["input"]).collect();
        anyhow::ensure!(
            changes
                .iter()
                .all(|change| change["session_id"] == run.session_id),
            "a change of another conversation: {changes:?}"
        );
        let snooze = |change: &Value, key: &str| change["metadata"]["snoozed"][key].as_i64();
        let until = snooze(changes[0], "until");
        anyhow::ensure!(
            until.is_some() && snooze(changes[0], "woke_at").is_none(),
            "the conversation was not put to sleep first: {changes:?}"
        );
        anyhow::ensure!(
            snooze(changes[1], "until") == until && snooze(changes[1], "woke_at") >= until,
            "nobody was told that the snooze is over: {changes:?}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snooze_comes_after_the_only_turn_and_ends_by_itself() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 1);
        assert_eq!(fixture.await_target_calls, Some(2));
        assert_eq!(fixture.expected_traces(), 1);
        let calls: Vec<&str> = fixture
            .probe_actions
            .iter()
            .map(|action| action.function_id.as_str())
            .collect();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1], "session::snooze");
        assert!(
            fixture
                .probe_actions
                .iter()
                .all(|action| action.after_turns == 1)
        );
    }
}

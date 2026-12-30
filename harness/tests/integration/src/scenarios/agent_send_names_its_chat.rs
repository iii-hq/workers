//! INT-066 — a message an agent sends to another chat still names its chat
//! when it is read back.
//!
//! The harness writes `sender` on `session::append`, session-manager stores it
//! and hands it out on `session::messages`, and each declares the type for
//! itself. Here both are the real workers.
//!
//! The run's chat gets two messages. The first is the run's own send, from
//! outside any chat. The second comes from the agent of a second chat, which
//! the probe starts after the first turn and whose model calls
//! `harness::send`. Read back, only the second has a `sender`: that chat, with
//! its title. The model reads one line before that message that says which chat
//! wrote it; the entry holds the message as it was sent.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::{RunEvidence, message_text};
use crate::fixtures::ScenarioFixture;

const SEND: &str = "harness::send";

const FROM_OUTSIDE: &str = "Keep a list of the things that are still open before the release.";
const FIRST_REPLY: &str = "the list is empty so far";
const FROM_AGENT: &str = "Add the changelog to the list, it is still missing.";
/// What the harness puts before the agent's message in the request.
const NOTE: &str =
    "[Sent by the agent in chat {{run_id}}-caller, titled \"Release check\", not by the user.]";
const SECOND_REPLY: &str = "the changelog is on the list";

const CALLER_TITLE: &str = "Release check";
const CALLER_PROMPT: &str = "Your session id is {{run_id}}-caller[.]";
const TO_CALLER: &str = "Tell the other chat that the changelog is missing.";

pub(super) fn scenario() -> ScenarioFixture {
    const ID: &str = "INT-066";

    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "agent-send-names-its-chat",
        "A message an agent sends to another chat names the agent's chat on session::messages; \
         one from outside a chat names nobody.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(FROM_OUTSIDE)
            .idempotency_key("{{run_id}}:integration-066")
            .without_functions(),
    )
    // The caller's last step and the turn its message starts run side by side.
    .match_any_dispatch()
    .terminal_turns(2)
    .probe_after(
        1,
        SEND,
        json!({
            "session_id": "{{run_id}}-caller",
            "session": { "title": CALLER_TITLE },
            "message": TO_CALLER,
            "model": model.id,
            "provider": model.provider,
            "options": { "functions": { "allow": [SEND], "expose": "native" } }
        }),
    )
    // The caller's own completion reaches no observer of the run.
    .await_generations()
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(FROM_OUTSIDE)])
                    .without_tools(),
            )
            .respond(Response::text(FIRST_REPLY, 12, 4)),
    )
    // The caller: its agent sends to the run's chat.
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(CALLER_PROMPT)
                    .messages_exact([Message::user(TO_CALLER)])
                    .tools_subset([]),
            )
            .respond(Response::function_call_raw(
                "call-send",
                SEND,
                json!({ "session_id": "{{session_id}}", "message": FROM_AGENT }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(
                Request::new()
                    .turn_request_step(1)
                    .system_prompt_regex(CALLER_PROMPT)
                    .messages_subset([
                        json!({ "role": "user" }),
                        json!({ "role": "assistant", "content": [
                            { "type": "function_call", "id": "call-send", "function_id": SEND }
                        ] }),
                        json!({ "role": "function_result", "function_call_id": "call-send",
                                "is_error": false }),
                    ])
                    .tools_subset([]),
            )
            .respond(Response::text("told the other chat", 10, 2)),
    )
    // The run's chat again: the agent's message opens with who wrote it.
    .generation(
        Generation::new(4)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([
                        Message::user(FROM_OUTSIDE),
                        Message::assistant_text(FIRST_REPLY, &model, 12, 4),
                        json!({ "role": "user", "content": [
                            { "type": "text", "text": NOTE },
                            { "type": "text", "text": FROM_AGENT }
                        ] }),
                    ])
                    .without_tools(),
            )
            .respond(Response::text(SECOND_REPLY, 18, 5)),
    )
    .verify(verify)
    .build()
}

fn verify(run: &RunEvidence) -> anyhow::Result<()> {
    run.expect_assistant_texts([FIRST_REPLY, SECOND_REPLY])?;
    run.expect_message_counts(2, 2, 0)?;
    check_senders(&run.transcript, &format!("{}-caller", run.run_id))?;
    run.expect_no_duplicate_messages()
}

/// The two messages as `session::messages` returned them: the outside one has
/// no `sender`, the agent's has exactly the caller's.
fn check_senders(transcript: &[Value], caller: &str) -> anyhow::Result<()> {
    let outside = user_message(transcript, FROM_OUTSIDE)?;
    anyhow::ensure!(
        outside.get("sender").is_none(),
        "a message from outside a chat must name nobody: {outside}"
    );
    let from_agent = user_message(transcript, FROM_AGENT)?;
    let expected = json!({ "kind": "session", "session_id": caller, "title": CALLER_TITLE });
    anyhow::ensure!(
        from_agent.get("sender") == Some(&expected),
        "an agent's message must name its chat, {expected}: {from_agent}"
    );
    Ok(())
}

fn user_message<'a>(transcript: &'a [Value], text: &str) -> anyhow::Result<&'a Value> {
    transcript
        .iter()
        .find(|item| item["message"]["role"] == "user" && message_text(&item["message"]) == text)
        .ok_or_else(|| anyhow::anyhow!("the chat has no user message {text:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_chat_sends_after_the_first_turn() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.expected_terminal_turns, 2);
        assert_eq!(fixture.expected_traces(), 2);
        assert!(fixture.await_generations);
        assert_eq!(fixture.probe_actions.len(), 1);
        let action = &fixture.probe_actions[0];
        assert_eq!(action.after_turns, 1);
        assert_eq!(action.function_id, SEND);
        assert_ne!(
            action.payload["session_id"],
            fixture.scenario.send.session_id.as_str()
        );
    }

    #[test]
    fn a_lost_or_changed_sender_fails() {
        let transcript = |outside: Value, from_agent: Value| {
            let mut items = vec![
                json!({ "entry_id": "e_1", "message": Message::user(FROM_OUTSIDE) }),
                json!({ "entry_id": "e_2", "message": Message::user(FROM_AGENT) }),
            ];
            for (item, sender) in items.iter_mut().zip([outside, from_agent]) {
                if !sender.is_null() {
                    item["sender"] = sender;
                }
            }
            items
        };
        let named = json!({ "kind": "session", "session_id": "c", "title": CALLER_TITLE });

        check_senders(&transcript(Value::Null, named.clone()), "c").unwrap();

        let untitled = json!({ "kind": "session", "session_id": "c" });
        let renamed = json!({ "kind": "session", "chat_id": "c", "title": CALLER_TITLE });
        for sender in [Value::Null, untitled, renamed] {
            let items = transcript(Value::Null, sender);
            assert!(check_senders(&items, "c").is_err(), "{items:?}");
        }
        assert!(check_senders(&transcript(named.clone(), named), "c").is_err());
    }
}

//! INT-060 — what a chat is linked to, over the real engine and the real
//! session worker: an agent links, unlinks and reads its OWN chat, although
//! every call names another chat that exists and claims to be the person.
//!
//! A setup call makes that other chat and links an issue to it, as a console
//! does. The agent links the same issue and a pull request, asks which chats
//! the issue is linked to (both, its own by `agent`), unlinks the pull request
//! and reads what is left. The other chat's link is still there at the end:
//! the agent's second question finds it.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::RunEvidence;
use crate::fixtures::ScenarioFixture;

const ID: &str = "INT-060";
const MESSAGE: &str = "Link the issue and its pull request, then drop the pull request.";
const REPLY: &str = "The issue is linked.";
const OTHER: &str = "{{run_id}}-other";
const LINK: &str = "harness::link";
const UNLINK: &str = "harness::unlink";
const LINKS: &str = "harness::links";
const LINKED_CHATS: &str = "harness::linked-chats";
const ISSUE: &str = "https://gitlab.example.com/acme/shop/-/issues/7";
const ISSUE_ID: &str = "issue:gitlab.example.com/acme/shop#7";
const PULL: &str = "https://github.com/acme/shop/pull/482";
const PULL_ID: &str = "pull_request:github.com/acme/shop#482";

/// The agent's calls, one a generation.
fn calls() -> [(&'static str, Value); 5] {
    [
        (
            LINK,
            json!({ "session_id": OTHER, "source": "manual",
                    "items": [{ "url": ISSUE }, { "url": PULL }] }),
        ),
        (LINKED_CHATS, json!({ "item": ISSUE })),
        (UNLINK, json!({ "session_id": OTHER, "items": [PULL] })),
        (LINKS, json!({ "session_id": OTHER })),
        (LINKED_CHATS, json!({ "item": ISSUE_ID })),
    ]
}

pub(super) fn scenario() -> ScenarioFixture {
    let request = |messages: Request| {
        messages
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .tools_subset([])
    };
    let mut scenario = Scenario::new(
        ID,
        "linked-items-own-chat",
        "An agent that names another chat links, unlinks and reads only its own, as the agent; \
         harness::linked-chats finds the chats of an item through the session worker.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-060")
            .allow_id(LINK)
            .allow_id(UNLINK)
            .allow_id(LINKS)
            .allow_id(LINKED_CHATS),
    )
    .setup_call(
        "session::ensure",
        json!({ "session_id": OTHER, "title": "Another chat" }),
        json!({ "created": true }),
    )
    .setup_call(
        LINK,
        json!({ "session_id": OTHER, "source": "manual", "items": [{ "url": ISSUE }] }),
        json!({ "skipped": [] }),
    );
    let calls = calls();
    let last = calls.len() as u64 + 1;
    for (at, (function_id, arguments)) in calls.into_iter().enumerate() {
        let step = at as u64 + 1;
        let messages = if step == 1 {
            Request::new().messages_exact([Message::user(MESSAGE)])
        } else {
            Request::new().messages_subset([Message::user(MESSAGE)])
        };
        scenario = scenario.generation(Generation::new(step).expect(request(messages)).respond(
            Response::function_call_raw(&format!("call-{step}"), function_id, arguments, 8, 4),
        ));
    }
    scenario
        .generation(
            Generation::new(last)
                .expect(request(
                    Request::new().messages_subset([Message::user(MESSAGE)]),
                ))
                .respond(Response::text(REPLY, 12, 3)),
        )
        .verify(|run| {
            let own = run.session_id.as_str();
            let other = OTHER.replace("{{run_id}}", &run.run_id);

            let linked = answers(run, LINK, 1)?[0];
            anyhow::ensure!(
                linked["session_id"] == own && ids(&linked["items"]) == [ISSUE_ID, PULL_ID],
                "the agent's links must land on its own chat: {linked}"
            );
            for item in linked["items"].as_array().into_iter().flatten() {
                anyhow::ensure!(item["source"] == "agent", "linked by the agent: {item}");
            }

            let unlinked = answers(run, UNLINK, 1)?[0];
            let read = answers(run, LINKS, 1)?[0];
            for left in [unlinked, read] {
                anyhow::ensure!(
                    left["session_id"] == own && ids(&left["items"]) == [ISSUE_ID],
                    "only the issue is left, on the agent's own chat: {left}"
                );
            }

            for found in answers(run, LINKED_CHATS, 2)? {
                let mut chats: Vec<(&str, &str)> = found["chats"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|chat| {
                        Some((chat["session_id"].as_str()?, chat["source"].as_str()?))
                    })
                    .collect();
                chats.sort_unstable();
                let mut expected = [(own, "agent"), (other.as_str(), "manual")];
                expected.sort_unstable();
                anyhow::ensure!(
                    found["item"] == ISSUE_ID && chats == expected,
                    "both chats have the issue, each by who linked it: {found}"
                );
            }
            run.expect_assistant_texts([REPLY])?;
            run.expect_no_duplicate_messages()
        })
        .build()
}

/// What `function_id` answered the agent, call by call.
fn answers<'a>(
    run: &'a RunEvidence,
    function_id: &str,
    count: usize,
) -> anyhow::Result<Vec<&'a Value>> {
    let results = run.function_results(function_id);
    anyhow::ensure!(
        results.len() == count,
        "expected {count} {function_id} results, got {}",
        results.len()
    );
    results
        .into_iter()
        .map(|result| {
            anyhow::ensure!(
                result["is_error"] == json!(false),
                "{function_id} failed: {result}"
            );
            Ok(&result["details"])
        })
        .collect()
}

fn ids(items: &Value) -> Vec<&str> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["id"].as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_call_that_takes_a_chat_names_the_other_one() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.setup_calls.len(), 2);
        assert_eq!(fixture.script.generations.len(), calls().len() + 1);
        for (function_id, arguments) in calls() {
            let named = arguments.get("session_id").and_then(Value::as_str);
            let expected = (function_id != LINKED_CHATS).then_some(OTHER);
            assert_eq!(named, expected, "{function_id}");
        }
    }
}

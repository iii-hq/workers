//! INT-061 — a linked item shows how it stands now, over the real engine and
//! the real session worker: the harness asks the worker the item belongs to.
//!
//! The controlled function is that worker's reader. The agent links an item
//! by its key alone, which asks the reader once. The turn's last generation is
//! held until then, so the turn's end asks a second time. A worker is asked about
//! a chat once at a time, so with the second call the first answer is stored:
//! `harness::links` has its title, state, checks and stack. The session's
//! metadata only names the item, in every event of it.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use crate::evidence_data::RunEvidence;
use crate::fixtures::{GATE_ACTION, ScenarioFixture};

const ID: &str = "INT-061";
const MESSAGE: &str = "Link the ticket about the till to this chat.";
const REPLY: &str = "The ticket is linked.";
const LINK: &str = "harness::link";
const LINKS: &str = "harness::links";
/// The run's id is a worker's name, as a provider must be.
const READER: &str = "{{run_id}}::linked-items::read";
const ITEM_ID: &str = "issue:{{run_id}}#5";
const GATE: &str = "linked-items-read";

fn link() -> Value {
    json!({ "items": [{ "kind": "issue", "provider": "{{run_id}}", "key": "5" }] })
}

/// How the item stands, as the reader says it and as the chat has it then.
/// Without its id: what a probe expects is compared as it is written.
fn standing() -> Value {
    json!({
        "title": "Fix the till",
        "state": { "category": "open", "name": "In review" },
        "checks": { "total": 3, "passed": 2, "failed": 0, "running": 1 },
        "stack": { "id": "till", "size": 2, "position": 1 }
    })
}

pub(super) fn scenario() -> ScenarioFixture {
    let request = |messages: Request| {
        messages
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .tools_subset([])
    };
    let mut answer = standing();
    answer["id"] = json!(ITEM_ID);
    let reader = ControlledFunction::new(READER, "Read how linked items stand.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "items": [answer] }));
    let chat = json!({ "session_id": "{{session_id}}" });
    Scenario::new(
        ID,
        "linked-items-refresh",
        "The worker an item belongs to is asked how it stands after the item was linked and after \
         the turn ended, and harness::links has its answer.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-061")
            .allow_id(LINK),
    )
    .function(reader)
    .expect_traces(1)
    .probe_after_target_calls(1, GATE_ACTION, json!({ "gate": GATE }))
    // Only waits for the second call.
    .probe_after_target_calls(2, LINKS, chat.clone())
    .probe_after_matching(1, LINKS, chat, json!({ "items": [standing()] }))
    .generation(
        Generation::new(1)
            .expect(request(
                Request::new().messages_exact([Message::user(MESSAGE)]),
            ))
            .respond(Response::function_call_raw("call-1", LINK, link(), 8, 4)),
    )
    .generation(
        Generation::new(2)
            .expect(request(
                Request::new().messages_subset([Message::user(MESSAGE)]),
            ))
            .gate(GATE)
            .respond(Response::text(REPLY, 12, 3)),
    )
    .verify(|run| {
        let id = ITEM_ID.replace("{{run_id}}", &run.run_id);
        anyhow::ensure!(
            run.target_calls.len() >= 2,
            "the link and the turn's end each ask: {:?}",
            run.target_calls
        );
        for asked in &run.target_calls {
            anyhow::ensure!(
                *asked
                    == json!({ "items": [{ "id": id, "kind": "issue", "host": "", "scope": "",
                                           "key": "5" }] }),
                "the reader is asked for the item by what names it: {asked}"
            );
        }
        metadata_only_names(run, &[&id])?;
        run.expect_assistant_texts([REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

/// Whether the session's metadata had these linked items, and never how one
/// stands.
pub(super) fn metadata_only_names(run: &RunEvidence, ids: &[&str]) -> anyhow::Result<()> {
    let mut linked = Vec::new();
    for event in &run.meta_updates {
        let items = event["metadata"]["linked_items"].as_array();
        for item in items.into_iter().flatten() {
            for field in ["title", "state", "checks", "stack"] {
                anyhow::ensure!(
                    item.get(field).is_none(),
                    "the metadata only names an item, and this has `{field}`: {item}"
                );
            }
            linked.extend(item["id"].as_str());
        }
    }
    for id in ids {
        anyhow::ensure!(
            linked.contains(id),
            "the metadata has {id} among the linked items: {linked:?}"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_is_read_after_the_second_call() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let actions = &fixture.probe_actions;
        let waits: Vec<_> = actions
            .iter()
            .map(|action| (action.after_turns, action.after_target_calls))
            .collect();
        assert_eq!(waits, [(0, Some(1)), (0, Some(2)), (1, None)]);
        let expected = serde_json::to_string(&actions[2].expected_output).unwrap();
        assert!(expected.contains("Fix the till"), "{expected}");
        // The runner fills in placeholders nowhere there.
        assert!(!expected.contains("{{"), "{expected}");
    }
}

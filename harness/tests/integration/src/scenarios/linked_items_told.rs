//! INT-069 — an agent is told how a linked item stands only when it could ask
//! the item's worker itself, over the real engine, the real session worker and
//! a turn of the agent.
//!
//! The agent links two items of two workers, whose readers are stand-ins and
//! say the same of both. It may call one of the readers and not the other. The
//! controlled function observes `harness::links::on-changed` and hears of the
//! link and of each reader's answer; the generation that calls
//! `harness::links` is held until then. So its result can only lack what the
//! harness left out, and the same read from outside a turn has all of it. The
//! events and the session's metadata have none of it.
//!
//! Then it searches for the branch of each: `session::search` goes from the
//! harness to the session worker, which asks the harness back for the agent of
//! this session. The chat is found by the branch of the one it may read.
//!
//! The stack has no approval gate: here the agent's functions alone decide.
//! What the gate's answers do is in `linked_items/tests/seeing.rs`.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use super::linked_items_refresh::metadata_only_names;
use crate::evidence_data::message_text;
use crate::fixtures::{GATE_ACTION, OBSERVE_ACTION, ScenarioFixture};

const ID: &str = "INT-069";
const MESSAGE: &str = "Link the pull request and the issue about the till, then look at them.";
const REPLY: &str = "Both are linked.";
const LINK: &str = "harness::link";
const LINKS: &str = "harness::links";
const SEARCH: &str = "session::search";
const ON_CHANGED: &str = "harness::links::on-changed";
/// The link of both items, and the answer of each reader.
const CHANGES: usize = 3;
const WATCHER: &str = "{{run_id}}::told";
const START: &str = "watching";
const TOLD: &str = "told";
const TITLE: &str = "Fix the till";

/// The one whose reader the agent may call.
const PULL: &str = "https://github.com/acme/shop/pull/482";
const PULL_ID: &str = "pull_request:github.com/acme/shop#482";
const PULL_READER: &str = "github::linked-items::read";
/// No word of either branch is in the chat.
const PULL_BRANCH: &str = "Quartz/Heron-7";
/// The one whose reader it may not call.
const ISSUE: &str = "https://gitlab.com/acme/shop/-/issues/7";
const ISSUE_ID: &str = "issue:gitlab.com/acme/shop#7";
const ISSUE_READER: &str = "gitlab::linked-items::read";
const ISSUE_BRANCH: &str = "quartz/osprey-9";

/// What both readers say.
fn standing() -> Value {
    json!({ "title": TITLE, "state": { "category": "open", "name": "In review" } })
}

/// A reader's answer about `id`.
fn answer(id: &str, branch: &str) -> Value {
    let mut item = standing();
    item["id"] = json!(id);
    item["branch"] = json!(branch);
    json!({ "items": [item] })
}

pub(super) fn scenario() -> ScenarioFixture {
    let request = |messages: Request| {
        messages
            .turn_request()
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .tools_subset([])
    };
    let watcher = ControlledFunction::new(WATCHER, "Hear that the linked items changed.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "ok": true }));
    let later = || request(Request::new().messages_subset([Message::user(MESSAGE)]));
    Scenario::new(
        ID,
        "linked-items-told",
        "An agent reads two linked items that stand the same: harness::links tells it title and \
         state of the one whose reader it may call and only the name of the other, and tells both \
         outside a turn. Its session::search finds the chat by the branch of that one only.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .stand_in_function(PULL_READER, answer(PULL_ID, PULL_BRANCH))
    .stand_in_function(ISSUE_READER, answer(ISSUE_ID, ISSUE_BRANCH))
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-069")
            .allow_id(LINK)
            .allow_id(LINKS)
            .allow_id(SEARCH)
            .allow_id(PULL_READER),
    )
    .function(watcher)
    .expect_traces(1)
    .probe_after(
        0,
        OBSERVE_ACTION,
        json!({
            "function_id": ON_CHANGED,
            "filters": { "input.session_id": { "$eq": "{{session_id}}" } },
            "target": WATCHER
        }),
    )
    .probe_after(0, GATE_ACTION, json!({ "gate": START }))
    .probe_after_target_calls(CHANGES, GATE_ACTION, json!({ "gate": TOLD }))
    .probe_after_matching(
        1,
        LINKS,
        json!({ "session_id": "{{session_id}}" }),
        json!({ "items": [standing(), standing()] }),
    )
    .generation(
        Generation::new(1)
            .expect(request(
                Request::new().messages_exact([Message::user(MESSAGE)]),
            ))
            .gate(START)
            .respond(Response::function_call_raw(
                "call-1",
                LINK,
                json!({ "items": [{ "url": PULL }, { "url": ISSUE }] }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(2)
            .expect(later())
            .gate(TOLD)
            .respond(Response::function_call_raw(
                "call-2",
                LINKS,
                json!({}),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(3)
            .expect(later())
            .respond(Response::function_call_raw(
                "call-3",
                SEARCH,
                json!({ "query": PULL_BRANCH.to_lowercase() }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(4)
            .expect(later())
            .respond(Response::function_call_raw(
                "call-4",
                SEARCH,
                json!({ "query": ISSUE_BRANCH }),
                8,
                4,
            )),
    )
    .generation(
        Generation::new(5)
            .expect(later())
            .respond(Response::text(REPLY, 12, 3)),
    )
    .verify(|run| {
        let results = run.function_results(LINKS);
        let [result] = results.as_slice() else {
            anyhow::bail!("one {LINKS} result, got {}", results.len());
        };
        tells_one_and_names_the_other(result)?;
        finds_the_chat_by_one_branch(&run.function_results(SEARCH))?;
        metadata_only_names(run, &[PULL_ID, ISSUE_ID])?;
        for event in &run.target_calls {
            anyhow::ensure!(
                !event.to_string().contains(TITLE),
                "{ON_CHANGED} says which items changed, not how: {event}"
            );
        }
        run.expect_assistant_texts([REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

/// What the agent's `harness::links` result has to say of the two items.
fn tells_one_and_names_the_other(result: &Value) -> anyhow::Result<()> {
    anyhow::ensure!(
        result["is_error"] == json!(false),
        "{LINKS} failed: {result}"
    );
    let items = result["details"]["items"].as_array();
    let Some([pull, issue]) = items.map(Vec::as_slice) else {
        anyhow::bail!("both items are listed: {result}");
    };
    let whole = standing();
    anyhow::ensure!(
        pull["id"] == PULL_ID && pull["title"] == TITLE && pull["state"] == whole["state"],
        "the agent may call {PULL_READER}, so it is told how the item stands: {pull}"
    );
    anyhow::ensure!(
        issue["id"] == ISSUE_ID && issue["url"] == ISSUE && issue["source"] == "agent",
        "the other item is there as it was named: {issue}"
    );
    for field in ["title", "state", "checks", "stack", "branch"] {
        anyhow::ensure!(
            issue.get(field).is_none(),
            "the agent may not call {ISSUE_READER}, so it is not told `{field}`: {issue}"
        );
    }
    // What the model reads is the text.
    let text = message_text(result);
    anyhow::ensure!(
        text.matches(TITLE).count() == 1 && text.contains(ISSUE_ID),
        "the text says the same: {text}"
    );
    Ok(())
}

/// What the agent's two searches have to answer.
fn finds_the_chat_by_one_branch(results: &[&Value]) -> anyhow::Result<()> {
    let [pull, issue] = results else {
        anyhow::bail!("two {SEARCH} results, got {}", results.len());
    };
    for (result, hits) in [(pull, 1), (issue, 0)] {
        anyhow::ensure!(
            result["is_error"] == json!(false),
            "{SEARCH} failed: {result}"
        );
        let found = result["details"]["results"].as_array();
        anyhow::ensure!(
            found.is_some_and(|found| found.len() == hits),
            "{hits} chats by this branch: {result}"
        );
    }
    let hit = &pull["details"]["results"][0];
    anyhow::ensure!(
        hit["branch"] == PULL_BRANCH && hit["matched_in"] == "branch",
        "the hit names the branch: {hit}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(pull: Value, issue: Value) -> Value {
        let details = json!({ "session_id": "s", "items": [pull, issue] });
        json!({ "role": "function_result", "function_id": LINKS, "is_error": false,
                "content": [{ "type": "text", "text": details.to_string() }], "details": details })
    }

    fn item(id: &str, url: &str, told: bool) -> Value {
        let mut item = if told { standing() } else { json!({}) };
        item["id"] = json!(id);
        item["url"] = json!(url);
        item["source"] = json!("agent");
        item
    }

    #[test]
    fn one_item_is_told_and_the_other_only_named() {
        let of = |pull: bool, issue: bool| {
            let items = result(item(PULL_ID, PULL, pull), item(ISSUE_ID, ISSUE, issue));
            tells_one_and_names_the_other(&items).is_ok()
        };
        assert!(of(true, false));
        assert!(!of(true, true), "the harness kept nothing back");
        assert!(!of(false, false), "it kept back what the agent may read");
    }

    #[test]
    fn the_search_finds_the_chat_by_the_branch_it_may_read() {
        let searched = |branches: &[&str]| {
            let hit = |branch: &&str| json!({ "branch": branch, "matched_in": "branch" });
            let hits: Vec<_> = branches.iter().map(hit).collect();
            json!({ "is_error": false, "details": { "results": hits } })
        };
        let (own, none) = (searched(&[PULL_BRANCH]), searched(&[]));
        assert!(finds_the_chat_by_one_branch(&[&own, &none]).is_ok());
        assert!(finds_the_chat_by_one_branch(&[&none, &none]).is_err());
        assert!(finds_the_chat_by_one_branch(&[&own, &searched(&[ISSUE_BRANCH])]).is_err());
        assert!(finds_the_chat_by_one_branch(&[&own]).is_err());
    }

    #[test]
    fn the_agent_reads_after_both_readers_answered() {
        let fixture = scenario();
        fixture.validate().unwrap();
        let allowed = &fixture
            .scenario
            .send
            .options
            .functions
            .as_ref()
            .unwrap()
            .allow;
        assert!(allowed.iter().any(|id| id == PULL_READER));
        assert!(!allowed.iter().any(|id| id == ISSUE_READER));
        let steps: Vec<_> = fixture
            .probe_actions
            .iter()
            .map(|action| (action.function_id.as_str(), action.after_target_calls))
            .collect();
        assert_eq!(
            steps,
            [
                (OBSERVE_ACTION, None),
                (GATE_ACTION, None),
                (GATE_ACTION, Some(CHANGES)),
                (LINKS, None)
            ]
        );
    }
}

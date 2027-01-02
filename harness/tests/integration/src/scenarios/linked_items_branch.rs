//! INT-068 — the pull request of the branch a chat works on is linked by
//! itself, over the real engine, the real session worker and the real shell
//! worker (`ide`), in a git checkout.
//!
//! The setup calls make that checkout through `shell::exec`: one commit, whose
//! hash is always the same, and a remote with a sign-in in its address. The
//! worker that finds pull requests is a stand-in that knows one at that commit.
//! The controlled function observes `harness::links::on-changed`, before the
//! generation answers, and hears of the link, which comes after the turn ended.
//! The metadata names the pull request, and `harness::links` how it stands.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{
    ControlledFunction, Generation, Message, Model, Request, Response, Scenario, Send,
};
use super::linked_items_refresh::metadata_only_names;
use crate::fixtures::{GATE_ACTION, OBSERVE_ACTION, ScenarioFixture};

const ID: &str = "INT-068";
const MESSAGE: &str = "How is the till?";
const REPLY: &str = "The till is fixed.";
const EXEC: &str = "shell::exec";
const SESSION: &str = "session::get";
const LINKS: &str = "harness::links";
const WATCHER: &str = "{{run_id}}::linked";
const PARENT: &str = "/tmp/{{run_id}}";
const FOLDER: &str = "/tmp/{{run_id}}/shop";
const START: &str = "watching";
const PULL: &str = "https://github.com/acme/shop/pull/482";
const PULL_ID: &str = "pull_request:github.com/acme/shop#482";
const HEAD: &str = "a3930392daa77b4529bdb906feb685ab6a7dda2e";
/// What `git fast-import` makes [`HEAD`] of.
const COMMIT: &str = "commit refs/heads/fix/till\n\
                      committer Mira <mira@example.com> 1700000000 +0000\n\
                      data 13\nFix the till\n";

fn git(args: &[&str]) -> Value {
    json!({ "command": "git", "args": args })
}

/// The same, in the checkout.
fn in_folder(mut call: Value) -> Value {
    call["cwd"] = json!(FOLDER);
    call
}

pub(super) fn scenario() -> ScenarioFixture {
    let watcher = ControlledFunction::new(WATCHER, "Hear that something was linked.")
        .request_schema(json!({ "type": "object" }))
        .returns_json(json!({ "ok": true }));
    let found = json!({
        "url": PULL, "title": "Fix the till", "state": { "category": "open" }, "head": HEAD
    });
    let mut commit = in_folder(git(&["fast-import", "--quiet"]));
    commit["stdin"] = json!(COMMIT);
    let remote = "https://mira:token@github.com/acme/shop.git";
    let done = json!({ "exit_code": 0 });
    let chat = json!({ "session_id": "{{session_id}}" });
    Scenario::new(
        ID,
        "linked-items-branch",
        "After a turn the chat has the branch of its folder, read with git through the real shell \
         worker, and the open pull request at its commit is linked.",
        ScenarioDriver::Direct,
        Model::scripted("fixture-model"),
    )
    .worker("ide")
    .stand_in_function("github::linked-items::find", json!({ "items": [found] }))
    .setup_call(
        EXEC,
        git(&["init", "-q", "-b", "fix/till", FOLDER]),
        done.clone(),
    )
    .setup_call(EXEC, commit, done.clone())
    .setup_call(
        EXEC,
        in_folder(git(&["remote", "add", "origin", remote])),
        done,
    )
    .send(
        Send::message(MESSAGE)
            .idempotency_key("{{run_id}}:integration-068")
            .metadata(json!({ "fs_scope": { "root": FOLDER } })),
    )
    .function(watcher)
    .expect_traces(1)
    .probe_after(
        0,
        OBSERVE_ACTION,
        json!({
            "function_id": "harness::links::on-changed",
            "filters": { "input.session_id": { "$eq": "{{session_id}}" } },
            "target": WATCHER
        }),
    )
    .probe_after(0, GATE_ACTION, json!({ "gate": START }))
    // Only waits for the link.
    .probe_after_target_calls(1, SESSION, chat.clone())
    .probe_after_matching(
        1,
        SESSION,
        chat.clone(),
        json!({ "meta": { "metadata": {
            "git": { "branch": "fix/till", "head": HEAD, "host": "github.com",
                     "scope": "acme/shop" },
            "linked_items": [{ "url": PULL, "source": "branch" }]
        } } }),
    )
    .probe_after_matching(
        1,
        LINKS,
        chat,
        json!({ "items": [{ "title": "Fix the till", "state": { "category": "open" } }] }),
    )
    .probe_after(1, EXEC, json!({ "command": "rm", "args": ["-r", PARENT] }))
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request()
                    // The runtime context names the folder.
                    .system_prompt_regex("(?s).+")
                    .messages_exact([Message::user(MESSAGE)])
                    .without_tools(),
            )
            .gate(START)
            .respond(Response::text(REPLY, 12, 3)),
    )
    .verify(|run| {
        metadata_only_names(run, &[PULL_ID])?;
        run.expect_assistant_texts([REPLY])?;
        run.expect_no_duplicate_messages()
    })
    .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_link_is_waited_for_and_then_read() {
        let fixture = scenario();
        fixture.validate().unwrap();
        assert_eq!(fixture.extra_workers, ["ide"]);
        let actions = &fixture.probe_actions;
        let waits: Vec<_> = actions
            .iter()
            .map(|action| (action.function_id.as_str(), action.after_target_calls))
            .collect();
        assert_eq!(
            waits,
            [
                (OBSERVE_ACTION, None),
                (GATE_ACTION, None),
                (SESSION, Some(1)),
                (SESSION, None),
                (LINKS, None),
                (EXEC, None)
            ]
        );
        // The runner fills in placeholders nowhere there.
        let expected = serde_json::to_string(&actions[3].expected_output).unwrap();
        assert!(
            expected.contains(HEAD) && !expected.contains("{{"),
            "{expected}"
        );
    }
}

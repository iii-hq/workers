//! INT-067 — a fork is merged back into its chat, again and again.
//!
//! After the chat's turn the probe forks it at the reply (`session::fork`),
//! writes a message into the fork and merges it back (`harness::merge-fork`),
//! writes two more and merges again, and merges once more with nothing new,
//! which is refused. Then the fork goes back to between those two
//! (`session::set-active-leaf`), gets another message there and is merged.
//! Each merge leaves one `fork-merged` notice with only what the source did
//! not have yet, and the chat's next turn reads all three before its new
//! message.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::evidence_data::message_text;
use crate::fixtures::{MERGE_FORK_ACTION, ScenarioFixture};

const ID: &str = "INT-067";
const FIRST_MESSAGE: &str = "Which cookie flags does the login need?";
const FIRST_TEXT: &str = "HttpOnly and Secure.";
/// What each merge brings. The last message is written after the fork went
/// back to before the one that ends the second merge.
const ADDED: [&[&str]; 3] = [
    &["Safari also wants SameSite set to Lax."],
    &[
        "The admin login needs SameSite set to Strict.",
        "The old login page can stay as it is.",
    ],
    &["The old login page goes away."],
];
const SECOND_MESSAGE: &str = "So what do we set?";
const SECOND_TEXT: &str = "Lax for the login and Strict for the admin login.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");

    Scenario::new(
        ID,
        "merge-fork",
        "Each merge of a fork leaves one notice in its source with only what the source did not \
         have, also after the fork went back into a merged part; a merge with nothing new is \
         refused, and the source's next turn reads every notice.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(FIRST_MESSAGE)
            .idempotency_key("{{run_id}}:integration-067")
            .without_functions(),
    )
    .terminal_turns(2)
    // A merge starts no turn.
    .expect_traces(2)
    .probe_after_matching(
        1,
        MERGE_FORK_ACTION,
        json!({ "added": ADDED[..2], "instead": ADDED[2][0] }),
        json!([
            { "messages": 1, "omitted": 0 },
            { "messages": 2, "omitted": 0 },
            { "refused": "nothing_new" },
            { "messages": 1, "omitted": 0 },
        ]),
    )
    .probe_after(
        1,
        "harness::send",
        json!({
            "session_id": "{{session_id}}",
            "message": SECOND_MESSAGE,
            "idempotency_key": "{{run_id}}:integration-067-b"
        }),
    )
    .generation(
        Generation::new(1)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact([Message::user(FIRST_MESSAGE)])
                    .without_tools(),
            )
            .respond(Response::text(FIRST_TEXT, 12, 4)),
    )
    .generation(
        Generation::new(2)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_subset([Message::user(FIRST_MESSAGE), json!({ "role": "assistant" })])
                    .without_tools(),
            )
            .respond(Response::text(SECOND_TEXT, 60, 12)),
    )
    .verify(|run| {
        run.expect_assistant_texts([FIRST_TEXT, SECOND_TEXT])?;
        run.expect_message_counts(2, 2, 0)?;
        let notices: Vec<&Value> = run
            .transcript
            .iter()
            .map(|item| &item["custom"]["data"])
            .filter(|data| data["kind"] == "fork-merged")
            .collect();
        anyhow::ensure!(
            notices.len() == ADDED.len(),
            "the source holds {} merged forks, expected {}: {notices:?}",
            notices.len(),
            ADDED.len()
        );
        for (at, notice) in notices.iter().enumerate() {
            let text = notice["text"].as_str().unwrap_or_default();
            let just_the_new = ADDED.iter().enumerate().all(|(merge, texts)| {
                texts
                    .iter()
                    .all(|added| text.contains(added) == (merge == at))
            });
            anyhow::ensure!(
                just_the_new && !text.contains(FIRST_MESSAGE),
                "merge {at} does not hold just what was new: {text}"
            );
        }
        anyhow::ensure!(
            notices.windows(2).all(|pair| {
                pair[0]["fork"]["session_id"] == pair[1]["fork"]["session_id"]
                    && pair[0]["through_entry_id"] != pair[1]["through_entry_id"]
            }),
            "the merges are not steps of one fork: {notices:?}"
        );
        let request = run.router_evidence["calls"]
            .as_array()
            .and_then(|calls| calls.last())
            .map(|call| &call["request"]["messages"])
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("no router request for the second turn"))?;
        let read = request
            .iter()
            .map(message_text)
            .collect::<Vec<_>>()
            .join("\n");
        let places: Vec<Option<usize>> = std::iter::once(&FIRST_TEXT)
            .chain(ADDED.into_iter().flatten())
            .chain([&SECOND_MESSAGE])
            .map(|text| read.find(text))
            .collect();
        anyhow::ensure!(
            places.iter().all(Option::is_some) && places.is_sorted(),
            "the second turn does not read every merge before its message: {read}"
        );
        run.expect_no_duplicate_messages()
    })
    .build()
}

//! INT-079 — the model reads the names of the files a message mentions, and
//! each picture right behind its own note.
//!
//! The files of turn 2 come as the apps send them: every `file` block, then
//! the pictures, here in the other order. Turn 3 mentions one of them again.
//! What the router received is compared whole, past the harness's window and
//! context-manager's assembly, and each request extends the one before it.
//! A compaction then summarises the first two turns: turn 4 sends turn 3 as
//! it was, and still names the files that only the summary has.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;
use crate::scripted_router::without_today;
use crate::types::script::ModelFixtureV1;

const ID: &str = "INT-079";
const FIRST: &str = "I will send two pictures.";
const COMPARE: &str = r#"Make @attachment(id="a_1") look like @attachment(id="a_2")."#;
const AGAIN: &str = r#"Is @attachment(id="a_1") done?"#;
const AGAIN_READ: &str = r#"Is "home page.png" (@attachment(id="a_1")) done?"#;
const LAST: &str = r#"And @attachment(id="a_2")?"#;
const LAST_READ: &str = r#"And login.png (@attachment(id="a_2"))?"#;
const SUMMARY: &str = "The user compares two pictures.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = ModelFixtureV1 {
        context_window: 200_000,
        supports_vision: Some(true),
        ..Model::scripted("fixture-model")
    };
    let file = |id: &str, name: &str| json!({ "type": "file", "attachment_id": id, "name": name, "mime": "image/png", "size": 3 });
    let picture = |id: &str, data: &str| json!({ "type": "image", "mime": "image/png", "data": data, "attachment_id": id });
    let send = |after: usize, content: Value| {
        json!({
            "session_id": "{{session_id}}",
            "message": { "role": "user", "timestamp": 1, "content": content },
            "idempotency_key": format!("{{{{run_id}}}}:integration-079-{after}")
        })
    };
    let request = || {
        Request::new()
            .turn_request_step(0)
            .system_prompt_sha256("{{system_prompt_sha256}}")
            .without_tools()
    };

    Scenario::new(
        ID,
        "attachment-names",
        "A message's file tokens reach the model as the files' names, each picture right behind its own note; a later mention keeps the token beside the name, and every request extends the one before it, and a compaction keeps both.",
        ScenarioDriver::Direct,
        model,
    )
    .send(
        Send::message(FIRST)
            .idempotency_key("{{run_id}}:integration-079")
            .without_functions(),
    )
    .terminal_turns(4)
    // The compaction is a call of its own, with no turn and so no trace.
    .expect_traces(4)
    .probe_after(
        1,
        "harness::send",
        send(
            1,
            json!([
                { "type": "text", "text": COMPARE },
                file("a_1", "home page.png"),
                file("a_2", "login.png"),
                picture("a_2", "QkJC"),
                picture("a_1", "QUFB"),
            ]),
        ),
    )
    .probe_after(2, "harness::send", send(2, json!([{ "type": "text", "text": AGAIN }])))
    .probe_after_matching(
        3,
        "harness::compact",
        json!({ "session_id": "{{session_id}}", "force": true }),
        json!({ "status": "ok" }),
    )
    .probe_after(3, "harness::send", send(3, json!([{ "type": "text", "text": LAST }])))
    .generation(
        Generation::new(1)
            .expect(request().messages_exact([Message::user(FIRST)]))
            .respond(Response::text("go on", 12, 2)),
    )
    .generation(
        Generation::new(2)
            .expect(request().messages_subset([
                Message::user(FIRST),
                json!({ "role": "assistant" }),
                json!({ "role": "user" }),
            ]))
            .respond(Response::text("both read", 20, 2)),
    )
    .generation(
        Generation::new(3)
            .expect(request().messages_subset([
                Message::user(FIRST),
                json!({ "role": "assistant" }),
                json!({ "role": "user" }),
                json!({ "role": "assistant" }),
                Message::user(AGAIN_READ),
            ]))
            .respond(Response::text("done", 30, 1)),
    )
    .generation(
        Generation::new(4)
            .expect(Request::summary())
            .respond(Response::text(SUMMARY, 40, 6)),
    )
    .generation(
        Generation::new(5)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_regex(&format!("(?s).+{SUMMARY}"))
                    .messages_subset([
                        Message::user(AGAIN_READ),
                        json!({ "role": "assistant" }),
                        Message::user(LAST_READ),
                    ])
                    .without_tools(),
            )
            .respond(Response::text("done too", 20, 2)),
    )
    .verify(|run| {
        run.expect_assistant_texts(["go on", "both read", "done", "done too"])?;
        run.expect_no_duplicate_messages()?;
        let requests = run.step_zero_requests();
        let note = |id: &str, name: &str, number: usize| {
            let text = format!(
                "<attachment id=\"{id}\" name=\"{name}\" mime=\"image/png\" size=\"3\">\nThe picture is number {number} of the 2 in this message; read the file with session::read-attachment {{\"session_id\":\"{}\",\"attachment_id\":\"{id}\"}}\n</attachment>",
                run.session_id
            );
            json!({ "type": "text", "text": text })
        };
        let expected = json!([
            { "type": "text", "text": "Make \"home page.png\" look like login.png." },
            note("a_2", "login.png", 1),
            { "type": "image", "mime": "image/png", "data": "QkJC" },
            note("a_1", "home page.png", 2),
            { "type": "image", "mime": "image/png", "data": "QUFB" },
        ]);
        let messages = |request: usize| without_today(&requests[request]["messages"]);
        let sent = &messages(1)[2]["content"];
        anyhow::ensure!(sent == &expected, "the model got {sent:#}");
        run.expect_request_fingerprints()?;
        let (compacted, next) = (messages(2), messages(3));
        anyhow::ensure!(
            next[0] == compacted[4],
            "the compaction changed what it kept: {}",
            next[0]
        );
        // Only the request after the compaction has another prefix.
        let edited = run.append_only_violations();
        anyhow::ensure!(
            edited.iter().all(|(id, _)| requests[3]["request_id"] == id.as_str()),
            "bound prefix edited between requests: {edited:?}"
        );
        Ok(())
    })
    .build()
}

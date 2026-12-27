//! INT-087: a chat goes back to before a message (`harness::go-back`), and
//! forward again to what it left. session-manager keeps both ways, and the model
//! gets only the one the chat is on.

use serde_json::{Value, json};

use super::ScenarioDriver;
use super::dsl::{Generation, Message, Model, Request, Response, Scenario, Send};
use crate::fixtures::ScenarioFixture;

const FIRST: &str = "Name the launch.";
const FIRST_REPLY: &str = "Call it Northwind.";
const LEFT: &str = "Draft the mail in blue.";
const LEFT_REPLY: &str = "Here is the blue mail.";
const EDITED: &str = "Draft the mail in green.";
const EDITED_REPLY: &str = "Here is the green mail.";
const LAST: &str = "Make it shorter.";
const LAST_REPLY: &str = "Here is the short blue mail.";

pub(super) fn scenario() -> ScenarioFixture {
    let model = Model::scripted("fixture-model");
    let step = |number: u64, messages: Vec<Value>, reply: &str| {
        Generation::new(number)
            .expect(
                Request::new()
                    .turn_request_step(0)
                    .system_prompt_sha256("{{system_prompt_sha256}}")
                    .messages_exact(messages)
                    .without_tools(),
            )
            .respond(Response::text(reply, 12, 6))
    };
    let reply = |text: &str| Message::assistant_text(text, &model, 12, 6);
    let first = || vec![Message::user(FIRST), reply(FIRST_REPLY)];
    let say = |text: &str, key: &str| {
        json!({ "session_id": "{{session_id}}", "message": text,
                "idempotency_key": format!("{{{{run_id}}}}-{key}") })
    };

    Scenario::new(
        "INT-087",
        "go-back",
        "A chat goes back to before a message: the next turn's model request holds nothing of what was left. Brought back, that part is whole again, without what was said meanwhile.",
        ScenarioDriver::Direct,
        model.clone(),
    )
    .send(
        Send::message(FIRST)
            .idempotency_key("{{run_id}}-first")
            .without_functions(),
    )
    .generation(step(1, vec![Message::user(FIRST)], FIRST_REPLY))
    .probe_after(1, "harness::send", say(LEFT, "left"))
    .generation(step(
        2,
        [first(), vec![Message::user(LEFT)]].concat(),
        LEFT_REPLY,
    ))
    .probe_after_matching(
        2,
        "harness::go-back",
        json!({ "session_id": "{{session_id}}", "before_entry_id": "e_idem_{{run_id}}-left",
                "idempotency_key": "{{run_id}}-went" }),
        // Its entry is named below, where the chat goes forward again.
        json!({ "messages": 2 }),
    )
    .probe_after(2, "harness::send", say(EDITED, "edited"))
    .generation(step(
        3,
        [first(), vec![Message::user(EDITED)]].concat(),
        EDITED_REPLY,
    ))
    .probe_after_matching(
        3,
        "harness::go-back",
        json!({ "session_id": "{{session_id}}", "marker_id": "e_idem_{{run_id}}-went_back",
                "idempotency_key": "{{run_id}}-brought" }),
        json!({ "messages": 2 }),
    )
    .probe_after(3, "harness::send", say(LAST, "last"))
    .generation(step(
        4,
        [
            first(),
            vec![Message::user(LEFT), reply(LEFT_REPLY), Message::user(LAST)],
        ]
        .concat(),
        LAST_REPLY,
    ))
    .terminal_turns(4)
    // One per message; going back starts no turn.
    .expect_traces(4)
    .verify(|run| {
        run.expect_assistant_texts([FIRST_REPLY, LEFT_REPLY, LAST_REPLY])?;
        run.expect_message_counts(3, 3, 0)?;
        run.expect_no_duplicate_messages()?;
        let line = run.transcript.iter().find(|item| {
            item["custom"]["custom_type"] == "went_back"
                && item["custom"]["data"]["brought_back"] == true
        });
        anyhow::ensure!(line.is_some(), "no line leads to the other way");
        Ok(())
    })
    .build()
}

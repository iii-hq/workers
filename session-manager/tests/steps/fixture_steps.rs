//! Sugar steps that build common fixtures through the production
//! handlers (never by poking the store directly), so every fixture is
//! itself a contract exercise.

use cucumber::gherkin::Step;
use cucumber::{given, when};
use serde_json::json;
use session_manager::store::SessionStore;
use session_manager::types::{AgentMessage, ContentBlock, SessionEntry};

use super::common_steps::docstring_payload;
use crate::common::world::SessionWorld;

async fn must_succeed(world: &mut SessionWorld, what: &str) {
    if let Some(err) = &world.last_error {
        panic!("fixture step `{what}` failed: {err}");
    }
}

#[given("a bare session")]
async fn bare_session(world: &mut SessionWorld) {
    world.call_pure("session::create", json!({})).await;
    must_succeed(world, "a bare session").await;
}

#[given(regex = r#"^a session created with title "([^"]*)"$"#)]
async fn session_with_title(world: &mut SessionWorld, title: String) {
    world
        .call_pure("session::create", json!({ "title": title }))
        .await;
    must_succeed(world, "a session created with title").await;
}

#[given("a session created with:")]
async fn session_created_with(world: &mut SessionWorld, step: &Step) {
    let payload = docstring_payload(world, step);
    world.call_pure("session::create", payload).await;
    must_succeed(world, "a session created with payload").await;
}

#[given(regex = r#"^a user message "([^"]*)" appended to "([^"]+)"$"#)]
#[when(regex = r#"^I append a user message "([^"]*)" to "([^"]+)"$"#)]
async fn append_user_message(world: &mut SessionWorld, text: String, session_id: String) {
    let session_id = world.substitute(&session_id);
    let now = 0; // message timestamps are caller-supplied; 0 keeps fixtures terse
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": text }],
                    "timestamp": now
                }
            }),
        )
        .await;
}

#[given(regex = r#"^an incomplete user entry "([^"]*)" with id "([^"]+)" persisted to "([^"]+)"$"#)]
async fn incomplete_user_entry(
    world: &mut SessionWorld,
    text: String,
    entry_id: String,
    session_id: String,
) {
    let session_id = world.substitute(&session_id);
    world
        .store
        .put_entry(
            &session_id,
            &SessionEntry::Message {
                id: entry_id,
                parent_id: None,
                timestamp: 1_000_000,
                revision: 0,
                origin: None,
                message: Box::new(AgentMessage::User {
                    content: vec![ContentBlock::Text { text }],
                    timestamp: 0,
                }),
            },
        )
        .await
        .expect("persist incomplete entry");
}

#[given(regex = r#"^an empty assistant message appended to "([^"]+)"$"#)]
#[when(regex = r#"^I append an empty assistant message to "([^"]+)"$"#)]
async fn append_assistant_message(world: &mut SessionWorld, session_id: String) {
    let session_id = world.substitute(&session_id);
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "message": {
                    "role": "assistant",
                    "content": [],
                    "stop_reason": "end",
                    "model": "test-model",
                    "provider": "test-provider",
                    "timestamp": 0
                }
            }),
        )
        .await;
}

/// As the harness stores a message an app sent: under its key.
#[given(regex = r#"^a message "([^"]+)" sent by an app appended to "([^"]+)"$"#)]
async fn append_sent_message(world: &mut SessionWorld, text: String, session_id: String) {
    let session_id = world.substitute(&session_id);
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "entry_id": format!("e_idem_{}", text.replace(' ', "-")),
                "message": {
                    "role": "user",
                    "content": [{ "type": "text", "text": text }],
                    "timestamp": 0
                }
            }),
        )
        .await;
    must_succeed(world, "a sent message appended").await;
}

#[given(regex = r#"^an answer of turn "([^"]+)" appended to "([^"]+)"$"#)]
async fn append_answer_of_turn(world: &mut SessionWorld, turn_id: String, session_id: String) {
    let session_id = world.substitute(&session_id);
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "origin": { "turn_id": turn_id },
                "message": {
                    "role": "assistant",
                    "content": [{ "type": "text", "text": "done" }],
                    "stop_reason": "end",
                    "model": "test-model",
                    "provider": "test-provider",
                    "timestamp": 0
                }
            }),
        )
        .await;
    must_succeed(world, "an answer appended").await;
}

#[given(regex = r#"^a "([^"]+)" result of (\d+) characters appended to "([^"]+)"$"#)]
async fn append_function_result(
    world: &mut SessionWorld,
    function_id: String,
    characters: usize,
    session_id: String,
) {
    let session_id = world.substitute(&session_id);
    let text: String = "word ".chars().cycle().take(characters).collect();
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "message": {
                    "role": "function_result",
                    "function_call_id": "call_1",
                    "function_id": function_id,
                    "content": [{ "type": "text", "text": text }],
                    "details": null,
                    "is_error": false,
                    "timestamp": 0
                }
            }),
        )
        .await;
    must_succeed(world, "a result appended").await;
}

#[given(regex = r#"^a custom entry of type "([^"]+)" appended to "([^"]+)"$"#)]
#[when(regex = r#"^I append a custom entry of type "([^"]+)" to "([^"]+)"$"#)]
async fn append_custom_entry(world: &mut SessionWorld, custom_type: String, session_id: String) {
    let session_id = world.substitute(&session_id);
    world
        .call_pure(
            "session::append",
            json!({
                "session_id": session_id,
                "custom": { "custom_type": custom_type, "data": { "marker": custom_type } }
            }),
        )
        .await;
}

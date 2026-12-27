//! The probe action of INT-070 ([`crate::fixtures::ACP_SIDE_CHAT_ACTION`]).

use std::time::Duration;

use anyhow::{Context, ensure};
use serde_json::{Value, json};

use super::completion::wait_until_terminal;
use crate::acp_agent::{HARNESS, answer};
use crate::deadline::Deadline;
use crate::discovery;
use crate::runtime::{RunError, RunErrorKind, RunPhase};
use crate::services::RunServices;

const LISTED_POLL: Duration = Duration::from_millis(100);

pub(super) async fn run(
    services: &RunServices,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    let message = payload["message"].as_str().unwrap_or_default();
    let side_message = payload["side_message"].as_str().unwrap_or_default();
    side_chat(services, message, side_message, deadline)
        .await
        .map_err(|error| {
            RunError::with_source(
                RunPhase::Await,
                RunErrorKind::Contract,
                "a side chat with the ACP agent",
                error,
            )
        })
}

async fn side_chat(
    services: &RunServices,
    message: &str,
    side_message: &str,
    deadline: Deadline,
) -> anyhow::Result<()> {
    let call = async |function: &str, payload: Value| {
        let answer = services
            .client()
            .call_until_deadline(function, payload, deadline)
            .await;
        answer.map_err(|error| anyhow::anyhow!("{function}: {error}"))
    };
    let turn = |suffix: &str| format!("{HARNESS}::harness::{suffix}");
    let functions = ["turn", "fork", "options::set", "options::get"].map(turn);
    let ids = functions.each_ref().map(String::as_str);
    discovery::wait_for_functions(services.client(), &ids, deadline).await?;
    let [_, _, set, get] = ids;
    // The harness hears of them a moment after the engine does.
    deadline
        .poll_until("the agent among the harnesses", LISTED_POLL, || async {
            let listed = call("harness::harnesses::list", json!({})).await?;
            let mut harnesses = listed["harnesses"].as_array().into_iter().flatten();
            Ok(harnesses.any(|row| row["id"] == HARNESS).then_some(()))
        })
        .await?;

    let send = json!({ "harness": HARNESS, "message": message });
    let main = id_of(&call("harness::send", send).await?)?;
    let done = wait_until_terminal(services, &main, deadline).await;
    ended(done)?;
    let before = texts(&call("session::messages", json!({ "session_id": main })).await?);
    let reply = before.last().cloned().unwrap_or_default();
    ensure!(
        reply.starts_with(&answer("default", "")) && reply.contains(message),
        "the agent got something else in the conversation: {before:?}"
    );

    let pick = json!({ "session_id": main, "id": "mode", "value": "auto" });
    call(set, pick).await?;
    let entries = json!({ "session_id": main, "include_custom": true });
    let before = entry_ids(&call("session::messages", entries.clone()).await?);
    let opened = call("harness::side-chat::open", json!({ "session_id": main })).await?;
    let side = id_of(&opened)?;
    ensure!(
        opened["meta"]["harness"] == HARNESS
            && opened["meta"]["metadata"]["side_chat_of"] == main.as_str(),
        "not a side chat in the same agent: {opened}"
    );
    let options = call(get, json!({ "session_id": side })).await?;
    ensure!(
        options["options"][0]["value"] == "auto",
        "the side chat did not take the mode along: {options}"
    );

    let send = json!({ "session_id": side, "message": side_message });
    call("harness::send", send).await?;
    let done = wait_until_terminal(services, &side, deadline).await;
    ended(done)?;
    let after = texts(&call("session::messages", json!({ "session_id": side })).await?);
    let got = after.last().cloned().unwrap_or_default();
    ensure!(
        got.starts_with(&answer("auto", "")),
        "the agent ran the side chat in another mode: {got}"
    );
    // Its own process: all it knows of the conversation is in this prompt. The
    // reply repeats the first message, which has to be there by itself, before it.
    let split = got.split_once(&reply);
    let (first, last) = split.with_context(|| format!("the agent never got {reply:?}: {got}"))?;
    ensure!(
        first.contains(message) && last.contains(side_message),
        "the agent got the messages not at all or out of order: {got}"
    );
    let after = call("session::messages", entries).await?;
    ensure!(
        entry_ids(&after) == before,
        "the side chat wrote into the conversation: {after}"
    );
    Ok(())
}

fn id_of(answer: &Value) -> anyhow::Result<String> {
    let id = answer["session_id"].as_str().map(str::to_string);
    id.with_context(|| format!("no session_id: {answer}"))
}

fn ended(status: Result<Value, String>) -> anyhow::Result<()> {
    let status = status.map_err(anyhow::Error::msg)?;
    ensure!(
        status["status"] == "completed",
        "the turn did not complete: {status}"
    );
    Ok(())
}

/// Every entry of the conversation, notices and records too.
fn entry_ids(messages: &Value) -> Vec<String> {
    let entries = messages["messages"].as_array().into_iter().flatten();
    entries.map(|entry| entry["entry_id"].to_string()).collect()
}

/// What the person and the agent said, in order.
fn texts(messages: &Value) -> Vec<String> {
    let entries = messages["messages"].as_array().into_iter().flatten();
    entries
        .filter(|entry| {
            matches!(
                entry["message"]["role"].as_str(),
                Some("user" | "assistant")
            )
        })
        .map(|entry| crate::evidence_data::message_text(&entry["message"]))
        .collect()
}

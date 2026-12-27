//! The probe action of INT-071 ([`crate::fixtures::FORK_ACTION`]).

use std::time::Duration;

use anyhow::{Context, bail, ensure};
use serde_json::{Value, json};

use super::merge_fork::call;
use crate::client::Client;
use crate::deadline::Deadline;
use crate::runtime::{RunError, RunErrorKind, RunPhase};
use crate::services::RunServices;

const STATUS_POLL: Duration = Duration::from_millis(50);
/// What the person has typed in the original and not sent.
const ITS_OWN_DRAFT: &str = "Still typing here.";

pub(super) async fn run(
    services: &RunServices,
    session_id: &str,
    payload: &Value,
    deadline: Deadline,
) -> Result<(), RunError> {
    fork(services.client(), session_id, payload, deadline)
        .await
        .map_err(|error| {
            let (phase, kind) = (RunPhase::Await, RunErrorKind::Contract);
            RunError::with_source(phase, kind, "a fork that goes on", error)
        })
}

async fn fork(
    client: &Client,
    original: &str,
    payload: &Value,
    deadline: Deadline,
) -> anyhow::Result<()> {
    let call =
        async |function: &str, payload: Value| call(client, function, payload, deadline).await;
    let words = &payload["draft"];
    // The completion can be heard before the turn's record says so.
    completed(client, original, deadline).await?;
    let typed = json!({ "session_id": original, "draft": ITS_OWN_DRAFT });
    call("session::set-draft", typed).await?;
    let all = |id: &str| json!({ "session_id": id, "include_custom": true });
    let before = call("session::messages", all(original)).await?;

    let request = json!({ "session_id": original, "draft": words, "idempotency_key": "one-click" });
    let forked = call("harness::fork", request.clone()).await?;
    let copy = forked["session_id"]
        .as_str()
        .with_context(|| format!("no session_id: {forked}"))?;
    let again = call("harness::fork", request).await?;
    ensure!(
        again["session_id"] == copy,
        "the same key made a second copy: {again}"
    );

    let record = call("session::get", json!({ "session_id": copy })).await?;
    let meta = &record["meta"];
    ensure!(
        meta["forked_from"] == original
            && meta["draft"] == *words
            // The original has no title.
            && meta["title"] == "Fork",
        "not a fork with its words: {record}"
    );
    let copied = call("session::messages", all(copy)).await?;
    ensure!(
        said(&copied) == said(&before),
        "the copy says something else: {copied}"
    );

    let send = json!({ "session_id": copy, "message": payload["message"] });
    call("harness::send", send).await?;
    completed(client, copy, deadline).await?;

    let after = call("session::messages", all(original)).await?;
    ensure!(
        entry_ids(&after) == entry_ids(&before),
        "the original changed: {after}"
    );
    let record = call("session::get", json!({ "session_id": original })).await?;
    ensure!(
        record["meta"]["draft"] == ITS_OWN_DRAFT,
        "the original lost what was typed in it: {record}"
    );
    Ok(())
}

async fn completed(client: &Client, id: &str, deadline: Deadline) -> anyhow::Result<()> {
    loop {
        let status = json!({ "session_id": id });
        let status = call(client, "harness::status", status, deadline).await?;
        match status["status"].as_str() {
            Some("completed") => return Ok(()),
            Some("failed" | "cancelled") => bail!("the turn did not complete: {status}"),
            _ if deadline.is_expired() => bail!("the turn did not end in time: {status}"),
            _ => tokio::time::sleep(STATUS_POLL).await,
        }
    }
}

fn entries(messages: &Value) -> impl Iterator<Item = &Value> {
    messages["messages"].as_array().into_iter().flatten()
}

fn entry_ids(messages: &Value) -> Vec<&Value> {
    entries(messages).map(|entry| &entry["entry_id"]).collect()
}

fn said(messages: &Value) -> Vec<String> {
    entries(messages)
        .filter(|entry| !entry["message"].is_null())
        .map(|entry| crate::evidence_data::message_text(&entry["message"]))
        .collect()
}

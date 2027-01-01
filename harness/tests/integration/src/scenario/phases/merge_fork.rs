use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};

use crate::client::Client;
use crate::deadline::Deadline;

/// Fork `session_id` at its last reply, add to the fork, merge it back, and
/// do so again after the fork went back into what was merged
/// ([`crate::fixtures::MERGE_FORK_ACTION`]).
pub(super) async fn fork_and_merge(
    client: &Client,
    session_id: &str,
    payload: &Value,
    deadline: Deadline,
) -> anyhow::Result<Value> {
    // The completion can be heard before the turn's record says so, and a
    // merge into a working chat is refused.
    loop {
        let status = json!({ "session_id": session_id });
        let status = call(client, "harness::status", status, deadline).await?;
        match status["status"].as_str() {
            Some("completed") => break,
            Some("failed" | "cancelled") => bail!("the source's turn did not complete: {status}"),
            _ => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
    let page = json!({ "session_id": session_id });
    let page = call(client, "session::messages", page, deadline).await?;
    let reply = page["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rfind(|item| item["message"]["role"] == "assistant")
        .and_then(|item| item["entry_id"].as_str())
        .with_context(|| format!("the source has no reply: {page}"))?;
    let forked = json!({ "session_id": session_id, "entry_id": reply });
    let forked = call(client, "session::fork", forked, deadline).await?;
    let fork = forked["session_id"]
        .as_str()
        .with_context(|| format!("session::fork answered no session_id: {forked}"))?;

    let mut merges = Vec::new();
    let mut written = Vec::new();
    for texts in payload["added"].as_array().into_iter().flatten() {
        for text in texts.as_array().into_iter().flatten() {
            written.push(write(client, fork, text, deadline).await?);
        }
        merges.push(merge(client, fork, deadline).await);
    }
    merges.push(merge(client, fork, deadline).await);

    let [.., before_last, _] = written.as_slice() else {
        bail!("the fork needs two messages to go back by one: {payload}");
    };
    let back = json!({ "session_id": fork, "entry_id": before_last });
    call(client, "session::set-active-leaf", back, deadline).await?;
    write(client, fork, &payload["instead"], deadline).await?;
    merges.push(merge(client, fork, deadline).await);
    Ok(Value::Array(merges))
}

/// Write `text` into `fork` as a person's message, and say which entry it is.
async fn write(
    client: &Client,
    fork: &str,
    text: &Value,
    deadline: Deadline,
) -> anyhow::Result<Value> {
    // Its time is older than the fork: what is new is known by the point
    // the fork was cut at, not by the clock.
    let message = json!({
        "role": "user",
        "content": [{ "type": "text", "text": text }],
        "timestamp": 1
    });
    let append = json!({ "session_id": fork, "message": message });
    let mut appended = call(client, "session::append", append, deadline).await?;
    Ok(appended["entry_id"].take())
}

async fn merge(client: &Client, fork: &str, deadline: Deadline) -> Value {
    let fork = json!({ "session_id": fork });
    match client
        .call_until_deadline("harness::merge-fork", fork, deadline)
        .await
    {
        Ok(answer) => answer,
        Err(error) => json!({ "refused": reason(&error).unwrap_or(error) }),
    }
}

/// The `reason` of the refusal inside an engine error's text.
fn reason(error: &str) -> Option<String> {
    let refusal = error.get(error.find('{')?..=error.rfind('}')?)?;
    let refusal: Value = serde_json::from_str(refusal).ok()?;
    refusal["reason"].as_str().map(str::to_string)
}

pub(super) async fn call(
    client: &Client,
    function: &str,
    payload: Value,
    deadline: Deadline,
) -> anyhow::Result<Value> {
    client
        .call_until_deadline(function, payload, deadline)
        .await
        .map_err(|error| anyhow!("{function}: {error}"))
}

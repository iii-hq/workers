//! A conversation's title, written once from the person's first message.
//!
//! Once a send is accepted, in the background, `writing::title` names the
//! conversation, whichever harness runs it. The `writing` worker picks a small
//! model and knows the person's rules for titles; the conversation's own model
//! is never asked.
//!
//! Only an empty title or a client's provisional one (`title_by: "client"`)
//! is replaced, and the new one is marked `title_by: "harness"`. After that
//! the title stays until a person renames the conversation. When nothing can
//! write now (no model, or no `writing` worker), the provisional title stays
//! and the next message tries again. Imported and automated conversations,
//! sub-agents and side chats are not named.
//!
//! Known window: the title is read again right before it is written, but
//! `session::patch-meta` takes no precondition, so a rename between that read
//! and the write (one RPC) is overwritten.

use serde_json::{Value, json};

use crate::clients::session::{LoadedEntry, MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::text::one_line;
use crate::types::content::ContentBlock;
use crate::types::event::Usage;
use crate::types::message::AgentMessage;

/// `title_by` of a title the harness wrote.
pub const TITLE_BY: &str = "harness";
/// `title_by` of a client's provisional title, which the harness may replace.
pub const CLIENT: &str = "client";
/// `title_by` of a name another harness's agent gave (`harness::agent-named`).
pub const AGENT: &str = "agent";
/// The longest title the harness or an agent gives a conversation.
pub const MAX_TITLE_CHARS: usize = 60;
/// Metadata key: the provisional title a failed job left in place. When the
/// conversation has another one by the next message, a person typed it in an
/// older client, which doesn't mark a rename.
const LEFT: &str = "title_left";
const WRITE_ID: &str = "writing::title";
/// `writing` answers within 100 seconds.
const WRITE_TIMEOUT_MS: u64 = 120_000;

/// How the job ended: for logs and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written(String),
    Skipped(&'static str),
    Failed(String),
}

/// Whether the conversation still wants a title: nobody named it, or only a
/// client did, provisionally.
pub fn wants_title(summary: &SessionSummary) -> bool {
    let title_by = summary.meta_str("title_by");
    // An attached conversation is external too, but its client asks for a
    // title with the mark.
    let external = has(summary, "external_source") && title_by != Some(CLIENT);
    may_name(summary)
        && !external
        && match title_by {
            Some(_) => is_provisional(summary),
            None => !has(summary, "title_by") && summary.title.trim().is_empty(),
        }
}

/// Whether a client's opening words are still the title.
pub fn is_provisional(summary: &SessionSummary) -> bool {
    summary.meta_str("title_by") == Some(CLIENT)
        && summary
            .meta_str(LEFT)
            .is_none_or(|left| left == summary.title)
}

/// Whether the title just written still goes in. A name the agent gave
/// meanwhile gives way: the person's rules for titles are in this one.
fn may_replace(summary: &SessionSummary) -> bool {
    wants_title(summary) || (may_name(summary) && summary.meta_str("title_by") == Some(AGENT))
}

fn may_name(summary: &SessionSummary) -> bool {
    let renamed = summary
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.get("title_manual"))
        .and_then(Value::as_bool)
        == Some(true);
    !renamed
        && summary.meta_str(crate::side_chat::SIDE_CHAT_OF).is_none()
        && summary.meta_str("parent_session_id").is_none()
        && summary.kind.as_deref() != Some("automation")
}

fn has(summary: &SessionSummary, key: &str) -> bool {
    summary
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.contains_key(key))
}

/// The first message with text a person wrote. One another session sent
/// (held-messages §2) never names a conversation, nor does `/compact`, which
/// another harness gets as a message.
pub fn first_message(entries: &[LoadedEntry]) -> Option<String> {
    entries.iter().find_map(|entry| {
        let Some(AgentMessage::User(user)) = &entry.message else {
            return None;
        };
        let peer = entry
            .origin
            .as_ref()
            .is_some_and(|origin| origin.get("peer_message").is_some());
        let text = ContentBlock::join_text(&user.content).trim().to_string();
        let says_something = !text.is_empty() && crate::compaction::parse(&text).is_none();
        (!peer && says_something).then_some(text)
    })
}

/// After an accepted send: name the conversation in the background when it
/// still wants a title. One job per conversation at a time.
pub fn after_send(deps: &Deps, session_id: &str) {
    if deps.titling.contains(session_id) {
        return;
    }
    let running = deps.titling.enter(session_id);
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        let _running = running;
        if let Outcome::Failed(error) = run(&deps, &session_id).await {
            tracing::warn!(session_id, %error, "no title for the conversation yet");
        }
    });
}

/// The whole job, awaited.
pub async fn run(deps: &Deps, session_id: &str) -> Outcome {
    let session = deps.session().await;
    let summary = match session.summary(session_id).await {
        Ok(Some(summary)) => summary,
        Ok(None) => return Outcome::Skipped("no session"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if !wants_title(&summary) {
        return Outcome::Skipped("named");
    }
    let first = match session.first_user_messages(session_id).await {
        Ok(entries) => first_message(&entries),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let Some(first) = first else {
        return Outcome::Skipped("no message to name it after");
    };
    let answer = match write(deps, session_id, &first).await {
        Ok(answer) => answer,
        Err(error) => {
            if !summary.title.is_empty() {
                let left = MetaPatch::set(LEFT, json!(summary.title)).quiet();
                if let Err(error) = session.patch_meta(session_id, &left).await {
                    tracing::debug!(session_id, %error, "could not note the provisional title");
                }
            }
            return Outcome::Failed(error);
        }
    };
    let now = session.summary(session_id).await;
    let title = match (now, answer) {
        // An older client doesn't mark the name a person types.
        (Ok(Some(now)), _)
            if now.title != summary.title
                && !summary.title.trim().is_empty()
                && now.meta_str("title_by") != Some(AGENT) =>
        {
            return Outcome::Skipped("named meanwhile");
        }
        (Ok(Some(now)), Some(title)) if may_replace(&now) => title,
        // A model answered without a title, twice: the opening words are the
        // title from now on.
        (Ok(Some(now)), None) if wants_title(&now) => match now.title.trim() {
            "" => one_line(&first, MAX_TITLE_CHARS),
            title => title.to_string(),
        },
        (Ok(_), _) => return Outcome::Skipped("named meanwhile"),
        (Err(error), _) => return Outcome::Failed(error.to_string()),
    };
    let mut patch = MetaPatch {
        title: Some(title.clone()),
        unset: vec![LEFT.into()],
        ..MetaPatch::default()
    }
    .quiet();
    patch.set.insert("title_by".into(), json!(TITLE_BY));
    match session.patch_meta(session_id, &patch).await {
        Ok(_) => Outcome::Written(title),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

/// `writing::title`. `None` when a model answered without a usable title:
/// asking again won't help. An error is worth another try later.
async fn write(deps: &Deps, session_id: &str, text: &str) -> Result<Option<String>, String> {
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: WRITE_ID.into(),
            payload: json!({ "kind": "chat", "text": text }),
            action: None,
            timeout_ms: Some(WRITE_TIMEOUT_MS),
        })
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(iii_sdk::errors::Error::Remote { code, .. }) if code == "writing/bad_answer" => {
            return Ok(None);
        }
        Err(error) => return Err(format!("{WRITE_ID}: {error}")),
    };
    if let (Some(model), Ok(usage)) = (
        answer["model"].as_str(),
        serde_json::from_value::<Usage>(answer["usage"].clone()),
    ) {
        crate::usage_daily::record_title(deps, session_id, model, &usage).await;
    }
    let title = one_line(
        answer["title"].as_str().unwrap_or_default(),
        MAX_TITLE_CHARS,
    );
    Ok((!title.is_empty()).then_some(title))
}

#[cfg(test)]
mod tests;

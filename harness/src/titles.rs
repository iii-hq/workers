//! A conversation's title after its first turn (chat-ux W3.3).
//!
//! When a root conversation's first turn completes, the harness names it
//! once: one `router::complete` on the session's model reads the first user
//! message and the final reply and answers `{title, description}`. The title
//! is written with `title_by: "harness"`; a title the person typed
//! (`title_manual`), the agent's own (`title_by: "agent"`) or an earlier
//! harness one is never replaced, and a client's provisional title
//! (`title_by: "client"`) is replaced this once. The description is written
//! too when agents keep descriptions (`descriptions.agent_writes`) and the
//! conversation has none. The call's cost goes into the conversation's daily
//! usage row (`harness::metrics::usage`). Best effort: a failure is logged and
//! leaves the title as it was.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::{LoadedEntry, MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::description::{MAX_TITLE_CHARS, one_line};
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;

/// `title_by` of a title the harness wrote.
pub const TITLE_BY: &str = "harness";
/// `title_by` of a client's provisional title, which the harness may replace.
pub const CLIENT: &str = "client";
const COMPLETE_ID: &str = "router::complete";
const COMPLETE_TIMEOUT_MS: u64 = 120_000;
const MAX_OUTPUT_TOKENS: u64 = 300;
/// The first message and the reply are each cut to this many characters.
pub const CUT_CHARS: usize = 4_000;
/// The longest description the harness writes.
pub const MAX_DESCRIPTION_CHARS: usize = 200;

pub const SYSTEM_PROMPT: &str = "Write a conversation title and description for a conversation \
     between a person and an AI agent. Read the person's first message and the agent's reply, then \
     answer with one JSON object and nothing else: \
     {\"title\": \"...\", \"description\": \"...\"}. The title names the task in at most 60 characters, \
     in sentence case, without quotes or a trailing period, and is not a copy of the first message. The \
     description says in one line of at most 200 characters what the conversation is about. Write both \
     in the language of the person's first message.";

/// The title and description the model answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub title: String,
    pub description: Option<String>,
}

/// The first exchange of a conversation: the person's first message and the
/// agent's final reply, each cut to [`CUT_CHARS`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub first_message: String,
    pub reply: String,
}

/// Why no title was written: for logs and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Written(Named),
    Skipped(&'static str),
    Failed(String),
}

fn is_root(record: &TurnRecord) -> bool {
    record.depth == 0 && record.parent.is_none() && record.display_parent_session_id.is_none()
}

/// Whether the turn could name its conversation, from the record alone: a
/// root conversation's text turn.
pub fn turn_qualifies(record: &TurnRecord) -> bool {
    is_root(record) && !record.options.output.is_json()
}

/// Whether the conversation as stored still wants a title: nobody named it,
/// or only a client did, provisionally. Side chats and sub-agent
/// conversations never get one.
pub fn wants_title(summary: &SessionSummary) -> bool {
    let empty = Map::new();
    let metadata = summary.metadata.as_ref().unwrap_or(&empty);
    let is_side_chat = summary.meta_str(crate::side_chat::SIDE_CHAT_OF).is_some();
    let is_child = summary.meta_str("parent_session_id").is_some();
    if is_side_chat || is_child {
        return false;
    }
    if metadata.get("title_manual").and_then(Value::as_bool) == Some(true) {
        return false;
    }
    match metadata.get("title_by") {
        Some(by) => by.as_str() == Some(CLIENT),
        None => summary.title.trim().is_empty(),
    }
}

fn cut(text: &str) -> String {
    let trimmed = text.trim();
    match trimmed.char_indices().nth(CUT_CHARS) {
        Some((index, _)) => trimmed[..index].to_string(),
        None => trimmed.to_string(),
    }
}

/// The conversation's first exchange when `turn_id` is its first turn: no
/// assistant message of another turn is on the path. `None` otherwise, or
/// when the first message has no text.
pub fn first_exchange(entries: &[LoadedEntry], turn_id: &str) -> Option<Exchange> {
    let own = format!("e_{turn_id}_");
    let mut first_message: Option<String> = None;
    let mut reply = String::new();
    for entry in entries {
        match &entry.message {
            Some(AgentMessage::User(user)) if first_message.is_none() => {
                first_message = Some(ContentBlock::join_text(&user.content));
            }
            Some(AgentMessage::Assistant(assistant)) => {
                if !entry.entry_id.starts_with(&own) {
                    return None;
                }
                let text = ContentBlock::join_text(&assistant.content);
                if !text.trim().is_empty() {
                    reply = text;
                }
            }
            _ => {}
        }
    }
    let first_message = cut(&first_message?);
    if first_message.is_empty() {
        return None;
    }
    Some(Exchange {
        first_message,
        reply: cut(&reply),
    })
}

/// The `router::complete` request: the session's model and provider, its
/// Claude Code account when it has one, no reasoning knobs.
pub fn request(record: &TurnRecord, exchange: &Exchange) -> Value {
    let mut provider_options = None;
    if let Some(account) = crate::accounts::account_option(record.options.provider_options.as_ref())
    {
        crate::accounts::set_account_option(&mut provider_options, account);
    }
    let text = format!(
        "First message:\n<<<\n{}\n>>>\n\nFinal reply:\n<<<\n{}\n>>>",
        exchange.first_message, exchange.reply
    );
    let mut request = json!({
        "model": record.options.model,
        "session_id": record.session_id,
        "system_prompt": SYSTEM_PROMPT,
        "messages": [{
            "role": "user",
            "content": [{ "type": "text", "text": text }],
            "timestamp": AgentMessage::now_ms(),
        }],
        "max_output_tokens": MAX_OUTPUT_TOKENS,
    });
    if let Some(provider) = &record.options.provider {
        request["provider"] = json!(provider);
    }
    if let Some(options) = provider_options {
        request["provider_options"] = json!(options);
    }
    request
}

/// Read the model's answer: the first JSON object in its text, with a
/// non-empty title. Quotes and a trailing period are dropped.
pub fn parse(text: &str) -> Option<Named> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let value: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    let clean = |raw: &str, max: usize| {
        let line = one_line(raw, usize::MAX);
        let line = line
            .trim_matches(|c: char| c == '"' || c == '\u{201c}' || c == '\u{201d}')
            .trim_end_matches('.')
            .trim();
        one_line(line, max)
    };
    let title = clean(value.get("title")?.as_str()?, MAX_TITLE_CHARS);
    if title.is_empty() {
        return None;
    }
    let description = value
        .get("description")
        .and_then(Value::as_str)
        .map(|raw| one_line(raw, MAX_DESCRIPTION_CHARS))
        .filter(|description| !description.is_empty());
    Some(Named { title, description })
}

/// The `session::patch-meta` write: the title, and the description when
/// agents keep them and the conversation has none.
pub fn patch(
    named: &Named,
    summary: &SessionSummary,
    agent_writes: bool,
    now_ms: i64,
) -> MetaPatch {
    let mut patch = MetaPatch {
        title: Some(named.title.clone()),
        ..MetaPatch::default()
    };
    patch.set.insert("title_by".into(), json!(TITLE_BY));
    let description_manual = summary
        .metadata
        .as_ref()
        .and_then(|m| m.get("description_manual"))
        .and_then(Value::as_bool)
        == Some(true);
    if let Some(description) = named
        .description
        .as_ref()
        .filter(|_| agent_writes && !description_manual && summary.description.trim().is_empty())
    {
        patch.description = Some(description.clone());
        patch.set.insert("description_by".into(), json!("agent"));
        patch.set.insert("description_at_ms".into(), json!(now_ms));
    }
    patch
}

/// After a completed turn: name the conversation in the background when this
/// was its first turn and nobody named it.
pub fn after_turn(deps: &Deps, record: &TurnRecord) {
    if !turn_qualifies(record) {
        return;
    }
    let deps = deps.clone();
    let record = record.clone();
    tokio::spawn(async move {
        match run(&deps, &record).await {
            Outcome::Failed(error) => {
                tracing::warn!(session_id = %record.session_id, %error, "could not title the conversation");
            }
            Outcome::Skipped(_) | Outcome::Written(_) => {}
        }
    });
}

/// The whole job, awaited.
pub async fn run(deps: &Deps, record: &TurnRecord) -> Outcome {
    if !turn_qualifies(record) {
        return Outcome::Skipped("not a root text turn");
    }
    let session = deps.session().await;
    let summary = match session.summary(&record.session_id).await {
        Ok(Some(summary)) => summary,
        Ok(None) => return Outcome::Skipped("no session"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if !wants_title(&summary) {
        return Outcome::Skipped("named");
    }
    let entries = match session.messages(&record.session_id, false).await {
        Ok(entries) => entries,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let Some(exchange) = first_exchange(&entries, &record.turn_id) else {
        return Outcome::Skipped("not the first turn");
    };
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: COMPLETE_ID.into(),
            payload: request(record, &exchange),
            action: None,
            timeout_ms: Some(COMPLETE_TIMEOUT_MS),
        })
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => return Outcome::Failed(format!("{COMPLETE_ID}: {error}")),
    };
    let message = serde_json::from_value::<AssistantMessage>(answer["message"].clone()).ok();
    if let Some(mut message) = message.clone() {
        if message.usage.is_none() {
            message.usage = serde_json::from_value(answer["usage"].clone()).ok();
        }
        crate::usage_daily::record_generation(deps, record, &message, true).await;
    }
    let Some(message) = message else {
        return Outcome::Failed(format!("{COMPLETE_ID} answered no message"));
    };
    if message.stop_reason == StopReason::Error {
        return Outcome::Failed(
            message
                .error_message
                .unwrap_or_else(|| format!("{COMPLETE_ID} failed")),
        );
    }
    let Some(named) = parse(&ContentBlock::join_text(&message.content)) else {
        return Outcome::Failed("the answer held no title".into());
    };
    // The person may have renamed it while the model answered.
    let summary = match session.summary(&record.session_id).await {
        Ok(Some(summary)) if wants_title(&summary) => summary,
        Ok(_) => return Outcome::Skipped("named meanwhile"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let agent_writes = deps.cfg().await.descriptions.agent_writes;
    let patch = patch(&named, &summary, agent_writes, AgentMessage::now_ms());
    match session.patch_meta(&record.session_id, &patch).await {
        Ok(_) => Outcome::Written(named),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests;

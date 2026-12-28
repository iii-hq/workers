//! A conversation's title after its first completed turn (chat-ux W3.3).
//!
//! When a root conversation's first turn completes, the harness names it once:
//! one `router::complete` on the session's model reads the first user message
//! and the final reply and answers `{title}`. A turn that was stopped or failed
//! names nothing, and the next one that completes does. The title is written with
//! `title_by: "harness"`; a title the person typed (`title_manual`), the
//! agent's own (`title_by: "agent"`) or an earlier harness one is never
//! replaced, and a client's provisional title (`title_by: "client"`) is
//! replaced this once. The call's cost goes into the conversation's daily
//! usage row (`harness::metrics::usage`; a call that reports no usage adds
//! none). Best effort: an answer without a title is logged (its stop reason
//! and length, never its text: it can echo what the person pasted) and asked
//! once more; a failure after that leaves the title as it was. Conversations
//! that did not start with a person are not named: those with an
//! `external_source` (imported, or from a channel) and `kind: "automation"`
//! sessions.
//!
//! Known window: the harness re-reads the conversation after the model
//! answers and writes only when it still wants a title, but
//! `session::patch-meta` takes no precondition, so a rename that lands
//! between that re-read and the write (one RPC) is overwritten by the
//! harness's title, while `title_manual` stays set.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::{LoadedEntry, MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::text::one_line;
use crate::types::attachment_names::words;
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
/// One call, and one more when it brings no title.
const ATTEMPTS: usize = 2;
/// The first message and the reply are each cut to this many characters.
pub const CUT_CHARS: usize = 4_000;
/// The longest title the harness or an agent gives a conversation.
pub const MAX_TITLE_CHARS: usize = 60;

pub const SYSTEM_PROMPT: &str = "Write a title for a conversation between a person and an AI agent. \
     Read the person's first message and the agent's reply, then answer with one JSON object and \
     nothing else: {\"title\": \"...\"}. The title names the task in at most 60 characters, in \
     sentence case, without quotes or a trailing period, and is not a copy of the first message. \
     Write it in the language of the person's first message.";

/// The title the model answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub title: String,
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
    // Not started by a person: imported or channel conversations, and
    // automations.
    let external = metadata.contains_key("external_source");
    let automation = summary.kind.as_deref() == Some("automation");
    if is_side_chat || is_child || external || automation {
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

/// A message another agent session sent, delivered into this conversation
/// (held-messages §2): never what the conversation is named after.
fn is_peer(entry: &LoadedEntry) -> bool {
    entry
        .origin
        .as_ref()
        .is_some_and(|origin| origin.get("peer_message").is_some())
}

/// The turn an assistant entry belongs to (`ids::assistant_entry_id`). Any
/// other id stands for a turn of its own.
fn turn_of(entry_id: &str) -> &str {
    entry_id
        .strip_prefix("e_")
        .and_then(|id| id.strip_suffix("_assistant"))
        .and_then(|id| id.rsplit_once('_'))
        .map_or(entry_id, |(turn, _step)| turn)
}

/// Whether the entry is the notice that `turn` was stopped or failed: that can
/// happen after a whole reply too.
fn ended_early(entry_id: &str, turn: &str) -> bool {
    entry_id
        .strip_prefix("e_")
        .and_then(|id| id.strip_prefix(turn))
        .is_some_and(|rest| rest == "_stopped" || rest == "_error")
}

/// The conversation's first exchange when `turn_id` is its first completed
/// turn: no turn before it completed. One that was stopped or failed ends in a
/// call, an unfinished reply or a notice, and does not count. `None`
/// otherwise, or when the first message has no text. `entries` hold the custom
/// ones too.
pub fn first_exchange(entries: &[LoadedEntry], turn_id: &str) -> Option<Exchange> {
    let own = format!("e_{turn_id}_");
    let mut first_message: Option<String> = None;
    let mut reply = String::new();
    // The newest turn before this one, and whether it completed as far as read.
    let mut before: Option<(&str, bool)> = None;
    let mut started = false;
    for entry in entries {
        if let Some((turn, completed)) = before.as_mut()
            && ended_early(&entry.entry_id, turn)
        {
            *completed = false;
        }
        match &entry.message {
            Some(AgentMessage::User(user)) if first_message.is_none() && !is_peer(entry) => {
                first_message = Some(words(&user.content));
            }
            Some(AgentMessage::Assistant(assistant)) if entry.entry_id.starts_with(&own) => {
                started = true;
                let text = ContentBlock::join_text(&assistant.content);
                if !text.trim().is_empty() {
                    reply = text;
                }
            }
            // The next turn may have begun before this job reads.
            Some(AgentMessage::Assistant(_)) if started => break,
            Some(AgentMessage::Assistant(assistant)) => {
                let turn = turn_of(&entry.entry_id);
                if before.is_some_and(|(other, completed)| completed && other != turn) {
                    return None;
                }
                let closed = !assistant.streaming
                    && matches!(assistant.stop_reason, StopReason::End | StopReason::Length);
                before = Some((turn, closed));
            }
            _ => {}
        }
    }
    if before.is_some_and(|(_, completed)| completed) {
        return None;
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
/// non-empty title. Quotes and a trailing period are dropped; any other key is
/// ignored.
pub fn parse(text: &str) -> Option<Named> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    let value: Value = serde_json::from_str(text.get(start..=end)?).ok()?;
    let line = one_line(value.get("title")?.as_str()?, usize::MAX);
    let line = line
        .trim_matches(|c: char| c == '"' || c == '\u{201c}' || c == '\u{201d}')
        .trim_end_matches('.')
        .trim();
    let title = one_line(line, MAX_TITLE_CHARS);
    (!title.is_empty()).then_some(Named { title })
}

/// The `session::patch-meta` write.
fn patch(named: &Named) -> MetaPatch {
    let mut patch = MetaPatch {
        title: Some(named.title.clone()),
        ..MetaPatch::default()
    };
    patch.set.insert("title_by".into(), json!(TITLE_BY));
    patch
}

/// After a completed turn: name the conversation in the background when this
/// was its first completed turn and nobody named it.
pub fn after_turn(deps: &Deps, record: &TurnRecord) {
    if !turn_qualifies(record) {
        return;
    }
    let deps = deps.clone();
    let record = record.clone();
    tokio::spawn(async move {
        if let Outcome::Failed(error) = run(&deps, &record).await {
            tracing::warn!(session_id = %record.session_id, %error, "could not title the conversation");
        }
    });
}

/// Ask the session's model for a title: [`ATTEMPTS`] calls at most, the next
/// one only when an answer held no title. Each call's cost goes into the daily
/// usage row.
async fn ask(deps: &Deps, record: &TurnRecord, exchange: &Exchange) -> Result<Named, String> {
    let mut error = String::new();
    for attempt in 1..=ATTEMPTS {
        match ask_once(deps, record, exchange).await {
            Ok(named) => return Ok(named),
            Err(failed) => {
                if attempt < ATTEMPTS {
                    tracing::warn!(session_id = %record.session_id, attempt, error = %failed, "no title in the answer; asking again");
                }
                error = failed;
            }
        }
    }
    Err(error)
}

async fn ask_once(deps: &Deps, record: &TurnRecord, exchange: &Exchange) -> Result<Named, String> {
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: COMPLETE_ID.into(),
            payload: request(record, exchange),
            action: None,
            timeout_ms: Some(COMPLETE_TIMEOUT_MS),
        })
        .await
        .map_err(|error| format!("{COMPLETE_ID}: {error}"))?;
    let message = serde_json::from_value::<AssistantMessage>(answer["message"].clone()).ok();
    if let Some(mut message) = message.clone() {
        if message.usage.is_none() {
            message.usage = serde_json::from_value(answer["usage"].clone()).ok();
        }
        // A call that reports no usage adds no row; a failed one counts only
        // what it reports.
        if message.usage.is_some() {
            let ok = message.stop_reason != StopReason::Error;
            crate::usage_daily::record_generation(deps, record, &message, ok).await;
        }
    }
    let Some(message) = message else {
        return Err(format!("{COMPLETE_ID} answered no message"));
    };
    if message.stop_reason == StopReason::Error {
        return Err(message
            .error_message
            .unwrap_or_else(|| format!("{COMPLETE_ID} failed")));
    }
    let text = ContentBlock::join_text(&message.content);
    // Never the text: it can echo what the person pasted (a key, a token).
    parse(&text).ok_or_else(|| {
        format!(
            "the answer held no title (stop_reason {:?}, {} characters)",
            message.stop_reason,
            text.chars().count(),
        )
    })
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
    let entries = match session.messages(&record.session_id, true).await {
        Ok(entries) => entries,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let Some(exchange) = first_exchange(&entries, &record.turn_id) else {
        return Outcome::Skipped("not the first completed turn");
    };
    let named = match ask(deps, record, &exchange).await {
        Ok(named) => named,
        Err(error) => return Outcome::Failed(error),
    };
    // The person may have renamed it while the model answered. A rename
    // between this read and the write is not seen (the module's known
    // window).
    match session.summary(&record.session_id).await {
        Ok(Some(summary)) if wants_title(&summary) => {}
        Ok(_) => return Outcome::Skipped("named meanwhile"),
        Err(error) => return Outcome::Failed(error.to_string()),
    }
    match session.patch_meta(&record.session_id, &patch(&named)).await {
        Ok(_) => Outcome::Written(named),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests;

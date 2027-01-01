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
//! harness's title, while `title_manual` stays set. The description refresh
//! has the same window.
//!
//! A description the harness wrote from the first turn goes stale in a
//! conversation whose subagents report later (chat-ux W3.7). So once, at the
//! end of the first turn that ends with every subagent finished, the harness
//! writes it again from the first message and that turn's reply, unless
//! someone changed it since (the person, or the agent with
//! `harness::set-description`).
//!
//! A chat in a git worktree of its own works on a branch nobody has named yet
//! (`chat-1a2b3c4d`). Once the chat has a title, from whoever, the `ide` worker is
//! asked to call the branch after it (`shell::worktree::name`), once for each
//! folder the chat works in, whichever harness runs it. That worker knows which
//! branch may be renamed; most chats have none.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::chat_folders::{absent, call};
use crate::clients::session::{LoadedEntry, MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::description::{MAX_TITLE_CHARS, one_line};
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;

/// `title_by` of a title the harness wrote.
pub const TITLE_BY: &str = "harness";
/// `title_by` of a client's provisional title, which the harness may replace.
pub const CLIENT: &str = "client";
const NAME_BRANCH_FN: &str = "shell::worktree::name";
const NAME_BRANCH_TIMEOUT_MS: u64 = 60_000;
/// Metadata key: the folder whose branch the `ide` worker was asked about last.
const BRANCH_NAMED: &str = "branch_named";
const COMPLETE_ID: &str = "router::complete";
const COMPLETE_TIMEOUT_MS: u64 = 120_000;
const MAX_OUTPUT_TOKENS: u64 = 300;
/// One call, and one more when it brings no title.
const ATTEMPTS: usize = 2;
/// Metadata key: `description_at_ms` of the description the title job wrote.
/// While the two are equal nobody changed that description since, and the
/// refresh may replace it, once.
pub const HARNESS_DESCRIPTION_AT_MS: &str = "harness_description_at_ms";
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

/// The conversation's first exchange when `turn_id` is its first turn: no
/// assistant message of another turn is on the path. `None` otherwise, or
/// when the first message has no text.
pub fn first_exchange(entries: &[LoadedEntry], turn_id: &str) -> Option<Exchange> {
    let own = format!("e_{turn_id}_");
    let mut first_message: Option<String> = None;
    let mut reply = String::new();
    for entry in entries {
        match &entry.message {
            Some(AgentMessage::User(user)) if first_message.is_none() && !is_peer(entry) => {
                first_message = Some(words(&user.content));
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
        patch
            .set
            .insert(HARNESS_DESCRIPTION_AT_MS.into(), json!(now_ms));
    }
    patch
}

/// After a completed turn: name the conversation in the background when this
/// was its first turn and nobody named it; else, when the turn is `terminal`
/// (no subagent report still due), refresh the description the harness wrote.
/// A turn with JSON output does neither, and its chat's branch is named all the same.
pub fn after_turn(deps: &Deps, record: &TurnRecord, terminal: bool) {
    if !is_root(record) {
        return;
    }
    let deps = deps.clone();
    let record = record.clone();
    tokio::spawn(async move {
        match run(&deps, &record).await {
            Outcome::Failed(error) => {
                tracing::warn!(session_id = %record.session_id, %error, "could not title the conversation");
            }
            Outcome::Skipped(_) if terminal => {
                if let Outcome::Failed(error) = refresh(&deps, &record).await {
                    tracing::warn!(session_id = %record.session_id, %error, "could not refresh the conversation's description");
                }
            }
            Outcome::Skipped(_) | Outcome::Written(_) => {}
        }
        name_branch(&deps, &record.session_id).await;
    });
}

/// After a completed turn in another harness: its agent or its worker titles the
/// conversation, and only the branch is left to name.
pub(crate) async fn after_foreign_turn(deps: &Deps, session_id: &str) {
    let known = deps.functions().await;
    if known.generation == 0 || crate::discovery::known_absent(&known, NAME_BRANCH_FN) {
        return;
    }
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move { name_branch(&deps, &session_id).await });
}

/// Best effort: a branch that keeps its first name works just as well.
async fn name_branch(deps: &Deps, session_id: &str) {
    if deps.function_known_absent(NAME_BRANCH_FN).await {
        return;
    }
    let session = deps.session().await;
    let Ok(Some(summary)) = session.summary(session_id).await else {
        return;
    };
    let known = |key: &str| summary.metadata.as_ref().and_then(|m| m.get(key));
    let title = summary.title.trim();
    // A provisional one is only the beginning of the first message.
    let for_now = known("title_by").and_then(Value::as_str) == Some(CLIENT)
        && known("title_manual") != Some(&json!(true));
    // A sub-agent and a side chat work in their chat's folder, or in a worktree
    // named for them.
    let own = crate::functions::projects::is_root(&summary);
    let folder = crate::functions::projects::session_root(&summary);
    let Some(folder) = folder.filter(|_| own && !title.is_empty() && !for_now) else {
        return;
    };
    if known(BRANCH_NAMED).and_then(Value::as_str) == Some(folder) {
        return;
    }
    let request = json!({ "path": folder, "title": title });
    match call(deps, NAME_BRANCH_FN, request, NAME_BRANCH_TIMEOUT_MS).await {
        Ok(answer) if answer["renamed"] == json!(true) => {
            let branch = answer["branch"].as_str().unwrap_or_default();
            tracing::info!(%session_id, %branch, "the chat's branch has its title now");
        }
        Ok(_) => {}
        // In no worktree of that worker's: most chats.
        Err(iii_sdk::errors::Error::Remote { code, .. }) if code.starts_with('S') => {}
        Err(error) if absent(&error) => return,
        Err(error) => {
            tracing::warn!(%session_id, %error, "the chat's branch keeps its first name for now");
            return;
        }
    }
    let mut patch = MetaPatch::default();
    patch.set.insert(BRANCH_NAMED.into(), json!(folder));
    if let Err(error) = session.patch_meta(session_id, &patch).await {
        tracing::warn!(%session_id, %error, "that a branch was named could not be stored");
    }
}

/// Ask the session's model for a title and description: [`ATTEMPTS`] calls at
/// most, the next one only when an answer held no title. Each call's cost goes
/// into the daily usage row.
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
    let entries = match session.messages(&record.session_id, false).await {
        Ok(entries) => entries,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let Some(exchange) = first_exchange(&entries, &record.turn_id) else {
        return Outcome::Skipped("not the first turn");
    };
    let named = match ask(deps, record, &exchange).await {
        Ok(named) => named,
        Err(error) => return Outcome::Failed(error),
    };
    // The person may have renamed it while the model answered. A rename
    // between this read and the write is not seen (the module's known
    // window).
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

/// Whether the conversation's description is still the one the title job
/// wrote: by the harness, the person never touched it, and nobody wrote
/// another since (`description_at_ms` still equals
/// [`HARNESS_DESCRIPTION_AT_MS`]; a refresh moves it, so it happens once).
pub fn harness_description(summary: &SessionSummary) -> bool {
    let empty = Map::new();
    let metadata = summary.metadata.as_ref().unwrap_or(&empty);
    let at = |key: &str| metadata.get(key).and_then(Value::as_i64);
    !summary.description.trim().is_empty()
        && metadata.get("title_by").and_then(Value::as_str) == Some(TITLE_BY)
        && metadata.get("description_by").and_then(Value::as_str) == Some("agent")
        && metadata.get("description_manual").and_then(Value::as_bool) != Some(true)
        && at("description_at_ms").is_some()
        && at("description_at_ms") == at(HARNESS_DESCRIPTION_AT_MS)
}

/// The first message and the final reply of `turn_id` (any turn), each cut to
/// [`CUT_CHARS`]. `None` when either has no text.
pub fn latest_exchange(entries: &[LoadedEntry], turn_id: &str) -> Option<Exchange> {
    let own = format!("e_{turn_id}_");
    let mut first_message: Option<String> = None;
    let mut reply = String::new();
    for entry in entries {
        match &entry.message {
            Some(AgentMessage::User(user)) if first_message.is_none() && !is_peer(entry) => {
                first_message = Some(words(&user.content));
            }
            Some(AgentMessage::Assistant(assistant)) if entry.entry_id.starts_with(&own) => {
                let text = ContentBlock::join_text(&assistant.content);
                if !text.trim().is_empty() {
                    reply = text;
                }
            }
            _ => {}
        }
    }
    let first_message = cut(&first_message?);
    let reply = cut(&reply);
    (!first_message.is_empty() && !reply.is_empty()).then_some(Exchange {
        first_message,
        reply,
    })
}

/// The description refresh, awaited: after a terminal turn of a root
/// conversation that has subagents, none of them still working, write the
/// description again from the first message and this turn's reply when it is
/// still the one the title job wrote ([`harness_description`]). The old one
/// goes into `description_history`, as `harness::set-description` does.
pub async fn refresh(deps: &Deps, record: &TurnRecord) -> Outcome {
    if !turn_qualifies(record) {
        return Outcome::Skipped("not a root text turn");
    }
    let session = deps.session().await;
    let summary = match session.summary(&record.session_id).await {
        Ok(Some(summary)) => summary,
        Ok(None) => return Outcome::Skipped("no session"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if !harness_description(&summary) || !deps.cfg().await.descriptions.agent_writes {
        return Outcome::Skipped("not the harness's description");
    }
    let children = match session.children(&record.session_id).await {
        Ok(children) => children,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if children.is_empty() {
        return Outcome::Skipped("no subagents");
    }
    if children
        .iter()
        .any(|child| child.status.as_deref() == Some("working"))
    {
        return Outcome::Skipped("a subagent is working");
    }
    let entries = match session.messages(&record.session_id, false).await {
        Ok(entries) => entries,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    let Some(exchange) = latest_exchange(&entries, &record.turn_id) else {
        return Outcome::Skipped("no reply");
    };
    let named = match ask(deps, record, &exchange).await {
        Ok(named) => named,
        Err(error) => return Outcome::Failed(error),
    };
    let Some(description) = named.description.clone() else {
        return Outcome::Failed("the answer held no description".into());
    };
    // The person or the agent may have written one while the model answered.
    let summary = match session.summary(&record.session_id).await {
        Ok(Some(summary)) if harness_description(&summary) => summary,
        Ok(_) => return Outcome::Skipped("changed meanwhile"),
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    if description == summary.description {
        return Outcome::Skipped("unchanged");
    }
    let patch = refresh_patch(&summary, description, AgentMessage::now_ms());
    match session.patch_meta(&record.session_id, &patch).await {
        Ok(_) => Outcome::Written(named),
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

/// The refresh's `session::patch-meta`: the new description, and the old one
/// pushed into `description_history` (newest first, 5 kept).
pub fn refresh_patch(summary: &SessionSummary, description: String, now_ms: i64) -> MetaPatch {
    let empty = Map::new();
    let metadata = summary.metadata.as_ref().unwrap_or(&empty);
    let mut history = vec![json!({
        "text": summary.description,
        "by": "agent",
        "at_ms": metadata.get("description_at_ms").cloned().unwrap_or(Value::Null),
    })];
    if let Some(older) = metadata
        .get("description_history")
        .and_then(Value::as_array)
    {
        history.extend(older.iter().cloned());
    }
    history.truncate(crate::description::HISTORY_KEPT);
    let mut patch = MetaPatch {
        description: Some(description),
        ..MetaPatch::default()
    };
    patch.set.insert("description_by".into(), json!("agent"));
    patch.set.insert("description_at_ms".into(), json!(now_ms));
    patch
        .set
        .insert("description_history".into(), Value::Array(history));
    patch
}

#[cfg(test)]
mod tests;

//! Side chats of a conversation another harness runs (chat-harnesses H34).
//!
//! The agent of such a conversation keeps its own session, so a copy of the
//! Chat's transcript alone would open a side chat that knows nothing. A
//! harness that declares `side_chats` copies that session too, up to the same
//! reply, and leaves the conversation as it is, also while it works:
//!
//! - `<ns>::harness::fork-point {session_id, entry_id?}` says where a side
//!   chat can start: `{found: true, entry_id, through_entry_id, point}`
//!   (`point` is the worker's own), or `{found: false, reason}`.
//! - `<ns>::harness::fork {session_id, side_session_id, point}` makes the
//!   copy, which the side chat's first turn continues.
//!
//! Its lock is the one of an iii side chat ([`super::SideChatLock`]), and so
//! are `close`, `keep`, `summarize` and the deletion with its conversation.

use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    SIDE_CHAT_FROM, SOURCE_OPEN, SUMMARY_TURN_KEY, SideChatLock, SideChatOpenResponse,
    SideChatQuote, SideChatSend, TITLE, derive_title, message_text, not_found, nothing_to_fork,
    summary,
};
use crate::clients::session::{LoadedEntry, SessionClient};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{self, ExtTurnRecord};
use crate::functions::harnesses::{FORK_POINT_SUFFIX, FORK_SUFFIX, ForeignTarget};
use crate::functions::send::{SendOptions, SendRequest};
use crate::types::message::AgentMessage;
use crate::types::turn::{FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, TurnStatus};

/// How long the worker may take to find the point, and to make the copy: the
/// apps give the whole open 30 s.
const POINT_TIMEOUT_MS: u64 = 8_000;
const FORK_TIMEOUT_MS: u64 = 18_000;

/// How often, and how far apart, the copy of the transcript is asked for
/// again while the entry is on its way: the agent's session is ahead of the
/// Chat's by a moment.
const ENTRY_TRIES: u32 = 10;
const ENTRY_PAUSE: Duration = Duration::from_millis(300);

/// What the agent is told with the side chat's first message. Its session
/// says it is the conversation, maybe in the middle of its work.
pub const FIRST_NOTE: &str = "(This is a side chat: a copy of the conversation up to here, for \
     asking about it on the side. The conversation itself goes on elsewhere: it may have messages \
     and work by now that this copy does not have, and what it was running stays there and may \
     still run. Answer here, and do not carry on its work unless you are asked to.)";

/// What a `summarize` turn's idempotency key starts with, and what follows
/// for one that asked for `items`.
const SUMMARY_KEY: &str = "side-chat-summary-";
const SUMMARY_ITEMS_KEY: &str = "side-chat-summary-items-";

pub(crate) fn unsupported(harness: &str, name: &str) -> HarnessError {
    HarnessError::rejected(
        "side_chat_unsupported",
        format!("{name} conversations cannot open side chats."),
        json!({ "harness": harness }),
    )
}

/// The refusal of a point the agent's session cannot be copied up to.
fn point_unavailable(name: &str, reason: &str, entry_id: Option<&str>) -> HarnessError {
    let message = match reason {
        "still_writing" => format!(
            "{name} is still writing that reply. Wait for it to end, or start from an earlier one."
        ),
        "sub_agent" => format!("{name} cannot open a side chat of a sub-agent's conversation."),
        "not_followed" => format!(
            "{name} no longer has this conversation's session. Send a message in the conversation, \
             then open the side chat."
        ),
        _ => format!(
            "{name} cannot go back to that message. Start the side chat from one of its later replies."
        ),
    };
    HarnessError::rejected(
        "side_chat_point_unavailable",
        message,
        json!({ "reason": reason, "entry_id": entry_id }),
    )
}

fn copy_failed(name: &str, detail: &str) -> HarnessError {
    HarnessError::rejected(
        "side_chat_copy_failed",
        format!("{name} could not copy the conversation for the side chat: {detail}"),
        json!({}),
    )
}

/// `<ns>::harness::fork-point`'s answer.
#[derive(Debug, Default, Deserialize)]
struct Point {
    #[serde(default)]
    found: bool,
    /// The reply the side chat starts at.
    #[serde(default)]
    entry_id: Option<String>,
    /// The last entry of the transcript the copy holds: the reply's, or that
    /// of the last result of its calls.
    #[serde(default)]
    through_entry_id: Option<String>,
    /// Where the worker cuts its own session.
    #[serde(default)]
    point: Value,
    #[serde(default)]
    reason: Option<String>,
}

async fn call(
    deps: &Deps,
    target: &ForeignTarget,
    suffix: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    let call = deps.iii.call(CallRequest {
        function_id: format!("{}{suffix}", target.namespace),
        payload,
        action: None,
        timeout_ms: Some(timeout_ms),
    });
    match tokio::time::timeout(Duration::from_millis(timeout_ms), call).await {
        Err(_) => Err(copy_failed(
            &target.name,
            &format!("it did not answer within {} s", timeout_ms / 1000),
        )),
        Ok(Err(iii_sdk::Error::Remote { message, .. })) => Err(copy_failed(&target.name, &message)),
        Ok(Err(error)) => Err(copy_failed(&target.name, &error.to_string())),
        Ok(Ok(answer)) => Ok(answer),
    }
}

/// The reply a side chat asked for at `entry_id` starts from: that entry, or
/// for one that is not the agent's (the person's message, a notice), the
/// agent's last before it. `None` when there is none before it.
async fn reply_at(
    session: &SessionClient,
    session_id: &str,
    entry_id: &str,
) -> Result<Option<String>, HarnessError> {
    let of_the_agent = |message: &AgentMessage| {
        !matches!(message, AgentMessage::User(_) | AgentMessage::Custom(_))
    };
    if session
        .message(session_id, entry_id)
        .await?
        .is_some_and(|message| of_the_agent(&message))
    {
        return Ok(Some(entry_id.to_string()));
    }
    let entries = session.messages_strict(session_id).await?;
    let Some(at) = entries.iter().position(|entry| entry.entry_id == entry_id) else {
        return Err(not_found(&format!(
            "entry {entry_id} of session {session_id}"
        )));
    };
    Ok(entries[..at]
        .iter()
        .rev()
        .find(|entry| matches!(entry.message, Some(AgentMessage::Assistant(_))))
        .map(|entry| entry.entry_id.clone()))
}

/// `harness::side-chat::open` of a conversation `target` runs.
pub(super) async fn open(
    deps: &Deps,
    session: &SessionClient,
    target: &ForeignTarget,
    parent_id: &str,
    metadata: &Map<String, Value>,
    entry_id: Option<String>,
    quote: Option<SideChatQuote>,
) -> Result<SideChatOpenResponse, HarnessError> {
    if !target.side_chats {
        return Err(unsupported(&target.harness, &target.name));
    }
    let record = ext_turn::get_record(deps, parent_id).await?;
    // A sub-agent's: its turns run with an agent's leave, a side chat's with
    // the person's.
    if metadata.contains_key("parent_session_id")
        || record
            .as_ref()
            .is_some_and(|r| r.parent_session_id.is_some())
    {
        return Err(point_unavailable(&target.name, "sub_agent", None));
    }
    let record = record.ok_or_else(|| nothing_to_fork(parent_id))?;
    let asked = entry_id.as_deref().map(str::trim).filter(|e| !e.is_empty());
    let from = match asked {
        Some(entry_id) => Some(
            reply_at(session, parent_id, entry_id)
                .await?
                .ok_or_else(|| nothing_to_fork(parent_id))?,
        ),
        None => None,
    };
    let answer = call(
        deps,
        target,
        FORK_POINT_SUFFIX,
        json!({ "session_id": parent_id, "entry_id": from }),
        POINT_TIMEOUT_MS,
    )
    .await?;
    let point: Point = serde_json::from_value(answer).unwrap_or_default();
    let Some(entry_id) = point.entry_id.clone().filter(|_| point.found) else {
        let reason = point.reason.as_deref().unwrap_or("not_in_session");
        return Err(match reason {
            "no_reply" => nothing_to_fork(parent_id),
            _ => point_unavailable(&target.name, reason, asked),
        });
    };
    let through = point.through_entry_id.as_deref().unwrap_or(&entry_id);
    let (side_chat_id, copied) = fork_transcript(deps, parent_id, through).await?;
    let opened = async {
        let made = call(
            deps,
            target,
            FORK_SUFFIX,
            json!({ "session_id": parent_id, "side_session_id": side_chat_id, "point": point.point }),
            FORK_TIMEOUT_MS,
        )
        .await?;
        if made.get("forked") != Some(&json!(true)) {
            let why = made.get("message").and_then(Value::as_str);
            return Err(copy_failed(&target.name, why.unwrap_or("it did not say why")));
        }
        let mut lock = lock_of(&record, &side_chat_id, &entry_id, metadata);
        if lock.model.is_empty() {
            // Its last send named none, and the agent stayed on its model:
            // the one its last reply is of.
            let copy = session.messages_strict(&side_chat_id).await?;
            if let Some((model, provider)) = model_of(&copy) {
                lock.model = model;
                lock.provider = provider;
            }
        }
        ext_turn::seed(deps, seeded(&record, &side_chat_id)).await?;
        super::save_lock(deps, &lock).await?;
        let from = super::last_copied_entry(session, &side_chat_id).await?;
        let patch = super::tag_patch(&lock, from, &entry_id, copied, quote);
        session.patch_meta(&side_chat_id, &patch).await
    }
    .await;
    match opened {
        Ok(meta) => Ok(SideChatOpenResponse {
            session_id: side_chat_id,
            meta,
        }),
        Err(error) => {
            // The worker drops its copy as the session goes.
            super::discard_untagged(deps, session, &side_chat_id).await;
            let _ = ext_turn::forget(deps, &side_chat_id).await;
            Err(error)
        }
    }
}

/// The Chat's own copy, up to `entry_id`: the new session's id and how many
/// messages it holds.
async fn fork_transcript(
    deps: &Deps,
    parent_id: &str,
    entry_id: &str,
) -> Result<(String, u64), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut tries = 0;
    let forked = loop {
        let forked = deps
            .iii
            .call(CallRequest {
                function_id: "session::fork".into(),
                payload: json!({ "session_id": parent_id, "entry_id": entry_id, "title": TITLE }),
                action: None,
                timeout_ms: Some(timeout),
            })
            .await;
        match forked {
            Ok(forked) => break forked,
            Err(iii_sdk::Error::Remote { code, .. }) if code.contains("not_found") => {
                tries += 1;
                if tries == ENTRY_TRIES {
                    return Err(not_found(&format!(
                        "entry {entry_id} of session {parent_id}"
                    )));
                }
                tokio::time::sleep(ENTRY_PAUSE).await;
            }
            Err(error) => {
                return Err(HarnessError::Dependency(format!("session::fork: {error}")));
            }
        }
    };
    let id = forked
        .get("session_id")
        .and_then(Value::as_str)
        .ok_or_else(|| HarnessError::Dependency("session::fork returned no session_id".into()))?;
    let copied = forked["meta"]["message_count"].as_u64().unwrap_or(0);
    Ok((id.to_string(), copied))
}

/// The folder the conversation runs in: its last turn's, else the session's.
fn folder_of(record: &ExtTurnRecord, metadata: &Map<String, Value>) -> Option<String> {
    record.cwd.clone().or_else(|| {
        metadata
            .get(FS_SCOPE_KEY)?
            .get(FS_SCOPE_ROOT_KEY)?
            .as_str()
            .map(str::to_string)
    })
}

fn lock_of(
    record: &ExtTurnRecord,
    side_chat_id: &str,
    entry_id: &str,
    metadata: &Map<String, Value>,
) -> SideChatLock {
    SideChatLock {
        session_id: side_chat_id.to_string(),
        parent_session_id: record.session_id.clone(),
        parent_entry_id: Some(entry_id.to_string()),
        model: record.model.clone().unwrap_or_default(),
        provider: record.provider.clone(),
        thinking_level: record.thinking_level,
        provider_options: None,
        account: record.account.clone(),
        functions: None,
        skills: None,
        fs_scope: folder_of(record, metadata).map(|root| json!({ FS_SCOPE_ROOT_KEY: root })),
        created_at_ms: AgentMessage::now_ms(),
        source: SOURCE_OPEN.into(),
    }
}

/// The model of the last reply in `entries`, and its provider.
fn model_of(entries: &[LoadedEntry]) -> Option<(String, Option<String>)> {
    entries.iter().rev().find_map(|entry| match &entry.message {
        Some(AgentMessage::Assistant(reply)) if !reply.model.is_empty() => Some((
            reply.model.clone(),
            Some(reply.provider.clone()).filter(|p| !p.is_empty()),
        )),
        _ => None,
    })
}

/// The record a side chat starts from: the conversation's last turn, ended,
/// under the side chat's id. Its status and context meter read from it, and
/// with no message of its own ([`ExtTurnRecord::user_entry_id`]) it says that
/// nothing was sent yet.
fn seeded(parent: &ExtTurnRecord, side_chat_id: &str) -> ExtTurnRecord {
    let now = AgentMessage::now_ms();
    ExtTurnRecord {
        session_id: side_chat_id.to_string(),
        turn_id: crate::ids::new_turn_id(),
        status: TurnStatus::Completed,
        stopping: false,
        started_at: now,
        ended_at: Some(now),
        last_report_at: None,
        reason: None,
        result_error: None,
        failure: None,
        skip_permissions: None,
        account: None,
        undelivered_entry_id: None,
        parent_session_id: None,
        user_entry_id: None,
        note: None,
        ..parent.clone()
    }
}

// ── a send ──

/// What a send to a side chat runs with besides its message.
pub(crate) struct Prepared {
    /// Told to the agent with the message, not shown in the transcript.
    pub note: Option<String>,
    pub send: SideChatSend,
}

/// Enforce the lock on a send to a side chat of `target`'s and fill in what
/// it leaves out, as [`super::prepare_send`] does for iii's. `None` for a
/// session that is no side chat, or one with no lock (forked by a client,
/// before its harness could open one).
pub(crate) async fn prepare_send(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    metadata: &Map<String, Value>,
    req: &mut SendRequest,
) -> Result<Option<Prepared>, HarnessError> {
    if super::side_chat_parent(metadata).is_none() {
        return Ok(None);
    }
    let Some(lock) = super::load_lock(deps, session_id).await? else {
        return Ok(None);
    };
    // Its agent would not be told that the reply is read aloud, and the
    // words could go past a card that waits for a tap.
    if req.options.as_ref().is_some_and(|o| o.voice.is_some()) {
        return Err(HarnessError::rejected(
            "unsupported_by_harness",
            format!(
                "{} cannot be talked with in a side chat yet. Write to it instead.",
                target.name
            ),
            json!({ "harness": target.harness, "what": "side_chat_voice" }),
        ));
    }
    super::check_model(&lock, req)?;
    fill(&lock, req);
    let turn = req.options.as_ref().and_then(|o| o.metadata.as_ref());
    let summary_turn = turn.and_then(|m| m.get(SUMMARY_TURN_KEY)) == Some(&json!(true));
    let sources: Option<Vec<String>> = turn
        .and_then(|m| m.get(summary::SOURCES_KEY))
        .and_then(|ids| serde_json::from_value(ids.clone()).ok());
    let mut notes = Vec::new();
    let last = ext_turn::get_record(deps, session_id).await?;
    if last.is_none_or(|record| record.user_entry_id.is_none()) {
        notes.push(FIRST_NOTE.to_string());
    }
    if let Some(sources) = sources.filter(|_| summary_turn) {
        let entries = deps.session().await.messages_strict(session_id).await?;
        notes.push(summary::instructions(&sources, &entries));
    }
    let mut send = SideChatSend::default();
    if !summary_turn && metadata.get("title_manual") != Some(&json!(true)) {
        let known = deps.session().await.summary(session_id).await?;
        if known.is_some_and(|s| s.title == TITLE) {
            send.retitle = message_text(&req.message).as_deref().and_then(derive_title);
        }
    }
    Ok(Some(Prepared {
        note: (!notes.is_empty()).then(|| notes.join("\n\n")),
        send,
    }))
}

/// Write the lock's values into the fields a send leaves out.
fn fill(lock: &SideChatLock, req: &mut SendRequest) {
    if req.model.is_none() && !lock.model.is_empty() {
        req.model = Some(lock.model.clone());
        req.provider = req.provider.take().or_else(|| lock.provider.clone());
    }
    let options = req.options.get_or_insert_with(SendOptions::default);
    options.thinking_level = options.thinking_level.or(lock.thinking_level);
    if super::requested_root(options).is_none()
        && let Some(root) = lock.root()
    {
        let metadata = options
            .metadata
            .get_or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = metadata.as_object_mut() {
            map.insert(FS_SCOPE_KEY.into(), json!({ FS_SCOPE_ROOT_KEY: root }));
        }
    }
}

// ── summaries ──

/// Whether a turn runs in the side chat.
pub(super) async fn busy(deps: &Deps, session_id: &str) -> Result<bool, HarnessError> {
    Ok(ext_turn::get_record(deps, session_id)
        .await?
        .is_some_and(|record| record.status == TurnStatus::Running))
}

pub(super) fn summary_key(items: bool) -> String {
    let prefix = if items {
        SUMMARY_ITEMS_KEY
    } else {
        SUMMARY_KEY
    };
    format!("{prefix}{}", uuid::Uuid::new_v4().simple())
}

/// Whether `record` is a `summarize` turn, and one that asked for `items`.
fn summary_turn(record: &ExtTurnRecord) -> Option<bool> {
    let key = crate::ids::idem_key_of(record.user_entry_id.as_deref()?)?;
    key.starts_with(SUMMARY_KEY)
        .then(|| key.starts_with(SUMMARY_ITEMS_KEY))
}

/// The reply of the `summarize` turn `record`, and what it concluded when
/// `items` were asked for. The messages it numbered are read again: the side
/// chat's own before the turn's message.
async fn read_summary(
    session: &SessionClient,
    record: &ExtTurnRecord,
    items: bool,
) -> Result<Option<(String, Option<summary::Outcome>)>, HarnessError> {
    let entries = session.messages_strict(&record.session_id).await?;
    let asked = record.user_entry_id.as_deref();
    let Some(at) = entries
        .iter()
        .position(|entry| Some(entry.entry_id.as_str()) == asked)
    else {
        return Ok(None);
    };
    let Some(reply) = entries[at..].iter().rev().find(|e| summary::is_reply(e)) else {
        return Ok(None);
    };
    let outcome = if items {
        let chat = session.summary(&record.session_id).await?;
        let sources = numbered(&entries[..at], chat.as_ref());
        summary::outcome_of(&sources, reply)
    } else {
        None
    };
    Ok(Some((reply.entry_id.clone(), outcome)))
}

fn numbered(
    before: &[LoadedEntry],
    chat: Option<&crate::clients::session::SessionSummary>,
) -> Vec<String> {
    let own = summary::own(before, chat.and_then(|c| c.meta_str(SIDE_CHAT_FROM)));
    let summaries = chat.map(super::summaries_of).unwrap_or_default();
    let summaries: Vec<&str> = summaries.iter().map(String::as_str).collect();
    summary::sources(own, &summaries)
}

/// At the end of a turn: a `summarize` one's reply joins the side chat's
/// summaries, as [`super::record_summary_reply`] does for iii's. Best effort.
pub(crate) async fn record_summary(session: &SessionClient, record: &ExtTurnRecord) {
    let Some(items) = summary_turn(record).filter(|_| record.status == TurnStatus::Completed)
    else {
        return;
    };
    let kept = async {
        match read_summary(session, record, items).await? {
            Some((entry_id, outcome)) => {
                super::keep_summary(session, &record.session_id, &entry_id, outcome).await
            }
            None => Ok(()),
        }
    }
    .await;
    if let Err(error) = kept {
        tracing::warn!(session_id = %record.session_id, %error, "could not record the side chat's summary reply");
    }
}

/// The reply of a `summarize` turn with `items`, once it completes. `None`
/// when that takes longer than [`super::SUMMARY_WAIT`].
pub(super) async fn summary_reply(
    deps: &Deps,
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<(String, summary::Outcome)>, HarnessError> {
    let until = tokio::time::Instant::now() + super::SUMMARY_WAIT;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(super::SUMMARY_POLL).await;
        let Some(record) = ext_turn::get_record(deps, session_id)
            .await?
            .filter(|record| record.turn_id == turn_id)
        else {
            return Ok(None);
        };
        match record.status {
            TurnStatus::Running | TurnStatus::AwaitingFunctions => {}
            TurnStatus::Completed => {
                let read = read_summary(session, &record, true).await?;
                return Ok(read.and_then(|(entry_id, outcome)| Some((entry_id, outcome?))));
            }
            TurnStatus::Cancelled | TurnStatus::Failed => {
                return Err(HarnessError::rejected(
                    "side_chat_summary_failed",
                    record
                        .result_error
                        .as_deref()
                        .or(record.reason.as_deref())
                        .unwrap_or("The summary was stopped."),
                    json!({ "session_id": session_id, "turn_id": turn_id }),
                ));
            }
        }
    }
    Ok(None)
}

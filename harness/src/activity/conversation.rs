//! `harness::activities::message` and `harness::activities::transcript`
//! (company view §1.8, D56): what the control plane calls to talk to a root
//! agent session and to read what was said.
//!
//! `message` is a person's message sent into the session as any chat client
//! sends it, but only into a session that exists and is not stopped.
//! `transcript` is the one place the harness hands out conversation text to
//! the control plane, so it is built to leave the rest out: only the text the
//! person and the agent wrote and the ids of the functions the agent called.
//! Never an argument, a result, a thought or a system or tool-result text.

use std::collections::HashSet;

use iii_activity::{
    CommandStatus, MessageRequest, MessageResponse, TranscriptMessage, TranscriptRequest,
    TranscriptResponse,
};
use serde_json::{Value, json};

use crate::clients::session::{LoadedEntry, SessionClient, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::send::{self, SendRequest};
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// Messages per page when the request names no limit.
const DEFAULT_LIMIT: u32 = 50;
/// The most messages a page holds.
const MAX_LIMIT: u32 = 200;
/// Blocks per page while reading from the end.
const TAIL_BLOCKS: u32 = 10;
/// Function results read at once to say which calls of a page failed: the
/// session store's own ceiling applies.
const RESULTS: u32 = 1_000;

fn refused(reason: &str) -> MessageResponse {
    MessageResponse {
        status: CommandStatus::Refused,
        reason: Some(reason.to_owned()),
    }
}

fn invalid(reason: impl std::fmt::Display) -> iii_sdk::Error {
    iii_sdk::Error::Handler(format!("invalid_input: {reason}"))
}

fn unavailable(error: HarnessError) -> iii_sdk::Error {
    iii_sdk::Error::Handler(error.to_string())
}

fn is_stopped(summary: &SessionSummary) -> bool {
    summary.status.as_deref() == Some("done") && summary.status_reason.as_deref() == Some("stopped")
}

/// A sub-agent is led by its parent: nothing else talks to it.
fn is_subagent(summary: &SessionSummary) -> bool {
    summary.meta_str("parent_session_id").is_some()
}

/// `message`: `harness::send` into an existing session, keyed by the
/// message's id so a repeat sends nothing new.
pub async fn message(
    deps: &Deps,
    request: MessageRequest,
) -> Result<MessageResponse, iii_sdk::Error> {
    if request.text.trim().is_empty() {
        return Err(invalid("`text` is empty"));
    }
    let summary = deps
        .session()
        .await
        .summary(&request.external_id)
        .await
        .map_err(unavailable)?;
    let Some(summary) = summary else {
        return Ok(refused("not_found"));
    };
    if is_subagent(&summary) {
        return Ok(refused("not_supported"));
    }
    if is_stopped(&summary) {
        return Ok(refused("stopped"));
    }
    let message: SendRequest = serde_json::from_value(json!({
        "session_id": request.external_id,
        "message": request.text,
        "idempotency_key": request.message_id,
        "options": { "require_existing_session": true },
    }))
    .map_err(invalid)?;
    let by_person = send::relayed_from_the_person(&request.by);
    // Boxed, as in `send_and_settle`.
    match Box::pin(send::send_and_settle(deps, message, by_person)).await {
        Ok(_) => Ok(MessageResponse {
            status: CommandStatus::Completed,
            reason: None,
        }),
        // The session went away between the read and the send.
        Err(HarnessError::InvalidRequest(text)) if text.contains("require_existing_session") => {
            Ok(refused("not_found"))
        }
        Err(error) => Err(unavailable(error)),
    }
}

/// `transcript`: the messages after `after`, oldest first; with `newest`, the
/// last ones or the ones before `before`; with `last`, only the agent's last
/// message with text.
pub async fn transcript(
    deps: &Deps,
    request: TranscriptRequest,
) -> Result<TranscriptResponse, iii_sdk::Error> {
    let limit = request.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(invalid(format!("`limit` must be 1 to {MAX_LIMIT}")));
    }
    let session = deps.session().await;
    if session
        .summary(&request.external_id)
        .await
        .map_err(unavailable)?
        .is_none()
    {
        return Err(iii_sdk::Error::Handler("not_found: no such session".into()));
    }
    if request.last {
        return last_words(&session, &request.external_id).await;
    }
    if request.newest {
        let before = request.before.as_deref();
        return newest(&session, &request.external_id, before, limit as usize).await;
    }
    // The cursor is the id of the last entry read: `session::messages`
    // continues strictly after it.
    let mut payload = json!({
        "session_id": request.external_id,
        "limit": limit,
        "roles": ["user", "assistant"],
        "include_custom": false,
        "include_image_data": false,
    });
    if let Some(after) = &request.after {
        payload["after_entry_id"] = json!(after);
    }
    let page = match session.call_raw("session::messages", payload).await {
        Ok(page) => page,
        Err(HarnessError::Dependency(text)) if text.contains("session/invalid_cursor") => {
            return Err(invalid("after"));
        }
        Err(error) => return Err(unavailable(error)),
    };
    let entries = entries_of(&page);
    let mut page = page_of(&entries, request.after.clone());
    if page.messages.iter().any(|m| !m.calls.is_empty()) {
        let failed = failed_calls(&session, &request.external_id, request.after.as_deref()).await;
        say_failed(&mut page.messages, &entries, &failed);
    }
    Ok(page)
}

/// The last `limit` messages, or the last before `before`, oldest first.
///
/// The session store pages from the end by blocks, and all that an agent does
/// in a turn is one block, however long: a page can end inside of it. So
/// `earlier` is the message the next page ends before, and the end of the page
/// of blocks that holds it (`null` is the end of the conversation).
async fn newest(
    session: &SessionClient,
    session_id: &str,
    before: Option<&str>,
    limit: usize,
) -> Result<TranscriptResponse, iii_sdk::Error> {
    let (mut until, mut end): (Option<String>, Option<String>) = match before {
        Some(cursor) => serde_json::from_str(cursor).map_err(|_| invalid("before"))?,
        None => (None, None),
    };
    // Oldest first, without the function results; the page starts at `start`.
    let mut entries: Vec<LoadedEntry> = Vec::new();
    let mut failed = HashSet::new();
    let mut count = 0;
    let (start, earlier) = loop {
        let mut payload = json!({
            "session_id": session_id,
            "limit": TAIL_BLOCKS,
            "include_custom": false,
            "include_image_data": false,
        });
        if let Some(end) = &end {
            payload["before_entry_id"] = json!(end);
        }
        if let Some(until) = &until {
            payload["until_entry_id"] = json!(until);
        }
        let page = match session.call_raw("session::messages-tail", payload).await {
            Ok(page) => page,
            Err(HarnessError::Dependency(text)) if text.contains("session/invalid_cursor") => {
                return Err(invalid("before"));
            }
            Err(error) => return Err(unavailable(error)),
        };
        let mut older = entries_of(&page);
        failed.extend(failures(&older));
        if let Some(until) = until.take() {
            let at = older.iter().position(|entry| entry.entry_id == until);
            older.truncate(at.ok_or_else(|| invalid("before"))?);
        }
        // What is still being written is left for who reads on, whole. With
        // something after it, it was abandoned, and says the words it has.
        if before.is_none() && end.is_none() && older.last().is_some_and(is_streaming) {
            older.pop();
        }
        older.retain(|entry| !matches!(entry.message, Some(AgentMessage::FunctionResult(_))));
        let start = older.iter().rposition(|entry| {
            count += usize::from(
                entry
                    .message
                    .as_ref()
                    .is_some_and(|m| read(entry, m).is_some()),
            );
            count == limit
        });
        let oldest = page["oldest_entry_id"]
            .as_str()
            .filter(|_| page["has_more"] == true)
            .map(str::to_owned);
        let earlier = start
            .filter(|start| *start > 0 || oldest.is_some())
            .map(|start| json!([older[start].entry_id, end]).to_string());
        older.append(&mut entries);
        entries = older;
        if start.is_some() || oldest.is_none() {
            break (start.unwrap_or(0), earlier);
        }
        end = oldest;
    };
    let mut messages: Vec<TranscriptMessage> = entries[start..]
        .iter()
        .filter_map(|entry| read(entry, entry.message.as_ref()?))
        .collect();
    say_failed(&mut messages, &entries, &failed);
    let cursor = match before {
        Some(_) => None,
        // The functions the last message called may still end: who follows the
        // conversation from here is told of it.
        None => {
            let running = messages.last().filter(|last| !last.calls.is_empty());
            let end = running
                .and_then(|last| entries.iter().position(|entry| entry.entry_id == last.id))
                .unwrap_or(entries.len());
            entries[..end].last().map(|entry| entry.entry_id.clone())
        }
    };
    Ok(TranscriptResponse {
        messages,
        cursor,
        earlier: Some(earlier),
    })
}

/// Says in each message which of its calls are in `failed`.
fn say_failed(
    messages: &mut [TranscriptMessage],
    entries: &[LoadedEntry],
    failed: &HashSet<String>,
) {
    for message in messages.iter_mut().filter(|m| !m.calls.is_empty()) {
        let Some(entry) = entries.iter().find(|entry| entry.entry_id == message.id) else {
            continue;
        };
        message.failed = (0..)
            .zip(call_ids(entry))
            .filter(|(_, call)| failed.contains(call))
            .map(|(at, _)| at)
            .collect();
    }
}

fn entries_of(page: &Value) -> Vec<LoadedEntry> {
    page.get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| serde_json::from_value(item.clone()).ok())
        .collect()
}

/// The ids of the calls an agent's message made, in the order `calls` has them.
fn call_ids(entry: &LoadedEntry) -> Vec<String> {
    let Some(AgentMessage::Assistant(reply)) = &entry.message else {
        return Vec::new();
    };
    reply
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::FunctionCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect()
}

/// The calls after `after` that ended in an error, by call id. The results
/// come without their content, so nothing of them is read here. A read that
/// fails says of no call that it failed: the transcript itself is good.
async fn failed_calls(
    session: &SessionClient,
    session_id: &str,
    after: Option<&str>,
) -> HashSet<String> {
    let mut payload = json!({
        "session_id": session_id,
        "limit": RESULTS,
        "roles": ["function_result"],
        "content": "usage",
    });
    if let Some(after) = after {
        payload["after_entry_id"] = json!(after);
    }
    let Ok(page) = session.call_raw("session::messages", payload).await else {
        return HashSet::new();
    };
    failures(&entries_of(&page)).collect()
}

/// The calls whose results, among `entries`, are errors.
fn failures(entries: &[LoadedEntry]) -> impl Iterator<Item = String> + '_ {
    entries.iter().filter_map(|entry| match &entry.message {
        Some(AgentMessage::FunctionResult(result)) if result.is_error => {
            Some(result.function_call_id.clone())
        }
        _ => None,
    })
}

/// The agent's last message with text, the one it is still writing included,
/// read from the end of the conversation; no message when it never spoke.
async fn last_words(
    session: &SessionClient,
    session_id: &str,
) -> Result<TranscriptResponse, iii_sdk::Error> {
    let mut before: Option<String> = None;
    loop {
        let mut payload = json!({
            "session_id": session_id,
            "limit": TAIL_BLOCKS,
            "include_custom": false,
            "include_image_data": false,
        });
        if let Some(before) = &before {
            payload["before_entry_id"] = json!(before);
        }
        let page = session
            .call_raw("session::messages-tail", payload)
            .await
            .map_err(unavailable)?;
        let found = entries_of(&page).iter().rev().find_map(|entry| {
            let message = entry.message.as_ref()?;
            read(entry, message).filter(|m| m.role == "agent" && !m.text.trim().is_empty())
        });
        if let Some(message) = found {
            return Ok(TranscriptResponse {
                messages: vec![message],
                ..Default::default()
            });
        }
        before = page
            .get("oldest_entry_id")
            .and_then(Value::as_str)
            .filter(|_| page.get("has_more") == Some(&Value::Bool(true)))
            .map(str::to_owned);
        if before.is_none() {
            return Ok(TranscriptResponse::default());
        }
    }
}

/// The transcript messages of a page of entries, and the cursor to read on
/// from. The cursor stays on the last entry that was read; a reply still
/// streaming is left for the next read, whole.
fn page_of(entries: &[LoadedEntry], after: Option<String>) -> TranscriptResponse {
    let mut messages = Vec::new();
    let mut cursor = after;
    for entry in entries {
        if is_streaming(entry) {
            break;
        }
        if let Some(message) = &entry.message
            && let Some(read) = read(entry, message)
        {
            messages.push(read);
        }
        cursor = Some(entry.entry_id.clone());
    }
    TranscriptResponse {
        messages,
        cursor,
        earlier: None,
    }
}

fn is_streaming(entry: &LoadedEntry) -> bool {
    matches!(&entry.message, Some(AgentMessage::Assistant(reply)) if reply.streaming)
}

/// One entry as a transcript message, `None` when it is not the person's or
/// the agent's own words (a wake or child report, a message of only calls
/// and thoughts without a call).
fn read(entry: &LoadedEntry, message: &AgentMessage) -> Option<TranscriptMessage> {
    match message {
        AgentMessage::User(user) => {
            // What the harness itself writes in the person's place (an event it
            // was told of, a skill list that changed, a validation nudge) is
            // not the person's words (D-24).
            // A worker's own message to the agent is a note, in the words
            // it has for the person. One that has the person's words in it
            // is those words. The whole of either goes behind.
            let origin = entry.origin.as_ref();
            // A file it mentions goes by its name, as the agent reads it too.
            let whole = words(&user.content);
            let said = iii_activity::said_by_a_worker(origin).map(|says| ("system", says));
            let typed = || Some(("person", iii_activity::words_of_the_person(origin)?));
            let (role, text, told) = match said.or_else(typed) {
                Some((role, text)) => (role, text.to_owned(), Some(whole)),
                None if iii_activity::harness_wrote(origin) => return None,
                None => ("person", whole, None),
            };
            (!text.trim().is_empty()).then(|| TranscriptMessage {
                id: entry.entry_id.clone(),
                role: role.into(),
                text,
                told,
                at: user.timestamp,
                calls: Vec::new(),
                failed: Vec::new(),
            })
        }
        AgentMessage::Assistant(reply) => {
            let text = ContentBlock::join_text(&reply.content);
            let calls: Vec<String> = reply
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::FunctionCall {
                        function_id,
                        arguments,
                        ..
                    } => Some(called(function_id, arguments)),
                    _ => None,
                })
                .collect();
            (!text.trim().is_empty() || !calls.is_empty()).then(|| TranscriptMessage {
                id: entry.entry_id.clone(),
                role: "agent".into(),
                text,
                told: None,
                at: reply.timestamp,
                calls,
                failed: Vec::new(),
            })
        }
        AgentMessage::FunctionResult(_) | AgentMessage::Custom(_) => None,
    }
}

/// The function a call reached: an `agent_call` wrapper names its target in
/// `function`; the wrapper's own name says nothing of what was done.
fn called(function_id: &str, arguments: &Value) -> String {
    if crate::policy::is_agent_call_name(function_id)
        && let Some(target) = arguments
            .get("function")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|target| !target.is_empty())
    {
        return target.to_owned();
    }
    function_id.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENTINEL_ARG: &str = "SENTINEL-ARGUMENT-7f3a";
    const SENTINEL_RESULT: &str = "SENTINEL-RESULT-91bc";
    const SENTINEL_THOUGHT: &str = "SENTINEL-THOUGHT-5d20";

    fn entry(id: &str, message: Value, origin: Option<Value>) -> LoadedEntry {
        serde_json::from_value(json!({ "entry_id": id, "message": message, "origin": origin }))
            .expect("an entry")
    }

    fn user(text: &str, at: i64) -> Value {
        json!({ "role": "user", "content": [{ "type": "text", "text": text }], "timestamp": at })
    }

    fn assistant(content: Value, at: i64) -> Value {
        json!({ "role": "assistant", "content": content, "stop_reason": "end",
            "model": "m", "provider": "p", "timestamp": at })
    }

    /// D-24: the skill list that changed, a validation nudge and an event the
    /// session was told of are written as user messages by the harness; iii
    /// cloud's chat showed them as the person's. Only the person's words go.
    #[test]
    fn what_the_harness_writes_in_the_persons_place_is_not_the_persons() {
        let entries = vec![
            entry("e1", user("Stop the orphan job", 1), None),
            entry(
                "e2",
                user("Available skills changed: added slack; removed voice.", 2),
                Some(json!({ "skill_update": true })),
            ),
            entry(
                "e3",
                user("Your reply must call a function.", 3),
                Some(json!({ "turn_id": "t1", "validation": true })),
            ),
            entry(
                "e4",
                user("cron::on-tick fired", 4),
                Some(json!({ "notification": true, "binding": "b1" })),
            ),
            entry(
                "e5",
                user("and pause the other one", 5),
                Some(json!({ "turn_id": "t2" })),
            ),
            entry(
                "e6",
                user("Your previous response was cut off.", 6),
                Some(json!({ "turn_id": "t2", "resume": true })),
            ),
            entry(
                "e7",
                user("No answer within 1 min to: Builds.", 7),
                Some(json!({ "ask_expired": true })),
            ),
        ];
        let page = page_of(&entries, None);
        let ids: Vec<&str> = page.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["e1", "e5"]);
        assert!(page.messages.iter().all(|m| m.role == "person"));
    }

    /// D-207: "NOTHING_CHANGED: This worktree has…", which a worker tells the agent, read as the
    /// person's words. It is a note, in the sentence the worker has for them.
    #[test]
    fn what_a_worker_tells_the_agent_is_a_note_in_its_own_sentence() {
        let origin = iii_activity::worker_note("iii-cloud", "It told your agent.");
        let told = user("iii-cloud hand-off 6dcf · continue\nNOTHING_CHANGED: x", 1);
        let page = page_of(&[entry("e1", told, origin)], None);
        let said: Vec<_> = page.messages.iter().map(|m| (&*m.role, &*m.text)).collect();
        assert_eq!(said, [("system", "It told your agent.")]);
        // What it told, for who opens the note, and for who knows a fix by its first line.
        let whole = "iii-cloud hand-off 6dcf · continue\nNOTHING_CHANGED: x";
        assert_eq!(page.messages[0].told.as_deref(), Some(whole));
    }

    /// R10: the lines that say to the agent where its brief is stood in the person's bubble.
    #[test]
    fn a_message_with_more_than_the_persons_words_is_read_as_their_words() {
        let origin = iii_activity::around_the_persons("Take it to production.");
        let whole = "iii-cloud hand-off 6dcf\nDetails: brief\nTake it to production.";
        let page = page_of(&[entry("e1", user(whole, 1), origin)], None);
        let said = &page.messages[0];
        assert_eq!(
            (&*said.role, &*said.text),
            ("person", "Take it to production.")
        );
        assert_eq!(said.told.as_deref(), Some(whole));
        let as_typed = page_of(&[entry("e1", user("Fix it", 1), None)], None);
        assert_eq!(as_typed.messages[0].told, None);
    }

    /// What the person wrote around a file reads with the file's name, not with
    /// the token that stands for it.
    #[test]
    fn a_file_the_person_mentions_goes_by_its_name() {
        let sent = json!({ "role": "user", "timestamp": 1, "content": [
            { "type": "text", "text": "Read @attachment(id=\"a_1\") first" },
            { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 }
        ] });
        let page = page_of(&[entry("e1", sent, None)], None);
        assert_eq!(page.messages[0].text, "Read plan.md first");
    }

    #[test]
    fn a_transcript_holds_words_and_function_ids_never_arguments_results_or_thoughts() {
        let entries = vec![
            entry("e1", user("Fix the build", 1), None),
            entry(
                "e2",
                assistant(
                    json!([
                        { "type": "thinking", "text": SENTINEL_THOUGHT },
                        { "type": "text", "text": "Looking at it." },
                        { "type": "function_call", "id": "c1", "function_id": "shell::exec",
                          "arguments": { "command": SENTINEL_ARG } },
                    ]),
                    2,
                ),
                Some(json!({ "turn_id": "t1" })),
            ),
            entry(
                "e3",
                json!({ "role": "function_result", "function_call_id": "c1",
                    "function_id": "shell::exec", "details": { "out": SENTINEL_RESULT },
                    "content": [{ "type": "text", "text": SENTINEL_RESULT }],
                    "is_error": false, "timestamp": 3 }),
                None,
            ),
            entry(
                "e4",
                json!({ "role": "custom", "custom_type": "note", "timestamp": 4,
                    "content": [{ "type": "text", "text": SENTINEL_RESULT }] }),
                None,
            ),
            entry(
                "e5",
                assistant(json!([{ "type": "text", "text": "Done." }]), 5),
                None,
            ),
        ];
        let page = page_of(&entries, None);
        let ids: Vec<&str> = page.messages.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["e1", "e2", "e5"]);
        assert_eq!(page.messages[0].role, "person");
        assert_eq!(page.messages[0].text, "Fix the build");
        assert_eq!(page.messages[1].role, "agent");
        assert_eq!(page.messages[1].text, "Looking at it.");
        assert_eq!(page.messages[1].calls, ["shell::exec"]);
        assert_eq!(page.messages[1].at, 2);
        assert_eq!(page.cursor.as_deref(), Some("e5"));
        let wire = serde_json::to_string(&page).unwrap();
        for sentinel in [SENTINEL_ARG, SENTINEL_RESULT, SENTINEL_THOUGHT] {
            assert!(!wire.contains(sentinel), "{sentinel} leaked: {wire}");
        }
        assert!(!wire.contains("arguments"), "{wire}");
    }

    #[test]
    fn a_call_through_agent_call_names_the_function_it_reached() {
        let entries = vec![entry(
            "e1",
            assistant(
                json!([
                    { "type": "function_call", "id": "c1", "function_id": "agent_call",
                      "arguments": { "function": "control-plane::attention::respond",
                                     "description": "Answer the question",
                                     "payload": { "input": SENTINEL_ARG } } },
                    { "type": "function_call", "id": "c2", "function_id": "agent_call",
                      "arguments": { "description": "no target" } },
                    { "type": "function_call", "id": "c3", "function_id": "agent_trigger",
                      "arguments": { "function": "control-plane::summary::get" } },
                ]),
                1,
            ),
            None,
        )];
        let page = page_of(&entries, None);
        assert_eq!(
            page.messages[0].calls,
            [
                "control-plane::attention::respond",
                "agent_call",
                "control-plane::summary::get"
            ]
        );
        let wire = serde_json::to_string(&page).unwrap();
        assert!(!wire.contains(SENTINEL_ARG), "{wire}");
    }

    #[test]
    fn wakes_and_child_reports_are_not_the_persons_words() {
        let entries = vec![
            entry(
                "e1",
                user("Child finished", 1),
                Some(json!({ "notification": true })),
            ),
            entry("e2", user("   ", 2), None),
            entry(
                "e3",
                assistant(json!([{ "type": "thinking", "text": "hm" }]), 3),
                None,
            ),
        ];
        let page = page_of(&entries, Some("e0".into()));
        assert!(page.messages.is_empty());
        assert_eq!(page.cursor.as_deref(), Some("e3"), "read, though not shown");
        assert_eq!(
            page_of(&[], Some("e9".into())).cursor.as_deref(),
            Some("e9")
        );
    }

    #[test]
    fn a_reply_still_streaming_waits_for_the_next_read() {
        let mut streaming = assistant(json!([{ "type": "text", "text": "Half a sen" }]), 2);
        streaming["streaming"] = json!(true);
        let entries = vec![
            entry("e1", user("Hi", 1), None),
            entry("e2", streaming, None),
            entry("e3", user("Later", 3), None),
        ];
        let page = page_of(&entries, None);
        assert_eq!(page.messages.len(), 1);
        assert_eq!(page.cursor.as_deref(), Some("e1"));
    }
}

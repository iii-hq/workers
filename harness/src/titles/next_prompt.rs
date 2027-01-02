//! `harness::next-prompt`: what the person might write next, for the empty
//! composer of a chat somebody has open.
//!
//! Adapted from T3 Code (`promptSuggestion.ts`), Copyright (c) 2026 T3 Tools
//! Inc., MIT License; see NOTICE. The small model of `llm-router`
//! predicts it, whichever harness runs the chat. A client asks only for the
//! chat on screen, after a reply; every client gets the one answer kept for
//! that reply. Without an idea, a model or a router that writes there is no
//! suggestion, and never an error: nobody asked for one by hand.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{conversation, from_person};
use crate::clients::session::{LoadedEntry, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::event::{StopReason, Usage};
use crate::types::message::AgentMessage;

pub const ID: &str = "harness::next-prompt";
pub const DESC: &str = "Internal: what the person might write next in a conversation, predicted by \
the small writing model from its last messages, for the empty composer. Answers { entry_id, \
suggestion }: the reply it follows, and the text or null. Asked once per reply; every client gets \
the same answer. Null while a turn runs, after a failed or stopped one, an hour after the reply, \
and when chat-settings turn it off. Can take up to 100 seconds.";

const DRAFT_ID: &str = "router::draft";
/// The router answers within 105 seconds.
const DRAFT_TIMEOUT_MS: u64 = 120_000;
const KIND: &str = "next-prompt";
const LABEL: &str = "Suggested next prompt";
/// The router tells its model to write about the material and never to answer
/// it. Here the text is the person's own next message, so say so.
///
/// A file, because `llm-router/tests/writing_prompts` tries it with a real model.
const INSTRUCTIONS: &str = include_str!("../../prompts/next-prompt.txt");
/// A longer answer is no message somebody would take over unread.
const MAX_CHARS: usize = 300;
/// The entries at the chat's end that are read, and how many messages of them
/// the model gets.
const TAIL: u64 = 30;
const MESSAGES: usize = 6;
/// Nobody goes on from an old reply the way they would have then.
const FRESH_MS: i64 = 60 * 60 * 1_000;
/// After the model failed or hung, no chat asks it for this long: somebody who
/// goes through their chats would send it a request for every one they open.
const REST: Duration = Duration::from_secs(5 * 60);
/// Chats whose last answer is kept.
const KEPT_CHATS: usize = 500;

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct NextPromptRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NextPromptResponse {
    /// The reply the suggestion follows; null when there is none to follow.
    pub entry_id: Option<String>,
    pub suggestion: Option<String>,
}

type Slot = Arc<tokio::sync::Mutex<Option<NextPromptResponse>>>;

/// The last answer of each chat. Its lock makes a second client wait for the
/// first one's answer instead of asking again.
#[derive(Clone, Default)]
pub struct NextPrompts {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    resting_until: Arc<Mutex<Option<Instant>>>,
}

impl NextPrompts {
    fn slot(&self, session_id: &str) -> Slot {
        let mut slots = self.slots.lock().expect("next prompts");
        if slots.len() >= KEPT_CHATS && !slots.contains_key(session_id) {
            slots.retain(|_, slot| Arc::strong_count(slot) > 1);
        }
        slots.entry(session_id.to_string()).or_default().clone()
    }

    fn rest(&self) {
        *self.resting_until.lock().expect("next prompts") = Some(Instant::now() + REST);
    }

    fn resting(&self) -> bool {
        let until = *self.resting_until.lock().expect("next prompts");
        until.is_some_and(|until| Instant::now() < until)
    }
}

/// The metadata of the function: the router finds the kind of text in it, so
/// the person can give it a model and instructions of its own.
pub fn metadata() -> Value {
    json!({
        "internal": true,
        "writing_kind": { "id": KIND, "label": LABEL, "instructions": INSTRUCTIONS.trim_end() },
    })
}

pub async fn handle(
    deps: &Deps,
    req: NextPromptRequest,
) -> Result<NextPromptResponse, HarnessError> {
    let id = req.session_id.as_str();
    if !deps.cfg().await.next_prompt.enabled {
        return Ok(NextPromptResponse::default());
    }
    let slot = deps.next_prompts.slot(id);
    let mut kept = slot.lock().await;
    match predict(deps, id, kept.as_ref()).await {
        Ok(answer) => {
            if answer.entry_id.is_some() {
                *kept = Some(answer.clone());
            }
            Ok(answer)
        }
        // Not kept: the next time somebody opens the chat asks again, unless
        // the model rests.
        Err(why) => {
            tracing::debug!(session_id = id, %why, "no suggested prompt");
            Ok(NextPromptResponse::default())
        }
    }
}

async fn predict(
    deps: &Deps,
    id: &str,
    kept: Option<&NextPromptResponse>,
) -> Result<NextPromptResponse, String> {
    let session = deps.session().await;
    let summary = session.summary(id).await.map_err(|e| e.to_string())?;
    let Some(summary) = summary.filter(somebody_types) else {
        return Ok(NextPromptResponse::default());
    };
    let entries = session
        .last_messages(id, TAIL)
        .await
        .map_err(|e| e.to_string())?;
    let Some(reply) = reply_to_follow(&entries, AgentMessage::now_ms()) else {
        return Ok(NextPromptResponse::default());
    };
    if let Some(kept) = kept.filter(|kept| kept.entry_id.as_deref() == Some(reply)) {
        return Ok(kept.clone());
    }
    let suggestion = match conversation::last_words(&entries, MESSAGES) {
        Some(text) => offerable(&ask(deps, &summary, &text).await?),
        None => None,
    };
    Ok(NextPromptResponse {
        entry_id: Some(reply.to_string()),
        suggestion,
    })
}

/// Nobody types in a sub-agent's chat or an automation's, and a side chat is a
/// question beside one. Nothing is suggested while a turn runs, after one that
/// failed or was stopped, or while a question waits for its answer.
fn somebody_types(summary: &SessionSummary) -> bool {
    use crate::session_status::{AWAITING_ANSWER_REASON, STOPPED_REASON};
    summary.meta_str("parent_session_id").is_none()
        && summary.meta_str(crate::side_chat::SIDE_CHAT_OF).is_none()
        && summary.kind.as_deref() != Some("automation")
        && !matches!(summary.status.as_deref(), Some("working" | "error"))
        && !matches!(
            summary.status_reason.as_deref(),
            Some(AWAITING_ANSWER_REASON | STOPPED_REASON)
        )
}

/// The id of the finished reply at the chat's end, when it answers a person
/// and is fresh.
fn reply_to_follow(entries: &[LoadedEntry], now_ms: i64) -> Option<&str> {
    let last = entries.iter().rev().find(|entry| entry.message.is_some())?;
    let Some(AgentMessage::Assistant(reply)) = &last.message else {
        return None;
    };
    let finished = reply.stop_reason == StopReason::End
        && !reply.streaming
        && !ContentBlock::join_text(&reply.content).trim().is_empty();
    let asked = entries
        .iter()
        .rev()
        .find(|entry| matches!(entry.message, Some(AgentMessage::User(_))))
        .is_some_and(|entry| {
            entry.sender.is_none() && from_person(entry) && !conversation::notified(entry)
        });
    let fresh = now_ms - reply.timestamp < FRESH_MS;
    (finished && asked && fresh).then_some(last.entry_id.as_str())
}

async fn ask(deps: &Deps, summary: &SessionSummary, text: &str) -> Result<String, String> {
    if deps.next_prompts.resting() {
        return Err(format!("{DRAFT_ID} failed a moment ago"));
    }
    let mut payload = json!({ "kind": KIND, "text": text });
    if let Some(scope) = super::scope(summary) {
        payload["scope"] = scope;
    }
    let answer = deps
        .iii
        .call(iii_sdk::protocol::CallRequest {
            function_id: DRAFT_ID.into(),
            payload,
            action: None,
            timeout_ms: Some(DRAFT_TIMEOUT_MS),
        })
        .await;
    let answer = match answer {
        Ok(answer) => answer,
        // A model answered, twice, with nothing: it has no idea.
        Err(iii_sdk::errors::Error::Remote { code, .. }) if code == "router/bad_answer" => {
            return Ok(String::new());
        }
        // Never its message, which may quote the conversation.
        Err(iii_sdk::errors::Error::Remote { code, .. }) => {
            // Without the router, or before it knows this kind of text, no
            // model failed, and it can be ready any moment.
            // `router/no_model` is also what a slow model ends in.
            if !matches!(
                code.as_str(),
                "function_not_found" | "invocation_stopped" | "router/unknown_kind"
            ) {
                deps.next_prompts.rest();
            }
            return Err(format!("{DRAFT_ID}: {code}"));
        }
        Err(_) => {
            deps.next_prompts.rest();
            return Err(format!("{DRAFT_ID} did not answer"));
        }
    };
    if let (Some(model), Ok(usage)) = (
        answer["model"].as_str(),
        serde_json::from_value::<Usage>(answer["usage"].clone()),
    ) {
        crate::usage_daily::record_title(deps, &summary.session_id, model, &usage).await;
    }
    Ok(answer["text"].as_str().unwrap_or_default().to_string())
}

/// A model that explains why it has none: "Next step isn't obvious, so no
/// suggestion." People write these words too ("List errors only; no
/// suggestions."), so only the bare phrase counts, and the two endings that
/// were seen, with no quote or colon before them.
static EXPLAINS_NONE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"(?i)^(?:(?:[^:"“‘`]*, so )?no suggestions?|(?:[^:"“‘`]*; )?nothing to suggest)[.!…]*$"#,
    )
    .expect("a valid pattern")
});

/// The suggestion on one line, or none when it is not worth showing: a dash,
/// an ellipsis, an essay, or a sentence that there is none.
fn offerable(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let says_something = line.chars().any(char::is_alphanumeric);
    let offered = says_something && line.chars().count() <= MAX_CHARS;
    (offered && !EXPLAINS_NONE.is_match(&line)).then_some(line)
}

#[cfg(test)]
#[path = "next_prompt_tests.rs"]
mod tests;

//! What a person sees of a reply when a `pre_message_shown` hook changes it.
//! The transcript, which every client reads, gets the text to show; what the
//! model wrote stays beside it in a [`WRITTEN_ROW`], and the model goes on
//! from that.

use serde::Deserialize;
use serde_json::json;

use crate::clients::{LoadedEntry, SessionClient};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::hooks::{HookPoint, HookRegistry, ShownMessage};
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;

/// The custom row that keeps a reply as the model wrote it. No client shows it.
pub const WRITTEN_ROW: &str = "reply_as_written";

/// Whether a conversation's replies wait for a hook, so none of their text may
/// be shown while they are being written.
pub(crate) fn waits(hooks: &HookRegistry, session_id: &str) -> bool {
    hooks.judges(HookPoint::PreMessageShown, session_id)
}

/// A reply without its text: what may be shown of it until the hook answered.
pub(crate) fn without_text(content: &[ContentBlock]) -> Vec<ContentBlock> {
    with_text(content, None)
}

/// `content` with `text` in the place of its first text block, and no other.
fn with_text(content: &[ContentBlock], text: Option<&str>) -> Vec<ContentBlock> {
    let mut text = text.filter(|text| !text.trim().is_empty());
    let mut shown = Vec::with_capacity(content.len());
    for block in content {
        match block {
            ContentBlock::Text { .. } => shown.extend(text.take().map(ContentBlock::text)),
            other => shown.push(other.clone()),
        }
    }
    shown
}

/// How often a [`WRITTEN_ROW`] is tried, and the pause before each next time.
const TRIES: u64 = 4;
const PAUSE_MS: u64 = 250;

/// The content to store for a finished reply, once the hook decided. A hook's
/// refusal, or its failure, keeps the text back and says so. `finished_at` is
/// the time the reply is stored with: the row with what the model wrote names
/// it, since a step delivered again may write another reply under the same
/// entry id, and a hook may show the same of both. An error when that row could
/// not be stored: the reply can't be, then, as when its own write fails. The
/// model would go on from words that are not its own.
pub(crate) async fn content(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    step: u64,
    entry_id: &str,
    message: &AssistantMessage,
    finished_at: i64,
) -> Result<Vec<ContentBlock>, HarnessError> {
    let as_it_is = || Ok(message.content.clone());
    let written = ContentBlock::join_text(&message.content);
    if written.trim().is_empty() || !waits(&deps.hooks, &record.session_id) {
        return as_it_is();
    }
    let input = ShownMessage {
        entry_id: entry_id.to_string(),
        text: written.clone(),
    };
    let asked = Box::pin(deps.hooks.run_pre_message_shown(record, step, &input));
    // What a stop cut short is judged too; there the signal has fired already.
    let answer = if message.stop_reason == StopReason::Aborted {
        asked.await
    } else {
        let stopped = || Err("the turn was stopped before it was checked".into());
        let answer = crate::turn_loop::unless_stopped(deps, &record.turn_id, asked).await;
        answer.unwrap_or_else(stopped)
    };
    let text = match answer {
        Ok(None) => return as_it_is(),
        Ok(Some(text)) if text == written => return as_it_is(),
        Ok(Some(text)) => text,
        Err(reason) => format!("[A hook kept this reply back: {reason}]"),
    };
    let shown = with_text(&message.content, Some(&text));
    // Before the reply itself, and under an id of its own, so a write that
    // arrived after all is not doubled by the next try.
    let id = format!("{entry_id}_written_{finished_at}");
    let row =
        json!({ "entry_id": entry_id, "finished_at": finished_at, "content": message.content });
    let origin = json!({ "turn_id": record.turn_id });
    let mut tried = 0;
    loop {
        let kept = session.append_custom(
            &record.session_id,
            WRITTEN_ROW,
            row.clone(),
            &id,
            Some(&origin),
        );
        let Err(error) = kept.await else {
            return Ok(shown);
        };
        tried += 1;
        if tried == TRIES {
            return Err(error);
        }
        tracing::warn!(session_id = %record.session_id, %error, "could not keep a reply as it was written; trying again");
        tokio::time::sleep(std::time::Duration::from_millis(PAUSE_MS * tried)).await;
    }
}

/// Put back what the model wrote, for a reader that goes on from it. A row
/// counts only for the reply it was kept for: the one stored with that time.
pub fn as_written(mut entries: Vec<LoadedEntry>) -> Vec<LoadedEntry> {
    let rows: Vec<Written> = entries
        .iter()
        .filter_map(|entry| entry.custom.as_ref())
        .filter(|custom| custom.custom_type == WRITTEN_ROW)
        .filter_map(|custom| serde_json::from_value(custom.data.clone()).ok())
        .collect();
    for row in rows {
        let entry = entries.iter_mut().find(|e| e.entry_id == row.entry_id);
        if let Some(AgentMessage::Assistant(message)) = entry.and_then(|e| e.message.as_mut())
            // One that is written over keeps the time until it is finished.
            && !message.streaming
            && message.timestamp == row.finished_at
        {
            message.content = row.content;
        }
    }
    entries
}

/// The data of a [`WRITTEN_ROW`].
#[derive(Deserialize)]
struct Written {
    entry_id: String,
    finished_at: i64,
    content: Vec<ContentBlock>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> ContentBlock {
        serde_json::from_value(json!({ "type": "function_call", "id": "c",
            "function_id": "a::b", "arguments": {} }))
        .unwrap()
    }

    #[test]
    fn the_shown_text_takes_the_first_place_and_the_calls_keep_theirs() {
        let reply = [ContentBlock::text("a"), call(), ContentBlock::text("b")];
        assert_eq!(
            with_text(&reply, Some("shown")),
            [ContentBlock::text("shown"), call()]
        );
        assert_eq!(without_text(&reply), [call()]);
        assert_eq!(with_text(&reply, Some(" ")), [call()], "no blank block");
    }

    #[test]
    fn the_model_goes_on_from_what_it_wrote() {
        let entries: Vec<LoadedEntry> = serde_json::from_value(json!([
            { "entry_id": "u", "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "token?" }] } },
            { "entry_id": "a", "message": { "role": "assistant", "timestamp": 2,
                "stop_reason": "end", "model": "m", "provider": "p",
                "content": [{ "type": "text", "text": "It is ***." }] } },
            // Replies of the same step that were never stored: one before, whose
            // hook showed the same, and one after.
            { "entry_id": "a_one", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "finished_at": 1,
                "content": [{ "type": "text", "text": "It is 41." }] } } },
            { "entry_id": "a_two", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "finished_at": 2,
                "content": [{ "type": "text", "text": "It is 42." }] } } },
            { "entry_id": "a_three", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "finished_at": 3,
                "content": [{ "type": "text", "text": "It is 43." }] } } },
            { "entry_id": "x", "custom": { "custom_type": WRITTEN_ROW, "data": { "entry_id": "u" } } },
        ]))
        .unwrap();
        let texts: Vec<String> = as_written(entries)
            .into_iter()
            .filter_map(|entry| Some(ContentBlock::join_text(entry.message?.content())))
            .collect();
        assert_eq!(texts, ["token?", "It is 42."]);
    }

    #[test]
    fn a_reply_that_is_written_over_is_not_the_one_before() {
        let entries: Vec<LoadedEntry> = serde_json::from_value(json!([
            { "entry_id": "a", "message": { "role": "assistant", "timestamp": 2, "content": [],
                "stop_reason": "end", "model": "m", "provider": "p", "streaming": true } },
            { "entry_id": "a_two", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "finished_at": 2,
                "content": [{ "type": "text", "text": "It is 42." }] } } },
        ]))
        .unwrap();
        let read = as_written(entries).remove(0).message.unwrap();
        assert!(read.content().is_empty());
    }
}

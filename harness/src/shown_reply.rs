//! What a person sees of a reply when a `pre_message_shown` hook changes it.
//! The transcript, which every client reads, gets the text to show; what the
//! model wrote stays beside it in a [`WRITTEN_ROW`], and the model goes on
//! from that.

use serde::Deserialize;
use serde_json::json;

use crate::clients::{LoadedEntry, SessionClient};
use crate::deps::Deps;
use crate::hooks::{HookPoint, ShownMessage};
use crate::types::content::ContentBlock;
use crate::types::event::StopReason;
use crate::types::message::{AgentMessage, AssistantMessage};
use crate::types::turn::TurnRecord;
use sha2::{Digest, Sha256};

/// The custom row that keeps a reply as the model wrote it. No client shows it.
pub const WRITTEN_ROW: &str = "reply_as_written";

/// Whether this conversation's replies wait for a hook, so none of their text
/// may be shown while they are being written.
pub(crate) fn waits(deps: &Deps, record: &TurnRecord) -> bool {
    deps.hooks
        .judges(HookPoint::PreMessageShown, &record.session_id)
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

/// The content to store for a finished reply, once the hook decided. A hook's
/// refusal, or its failure, keeps the text back and says so.
pub(crate) async fn content(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    step: u64,
    entry_id: &str,
    message: &AssistantMessage,
) -> Vec<ContentBlock> {
    let written = ContentBlock::join_text(&message.content);
    if written.trim().is_empty() || !waits(deps, record) {
        return message.content.clone();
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
        Ok(None) => return message.content.clone(),
        Ok(Some(text)) if text == written => return message.content.clone(),
        Ok(Some(text)) => text,
        Err(reason) => format!("[A hook kept this reply back: {reason}]"),
    };
    let shown = with_text(&message.content, Some(&text));
    let row = json!({ "entry_id": entry_id, "content": message.content, "shown": shown });
    // Its own id for each generation: a step delivered again may write another
    // reply, and an id that is there already keeps its first row.
    let digest = format!("{:x}", Sha256::digest(row.to_string().as_bytes()));
    // Before the reply itself: a step delivered again reads both.
    let kept = session
        .append_custom(
            &record.session_id,
            WRITTEN_ROW,
            row,
            &format!("{entry_id}_written_{}", &digest[..12]),
            Some(&json!({ "turn_id": record.turn_id })),
        )
        .await;
    if let Err(error) = kept {
        tracing::warn!(session_id = %record.session_id, %error, "could not keep a reply as it was written; the model goes on from what is shown");
    }
    shown
}

/// What tells one generation of a reply from another.
fn marks(content: &[ContentBlock]) -> (String, Vec<&str>) {
    let calls = content.iter().filter_map(|block| match block {
        ContentBlock::FunctionCall { id, .. } => Some(id.as_str()),
        _ => None,
    });
    (ContentBlock::join_text(content), calls.collect())
}

/// Put back what the model wrote, for a reader that goes on from it. A row
/// counts only for the reply it was kept for, not for one written over it.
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
            && marks(&message.content) == marks(&row.shown)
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
    content: Vec<ContentBlock>,
    shown: Vec<ContentBlock>,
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
            { "entry_id": "a_written", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "shown": [{ "type": "text", "text": "It is ***." }],
                "content": [{ "type": "text", "text": "It is 42." }] } } },
            // Kept for a reply that another one was written over since.
            { "entry_id": "a_written_2", "custom": { "custom_type": WRITTEN_ROW, "data": {
                "entry_id": "a", "shown": [{ "type": "text", "text": "Earlier." }],
                "content": [{ "type": "text", "text": "Something else." }] } } },
            { "entry_id": "x", "custom": { "custom_type": WRITTEN_ROW, "data": { "entry_id": "u" } } },
        ]))
        .unwrap();
        let texts: Vec<String> = as_written(entries)
            .into_iter()
            .filter_map(|entry| Some(ContentBlock::join_text(entry.message?.content())))
            .collect();
        assert_eq!(texts, ["token?", "It is 42."]);
    }
}

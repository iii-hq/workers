//! What a new Claude Code session has to hear of the conversation it starts
//! in, as the harness renders it (`harness::handoff::render`).
//!
//! A session that starts without a transcript owes them ([`Owed`], saved with
//! the conversation) until its transcript shows a message they came with, and
//! that it stays there: one stopped before an answer does not (`put_back.rs`).
//! A resumed session and a copy have them already.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::chat::CallError;
use crate::cli::config::NAME;
use crate::cli::sess::Sess;
use crate::cli::util::{now_ms, random_hex};
use crate::cli::worker::Worker;

pub(crate) const RENDER_FN: &str = "harness::handoff::render";
const LIMIT_MS: u64 = 10_000;
/// What the harness puts around the earlier messages.
const BLOCK: &str = "<earlier_conversation>";
const CLOSE: &str = "</earlier_conversation>";

/// The earlier messages, not in the session's transcript yet.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owed {
    /// The transcript entry of the session's first message: it has what came
    /// from there on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    /// The message on its way to Claude Code brings them.
    #[serde(default)]
    pub sent: bool,
}

/// The session's transcript shows the message on its way. True when it
/// brought them. Not yet while Claude Code may put it back in its prompt: it
/// takes the message out of the conversation then, and them with it.
pub fn arrived(s: &mut Sess) -> bool {
    let arrived = s.typed.is_none() && s.earlier.take_if(|owed| owed.sent).is_some();
    s.heard |= arrived;
    arrived
}

/// What a turn's report says of them once Claude Code has them.
pub const TAKEN: &str = "taken";

/// What the end of a turn says of them to the harness, which shows in the chat
/// how a handover stands; None when there is nothing to say.
pub fn told(s: &mut Sess) -> Option<&'static str> {
    if std::mem::take(&mut s.heard) {
        return Some(TAKEN);
    }
    s.earlier.is_some().then_some("owed")
}

/// `text` as nothing but text. Claude Code reads a command only at the start of a
/// message, which this is not, but an `@` anywhere: behind a backslash it is text.
/// One behind a letter or a digit is an address (`me@example.com`) and stays.
///
/// And only the harness's own mark, the last one, ends the earlier part. Both are
/// looked for in the text as it is typed, without the characters nobody sees.
fn inert(text: &str) -> String {
    let text = crate::cli::pane::seen(text);
    let end = text.rfind(CLOSE).unwrap_or(text.len());
    let (inside, after) = text.split_at(end);
    // ASCII lower-casing keeps byte offsets.
    let lowered = inside.to_ascii_lowercase();
    let mut unclosed = String::with_capacity(text.len());
    let mut from = 0;
    for (at, _) in lowered.match_indices(&CLOSE[..CLOSE.len() - 1]) {
        unclosed.push_str(&inside[from..at]);
        unclosed.push_str("<\\");
        from = at + 1;
    }
    unclosed.push_str(&inside[from..]);
    unclosed.push_str(after);
    let mut out = String::with_capacity(unclosed.len());
    let mut begins = true;
    for c in unclosed.chars() {
        if c == '@' && begins {
            out.push('\\');
        }
        begins = !c.is_alphanumeric();
        out.push(c);
    }
    out
}

/// Whether `text`, a message as it was typed or as the transcript has it,
/// brings them.
pub fn brings(text: &str) -> bool {
    text.contains(BLOCK)
}

/// The person's prompt of the entry `entry`, typed in the terminal, is the
/// session's first message, if it had none.
pub fn begins_at(s: &mut Sess, entry: &str) {
    if let Some(owed) = &mut s.earlier
        && owed.before.is_none()
        && !entry.is_empty()
    {
        owed.before = Some(entry.to_string());
    }
}

/// Whether Claude Code reads `text` as a command, which it is only as the
/// first thing in a message. A path is none.
fn is_command(text: &str) -> bool {
    let text = text.trim_start();
    let Some(rest) = text.strip_prefix('/') else {
        return text.starts_with(['!', '&']);
    };
    let name = rest.split(char::is_whitespace).next().unwrap_or_default();
    let in_a_name = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.');
    !name.is_empty() && name.chars().all(in_a_name)
}

/// That message never went off.
pub fn not_sent(s: &mut Sess) {
    if let Some(owed) = &mut s.earlier {
        owed.sent = false;
    }
}

/// What the harness answered: the text, none when nothing came before, or
/// why it could not.
fn read(answer: anyhow::Result<Value>) -> Result<Option<String>, String> {
    match answer {
        Ok(Value::Null) => Ok(None),
        Ok(answer) => match answer["text"].as_str() {
            Some(text) => Ok(Some(inert(text))),
            None => Err(format!("unexpected answer: {answer}")),
        },
        Err(error) => Err(format!("{error:#}")),
    }
}

impl Worker {
    /// What goes in front of `text`, the message of the entry `entry`, as
    /// it goes in. None for a command, which is one only because it comes first:
    /// the next message brings the earlier ones. None too, and said in the
    /// Chat, when the harness can't render them: the conversation goes on, and
    /// they stay owed.
    pub(crate) async fn earlier_for(
        self: &Arc<Self>,
        id: &str,
        text: &str,
        entry: Option<&str>,
    ) -> Option<String> {
        let before = self.with(id, |s| {
            let owed = s.earlier.as_mut()?;
            owed.sent = false;
            if owed.before.is_none() {
                owed.before = entry.map(str::to_string);
            }
            owed.before.clone().filter(|_| !is_command(text))
        });
        let before = before.flatten()?;
        let payload = json!({ "session_id": id, "before_entry_id": before });
        let answer = self.call(RENDER_FN, payload, LIMIT_MS).await;
        if let Err(error) = &answer
            && error.downcast_ref::<CallError>().is_some_and(|e| e.missing)
        {
            // Too old for it, or just starting again: they stay owed, and the
            // next message asks once more.
            tracing::debug!(session = %id, "the harness doesn't offer the earlier messages now");
            return None;
        }
        match read(answer) {
            Ok(earlier) => {
                self.with(id, |s| match &earlier {
                    Some(_) => s.earlier.iter_mut().for_each(|owed| owed.sent = true),
                    // None to hear, which is as good as heard.
                    None => s.heard |= s.earlier.take().is_some(),
                });
                earlier
            }
            Err(error) => {
                tracing::warn!(session = %id, %error, "could not render the earlier messages; they stay owed");
                self.say_deferred(id).await;
                None
            }
        }
    }

    /// The message that brought them arrived while the worker was away, in the
    /// transcript lines up to `end` that nobody reads any more.
    pub(crate) fn earlier_while_away(&self, id: &str, end: u64) {
        let offset = self
            .with(id, |s| {
                let owed = s.earlier.as_ref()?;
                owed.sent.then_some(s.offset)
            })
            .flatten();
        let (Some(offset), Some(file)) = (offset, self.jsonl_path(id)) else {
            return;
        };
        if end <= offset {
            return;
        }
        let Ok(bytes) = crate::cli::mirror::read_at(&file, offset, end - offset) else {
            return;
        };
        if String::from_utf8_lossy(&bytes).contains(BLOCK) {
            self.with(id, arrived);
        }
    }

    /// Its reason keeps the notice itself out of what is rendered next time.
    async fn say_deferred(self: &Arc<Self>, id: &str) {
        let message = format!(
            "{NAME} did not get the earlier messages of this conversation this time: they will be sent with the next message."
        );
        let mut payload = json!({
            "session_id": id,
            "entry_id": format!("cc_n_{}_{}", now_ms(), random_hex(3)),
            "custom": {
                "custom_type": "notice",
                "data": { "reason": "context_deferred", "message": message, "tone": "warn" },
            },
        });
        let origin = self.origin_of(id);
        if !origin.is_null() {
            payload["origin"] = origin;
        }
        self.write("session::append", payload).await;
    }
}

#[cfg(test)]
#[path = "earlier_tests.rs"]
mod tests;

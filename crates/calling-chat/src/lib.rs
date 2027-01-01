//! Which chat a function call came from.
//!
//! The harness runs every turn inside W3C baggage carrying `iii.session.id`
//! (`harness/src/functions/turn.rs`), and the engine forwards a caller's
//! baggage to the function it calls. So what an agent opens (a browser tab, a
//! terminal, a panel) can be kept with the agent's chat without the agent
//! naming it. A call the harness makes for a session by itself, as for an
//! agent's observer, names it on the call instead (`harness/src/clients/engine.rs`):
//! its baggage is empty, or of whoever caused the event.
//!
//! A shell command an agent runs has no baggage. Claude Code and Codex have
//! their chat's id in `$III_SESSION_ID` and pass it, and a console page passes
//! its own, both as the function's `conversation_id` input. [`calling_chat`]
//! puts the three in order.
//!
//! A sub-agent and a side chat are part of another chat, the one a person has
//! on screen. [`visible_chat`] finds it.
//!
//! Anybody can send any baggage and any input. The answer decides what is
//! SHOWN with which chat, never what a caller may do.

use serde_json::Value;

/// The baggage key the harness stamps with the session of the running turn.
pub const SESSION_KEY: &str = "iii.session.id";

/// Where the harness names the session on a call it makes for one by itself.
pub const SESSION_STAMP: &str = "__harness_session";

/// What a call says about where it came from. Read the first two off
/// `iii_sdk::current_invocation()` in the handler's own task.
#[derive(Debug, Default, Clone, Copy)]
pub struct Call<'a> {
    /// `metadata[SESSION_STAMP]`.
    pub stamp: Option<&'a str>,
    /// The W3C baggage header.
    pub baggage: Option<&'a str>,
    /// The function's `conversation_id` input.
    pub input: Option<&'a str>,
}

/// The chat a call belongs to: the one the harness made it for, else the turn
/// it came from, else the one its input names.
pub fn calling_chat(call: Call<'_>) -> Option<String> {
    let named = |id: &str| Some(id.trim().to_string()).filter(|id| !id.is_empty());
    call.stamp
        .and_then(named)
        .or_else(|| call.baggage.and_then(session_in))
        .or_else(|| call.input.and_then(named))
}

/// How far up a sub-agent looks for the chat a person sees.
const MAX_PARENTS: usize = 8;

/// The chat a person sees for `session_id`: the one a sub-agent or a side chat
/// is part of, or itself. `lookup` calls `session::get` for an id and returns
/// its answer, `None` when that failed. `None` when the chat is unknown or
/// could not be looked up.
pub async fn visible_chat<F, Fut>(session_id: &str, lookup: F) -> Option<String>
where
    F: Fn(String) -> Fut,
    Fut: Future<Output = Option<Value>>,
{
    let mut chat = session_id.to_string();
    for _ in 0..MAX_PARENTS {
        // An unknown session answers null.
        let session = lookup(chat.clone())
            .await
            .filter(|session| !session.is_null())?;
        match parent_of(&session) {
            Some(parent) => chat = parent,
            None => return Some(chat),
        }
    }
    None
}

/// As session-manager reads it (`session-manager/src/archive.rs`).
fn parent_of(session: &Value) -> Option<String> {
    ["parent_session_id", "side_chat_of"]
        .iter()
        .find_map(|key| {
            session
                .pointer(&format!("/meta/metadata/{key}"))
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
        })
        .map(str::to_string)
}

/// `iii.session.id` in a W3C baggage header (`key=value;prop=x,key2=value2`,
/// values percent-encoded).
fn session_in(header: &str) -> Option<String> {
    header.split(',').find_map(|member| {
        let (key, value) = member.split(';').next()?.split_once('=')?;
        let value = percent_decode(value.trim());
        (key.trim() == SESSION_KEY && !value.is_empty()).then_some(value)
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |at: usize| {
            bytes
                .get(at)
                .and_then(|byte| (*byte as char).to_digit(16))
                .map(|digit| digit as u8)
        };
        if bytes[i] == b'%'
            && let (Some(high), Some(low)) = (hex(i + 1), hex(i + 2))
        {
            out.push(high * 16 + low);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    async fn seen_from(id: &str) -> Option<String> {
        visible_chat(id, |id| async move {
            let metadata = match id.as_str() {
                "chat" => json!({ "parent_session_id": "" }),
                "side" => json!({ "side_chat_of": "chat" }),
                "agent" => json!({ "parent_session_id": "side", "side_chat_of": "other" }),
                "orphan" => json!({ "parent_session_id": "gone" }),
                "loop" => json!({ "parent_session_id": "loop" }),
                "slow" => return None,
                _ => return Some(Value::Null),
            };
            Some(json!({ "meta": { "metadata": metadata } }))
        })
        .await
    }

    #[tokio::test]
    async fn a_sub_agent_and_a_side_chat_are_part_of_the_chat_on_screen() {
        for id in ["chat", "side", "agent"] {
            assert_eq!(seen_from(id).await.as_deref(), Some("chat"), "{id}");
        }
        for id in ["gone", "orphan", "loop", "slow"] {
            assert_eq!(seen_from(id).await, None, "{id}");
        }
    }

    #[test]
    fn the_stamp_wins_over_the_turn_and_the_turn_over_the_input() {
        let turn = Call {
            baggage: Some("iii.message.id=t1,iii.session.id=console-1;p=x,other=2"),
            input: Some(" console-2 "),
            ..Call::default()
        };
        assert_eq!(calling_chat(turn).as_deref(), Some("console-1"));
        let observer = Call {
            stamp: Some("console-0"),
            ..turn
        };
        assert_eq!(calling_chat(observer).as_deref(), Some("console-0"));
        let shell = Call {
            baggage: Some("other=2"),
            ..turn
        };
        assert_eq!(calling_chat(shell).as_deref(), Some("console-2"));
        let nobody = Call {
            stamp: Some(" "),
            baggage: Some("iii.session.id="),
            input: Some(""),
        };
        assert_eq!(calling_chat(nobody), None);
    }

    #[test]
    fn values_are_percent_decoded() {
        let chat = |header| {
            calling_chat(Call {
                baggage: Some(header),
                ..Call::default()
            })
        };
        assert_eq!(chat("iii.session.id=a%3Ab").as_deref(), Some("a:b"));
        assert_eq!(chat("iii.session.id=100%").as_deref(), Some("100%"));
        assert_eq!(chat("iii.session.id=%C3%BC").as_deref(), Some("ü"));
    }
}

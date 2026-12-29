//! `harness::message`: text an agent shows the person in full while its turn
//! still runs.
//!
//! A model's own text before a function call can reach the chat as a short
//! summary or a folded thought; a function's arguments arrive as written. So
//! the text travels as an argument, and this handler stores it as an assistant
//! message of the calling chat: every reader of a transcript (clients, search,
//! hand-off, export) then has it as something the agent said, with no new kind
//! of entry to learn.
//!
//! The message itself carries the mark [`is_sent`] reads: an entry's id changes
//! in a fork, and its `origin` is left out of usage reads.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::clients::SessionClient;
use crate::clients::session::LoadedEntry;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::policy::{CompiledPolicy, is_agent_call_name};
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, FunctionResultMessage};
use crate::types::model::AgentFunction;
use crate::types::turn::TurnRecord;

pub const ID: &str = "harness::message";
pub const MAX_CHARS: usize = 4000;

/// Every chat that may call it pays for these words on every request.
pub const DESC: &str = "Show the user a Markdown message in this chat now, in full and exactly as \
     written. Use it for what they must read before your turn ends: a draft, a code block, what \
     a question refers to. Don't repeat it in your reply.";

const SHOWN: &str = "Shown to the user in full. Don't repeat it in your reply.";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MessageRequest {
    /// Stamped by the harness for an agent call; operators supply it explicitly.
    #[serde(default)]
    pub session_id: String,
    /// Markdown, 1 to 4000 characters, shown exactly as written.
    #[schemars(length(min = 1, max = 4000))]
    pub message: String,
    /// Stamped by the harness, so no part of the contract agents read.
    #[serde(default)]
    #[schemars(skip)]
    pub call_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MessageResponse {
    pub note: String,
}

/// The tool a turn is offered in every exposure mode, also where the person has
/// to say yes to each call, or `None` when its policy refuses the function.
pub fn tool(policy: &CompiledPolicy) -> Option<AgentFunction> {
    policy.offers(ID).then(|| AgentFunction {
        name: ID.to_string(),
        description: DESC.to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "message": { "type": "string", "minLength": 1, "maxLength": MAX_CHARS }
            },
            "required": ["message"]
        }),
        label: None,
        execution_mode: Some("sequential".to_string()),
    })
}

/// `arguments` naming the call they came with, in place of any id they brought.
pub(super) fn with_call_id(mut arguments: Value, call_id: Option<&str>) -> Value {
    if let Some(map) = arguments.as_object_mut() {
        map.remove("call_id");
        if let Some(call_id) = call_id {
            map.insert("call_id".into(), json!(call_id));
        }
    }
    arguments
}

/// The running turn a message belongs to, and who speaks in it.
struct Speaker {
    turn_id: String,
    /// The harness that runs the turn, as its own replies name it; `None` for
    /// iii's agent, whose replies carry no name.
    agent: Option<String>,
    provider: String,
    model: String,
}

pub async fn handle(deps: &Deps, req: MessageRequest) -> Result<MessageResponse, HarnessError> {
    check(&req.message)?;
    let speaker = speaker(deps, &req.session_id).await?;
    let mut message = json!({
        "role": "assistant",
        "content": [ContentBlock::text(&req.message)],
        // The turn goes on after it, as after text beside a call.
        "stop_reason": "function_call",
        "native_stop_reason": ID,
        "model": speaker.model,
        "provider": speaker.provider,
        "timestamp": AgentMessage::now_ms(),
    });
    if let Some(agent) = &speaker.agent {
        message["agent"] = json!(agent);
    }
    // The entry follows the whole reply that made the call: readers put the
    // message where its call was, above a question asked in the same reply.
    let mut origin = json!({ "turn_id": speaker.turn_id });
    if let Some(call_id) = &req.call_id {
        origin["call_id"] = json!(call_id);
    }
    deps.session()
        .await
        .call_raw(
            "session::append",
            json!({
                "session_id": req.session_id,
                "entry_id": entry_id(&speaker.turn_id, &req.message),
                "message": message,
                "origin": origin,
            }),
        )
        .await?;
    Ok(MessageResponse { note: SHOWN.into() })
}

fn check(message: &str) -> Result<(), HarnessError> {
    if message.trim().is_empty() {
        return Err(HarnessError::InvalidRequest("message is empty".into()));
    }
    let length = message.chars().count();
    if length > MAX_CHARS {
        return Err(HarnessError::InvalidRequest(format!(
            "message has {length} characters, at most {MAX_CHARS} are shown in full: shorten it, \
             or send it in parts"
        )));
    }
    Ok(())
}

/// One entry per turn and text. `session::append` keeps the first of two with
/// the same id, so a call delivered twice, or made again after a restart left
/// its result unknown, shows once.
fn entry_id(turn_id: &str, message: &str) -> String {
    let digest = format!("{:x}", Sha256::digest(message.as_bytes()));
    format!("{}{}", entry_prefix(turn_id), &digest[..16])
}

fn entry_prefix(turn_id: &str) -> String {
    format!("e_{turn_id}_message_")
}

async fn speaker(deps: &Deps, session_id: &str) -> Result<Speaker, HarnessError> {
    let timeout_ms = deps.cfg().await.session_timeout_ms;
    let own = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout_ms).await?;
    if let Some(turn) = own.filter(|turn| !turn.status.is_terminal()) {
        return Ok(Speaker {
            turn_id: turn.turn_id,
            agent: None,
            provider: turn.options.provider.unwrap_or_default(),
            model: turn.options.model,
        });
    }
    let foreign = super::ext_turn::get_record(deps, session_id).await?;
    if let Some(turn) = foreign.filter(|turn| !turn.status.is_terminal()) {
        return Ok(Speaker {
            turn_id: turn.turn_id,
            agent: Some(turn.harness),
            provider: turn.provider.unwrap_or_default(),
            model: turn.model.unwrap_or_default(),
        });
    }
    Err(HarnessError::InvalidRequest(format!(
        "no turn is running in session `{session_id}`: a message belongs to a running turn"
    )))
}

/// Whether `message` was sent with this function.
pub fn is_sent(message: &AgentMessage) -> bool {
    matches!(message, AgentMessage::Assistant(m) if m.native_stop_reason.as_deref() == Some(ID))
}

/// Whether a stored call targets this function, by its own name or through the
/// `agent_call` wrapper.
pub fn is_call(function_id: &str, arguments: &Value) -> bool {
    function_id == ID || (is_agent_call_name(function_id) && arguments["function"] == ID)
}

/// Whether `result` answers a call whose message is an entry of its own.
pub fn is_shown(result: &FunctionResultMessage) -> bool {
    result.function_id == ID && !result.is_error
}

/// Whether `turn`, an iii turn, called this function. A checkpoint a restart
/// rebuilt without its function may have been such a call.
pub fn called_in(turn: &TurnRecord) -> bool {
    turn.calls
        .values()
        .any(|call| call.function_id.as_deref().is_none_or(|id| id == ID))
}

/// The messages `turn_id` sent among `entries`, oldest first.
pub fn sent_by(entries: &[LoadedEntry], turn_id: &str) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| {
            entry
                .origin
                .as_ref()
                .is_some_and(|origin| origin["turn_id"] == turn_id)
        })
        .filter_map(|entry| match &entry.message {
            Some(message @ AgentMessage::Assistant(m)) if is_sent(message) => {
                Some(ContentBlock::join_text(&m.content))
            }
            _ => None,
        })
        .collect()
}

/// [`sent_by`] over the stored chat, for a turn that [`called_in`] says may have
/// sent something. Lists the chat without its text first.
pub async fn sent_in_turn(
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
) -> Result<Vec<String>, HarnessError> {
    let own = entry_prefix(turn_id);
    let mut sent = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut payload = json!({
            "session_id": session_id,
            "roles": ["assistant"],
            "content": "usage",
            "limit": 500,
        });
        if let Some(cursor) = &cursor {
            payload["cursor"] = json!(cursor);
        }
        let page = session.call_raw("session::messages", payload).await?;
        let ids = page["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["entry_id"].as_str())
            .filter(|id| id.starts_with(&own));
        for id in ids {
            if let Some(AgentMessage::Assistant(m)) = session.message(session_id, id).await? {
                sent.push(ContentBlock::join_text(&m.content));
            }
        }
        let next = page["next_cursor"].as_str().filter(|next| !next.is_empty());
        if next.is_none() || next == cursor.as_deref() {
            return Ok(sent);
        }
        cursor = next.map(str::to_string);
    }
}

/// A finished turn's `reply` followed by what it sent on the way: the agent is
/// told not to repeat a message, so its reply alone can lack the draft itself.
/// The reply stays first, where a length limit cuts last.
pub fn with_sent(reply: Option<&str>, sent: &[String]) -> String {
    format!(
        "{}\n\nShown in its own chat while it worked:\n\n{}",
        reply.unwrap_or("(no final text)"),
        sent.join("\n\n")
    )
}

#[cfg(test)]
#[path = "message_tests.rs"]
mod tests;

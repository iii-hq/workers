//! Wire surface of the Chat harness's `claude-code::*` functions: each
//! function's id, registration description and request/response schemas,
//! derived like the provider's ([`crate::surface`]) and golden-tested next to
//! them in `tests/schemas.rs`. Keep in lockstep with
//! [`crate::cli::worker`]'s registration.
//!
//! The handlers read their payloads as JSON; these types describe them.
//! None denies unknown fields: the engine adds `_caller_worker_id`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cli::accounts::SessAccount;
use crate::surface::{FunctionSpec, spec};

pub const DESCRIBE_ID: &str = "claude-code::harness::describe";
pub const DESCRIBE_DESC: &str = "Internal: the Claude Code harness's entry in the Chat's harness \
     catalogue (harness::harnesses::list).";

pub const TURN_ID: &str = "claude-code::harness::turn";
pub const TURN_DESC: &str = "Internal: runs one Chat turn in the conversation's Claude Code \
     background session, on the turn's Claude Code account; a retry continues after a failed \
     turn with no new message.";

pub const CANCEL_ID: &str = "claude-code::harness::cancel";
pub const CANCEL_DESC: &str = "Internal: stops the running turn (Escape in the session).";

pub const ANSWER_ID: &str = "claude-code::harness::answer";
pub const ANSWER_DESC: &str =
    "Internal: a question card's answer, back to Claude Code through its hook.";

pub const STEER_ID: &str = "claude-code::harness::steer";
pub const STEER_DESC: &str = "Internal: a message sent while a Chat turn runs, typed into Claude \
     Code at once so its model reads it at its next step (chat-harnesses H24); refused, the \
     harness queues it for after the turn.";

pub const MODELS_ID: &str = "claude-code::harness::models";
pub const MODELS_DESC: &str = "Internal: Claude Code's models and efforts for the Chat's pickers.";

pub const COMMANDS_ID: &str = "claude-code::harness::commands";
pub const COMMANDS_DESC: &str = "Internal: the slash commands the Chat can send to Claude Code \
     (its own that work from the Chat, and the person's skills and commands), names without the \
     slash.";

pub const ON_SESSION_DELETED_ID: &str = "claude-code::on-session-deleted";
pub const ON_SESSION_DELETED_DESC: &str = "Internal: a Chat conversation was deleted \
     (session::on-deleted); stop following it and end its background session.";

pub const SESSIONS_LIST_ID: &str = "claude-code::sessions::list";
pub const SESSIONS_LIST_DESC: &str = "Lists the Chat conversations this worker runs in Claude \
     Code background sessions, with the command to open each in a terminal.";

/// No input.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct NoInput {}

/// The harness's catalogue entry.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Description {
    /// `claude-code`.
    pub id: String,
    pub name: String,
    pub description: String,
    /// The worker that runs it.
    pub worker: String,
    /// `ready`, or `install` while Claude Code is missing or cannot run
    /// background sessions (`detail` says why).
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The mark the apps draw for it.
    pub mark: String,
    pub capabilities: Capabilities,
}

/// What the Chat offers in a `claude-code` conversation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Capabilities {
    pub model: bool,
    pub effort: bool,
    pub attachments: bool,
    pub stop: bool,
    /// `/compact` runs Claude Code's own (`harness.compact`).
    pub compact: bool,
    /// Each turn runs on the conversation's Claude Code account: the stream
    /// proxy signs its requests.
    pub accounts: bool,
    /// `harness::retry` re-runs a failed turn.
    pub retry: bool,
    /// A message sent while a turn runs goes into it
    /// (`claude-code::harness::steer`).
    pub steer: bool,
}

/// One Chat turn, as the harness hands it over.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct TurnRequest {
    pub session_id: String,
    pub turn_id: String,
    /// The conversation's harness (`claude-code`).
    pub harness: String,
    /// The person's message (the transcript's user message); absent on a
    /// retry.
    #[serde(default)]
    pub message: Option<Value>,
    /// The transcript entry of `message`.
    #[serde(default)]
    pub user_entry_id: Option<String>,
    /// Continue after the failed last turn, with no new message
    /// (`harness::retry`).
    #[serde(default)]
    pub retry: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<String>,
    /// The conversation's folder.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The Claude Code account the harness resolved for the turn.
    #[serde(default)]
    pub account: Option<SessAccount>,
}

/// Whether the worker took the turn.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TurnResponse {
    pub accepted: bool,
}

/// A message sent while the turn `turn_id` runs.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SteerRequest {
    pub session_id: String,
    pub turn_id: String,
    /// The conversation's harness (`claude-code`).
    pub harness: String,
    /// The person's message, as a turn gets it (attachments included).
    pub message: Value,
    /// The transcript entry the harness appends for `message` once it is
    /// taken.
    pub user_entry_id: String,
}

/// Whether the message went into the turn.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SteerResponse {
    /// Taken: it is typed into Claude Code now. Otherwise the harness
    /// queues it.
    pub accepted: bool,
    /// Why it was not taken, for the logs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The turn to stop.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CancelRequest {
    pub session_id: String,
    pub turn_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelResponse {
    /// The turn was running and Escape was sent.
    pub cancelling: bool,
}

/// A question card's answer.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerRequest {
    pub session_id: String,
    pub question_id: String,
    /// One answer per question, as the card collected them.
    #[serde(default)]
    pub answers: Option<Vec<Value>>,
    /// An answer written instead of a choice.
    #[serde(default)]
    pub answer_text: Option<String>,
    /// The person closed the card.
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// A card of this worker was waiting for it.
    pub delivered: bool,
}

/// `harness::harnesses::models`' rows: one provider row (`claude-code`,
/// with the person's default model and effort) and its models.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModelList {
    pub providers: Vec<Value>,
    pub models: Vec<Value>,
}

/// The slash commands, names without the slash.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommandList {
    pub commands: Vec<Command>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Command {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_hint: Option<String>,
}

/// The `session::on-deleted` observation: its input and output, each with
/// the deleted conversation's `session_id`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SessionDeleted {
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<Value>,
}

/// The conversations this worker runs.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionList {
    pub sessions: Vec<SessionRow>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SessionRow {
    pub session_id: String,
    /// The conversation's folder.
    pub cwd: String,
    /// Claude Code's background session id.
    pub background_id: Option<String>,
    /// Claude Code's own session id (its transcript).
    pub claude_session_id: Option<String>,
    /// This worker is attached to the session.
    pub running: bool,
    /// The Chat turn running in it.
    pub turn_id: Option<String>,
    /// The command that opens it in a terminal: `claude attach <id>`, after
    /// `env CLAUDE_CONFIG_DIR=<folder>` when it runs in a Claude Code
    /// account's folder (or the harness's `config_dir`).
    pub attach: Option<String>,
}

/// The full catalogue, in registration order.
pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<NoInput, Description>(DESCRIBE_ID, DESCRIBE_DESC),
        spec::<TurnRequest, TurnResponse>(TURN_ID, TURN_DESC),
        spec::<CancelRequest, CancelResponse>(CANCEL_ID, CANCEL_DESC),
        spec::<AnswerRequest, AnswerResponse>(ANSWER_ID, ANSWER_DESC),
        spec::<SteerRequest, SteerResponse>(STEER_ID, STEER_DESC),
        spec::<NoInput, ModelList>(MODELS_ID, MODELS_DESC),
        spec::<NoInput, CommandList>(COMMANDS_ID, COMMANDS_DESC),
        spec::<SessionDeleted, ()>(ON_SESSION_DELETED_ID, ON_SESSION_DELETED_DESC),
        spec::<NoInput, SessionList>(SESSIONS_LIST_ID, SESSIONS_LIST_DESC),
    ]
}

/// The registration of `id`: its description and schemas.
pub fn register_spec(id: &str) -> FunctionSpec {
    catalog()
        .into_iter()
        .find(|spec| spec.function_id == id)
        .unwrap_or_else(|| panic!("{id} is not in the harness's surface"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::config::NS;

    #[test]
    fn every_function_is_in_the_harness_namespace() {
        for spec in catalog() {
            assert!(
                spec.function_id.starts_with(&format!("{NS}::")),
                "{}",
                spec.function_id
            );
        }
    }

    #[test]
    fn a_turn_reads_as_the_harness_sends_it() {
        let turn: TurnRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s1", "turn_id": "t1", "harness": "claude-code", "retry": true,
            "model": "claude-opus-5-5", "account": { "id": "work", "source": "session" },
            "_caller_worker_id": "harness"
        }))
        .unwrap();
        assert!(turn.retry && turn.message.is_none());
        assert_eq!(turn.account.unwrap().id, "work");
    }

    #[test]
    fn a_steer_reads_as_the_harness_sends_it() {
        let steer: SteerRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s1", "turn_id": "t1", "harness": "claude-code",
            "message": { "role": "user", "content": [{ "type": "text", "text": "hi" }] },
            "user_entry_id": "e_1", "_caller_worker_id": "harness"
        }))
        .unwrap();
        assert_eq!(steer.user_entry_id, "e_1");
        assert_eq!(steer.message["content"][0]["text"], "hi");
    }
}

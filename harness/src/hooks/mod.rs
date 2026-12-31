//! The synchronous hook points (harness.md § Hooks), each a private function
//! `harness::hook::on-<point>`; [`HookPoint`] defines them. Siblings observe a
//! hook function with [`HookArgs`]; at each point the harness calls the
//! function with the hook input and awaits it. The function's handler returns
//! the hook input, so its `request_format` and `response_format` are the
//! point's input ([`HookPoint::input_format`]). Its deliver hook runs the
//! chain: the observers whose `sessions` and `functions` globs match the input
//! and whose filters match the call, in priority order, each called through
//! its observer and each seeing the input as mutated by the previous. It
//! returns the merged outcome (veto / hold / mutate,
//! [`runner::HookChainOutcome`]) to the harness.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use iii_sdk::errors::Error;
use iii_sdk::{Call, IIIClient, ObserveRejection, Observer, ObserverHandle, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) mod folder_opened;
pub(crate) mod gate;
pub mod installed;
mod point;
pub use point::{
    HookAnswer, HookPoint, ON_POST_CALL_BATCH_FN, ON_POST_CALL_FN, ON_POST_GENERATE_FN,
    ON_POST_TURN_FN, ON_PRE_CALL_FN, ON_PRE_COMPACT_FN, ON_PRE_GENERATE_FN, ON_PRE_SUBAGENT_FN,
    ON_PRE_TASK_COMPLETE_FN, ON_PRE_TASK_CREATE_FN, ON_PRE_TURN_FN,
};

/// The fields every hook input carries.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HookTurn {
    /// The hook point, as `harness::hooks::list` names it (`pre_turn`).
    pub point: String,
    pub session_id: String,
    pub turn_id: String,
    pub step: u64,
    /// 0 for a top-level turn.
    pub depth: u32,
    /// The turn's `options.metadata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The namespace the harness runs in; a call without a namespace goes there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The id of the agent profile the session runs as (`options.agent`), so
    /// an observer can filter on `input.agent_id`; absent when it runs as none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// `harness::hook::on-pre-turn` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreTurnInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    /// The messages the turn opens with, oldest first: every one nothing has
    /// answered yet, one an earlier turn was refused included until a
    /// compaction summarises it. Empty when a turn continues without a new
    /// one. A message a running turn takes in opens none, so this point does
    /// not see it before the model does.
    #[serde(default)]
    pub prompt: Vec<PromptMessage>,
}

/// One message a turn opens with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptMessage {
    /// Its transcript entry; `session::get-message` reads it in full.
    pub entry_id: String,
    /// Its words, without its files and pictures.
    pub text: String,
    /// The files and pictures that came with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<PromptAttachment>,
    /// Who wrote it, as its writer says: absent on a person's message,
    /// `notification: true` on an observer's. A note, not proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Value>,
}

/// A file or picture of a message, without its bytes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptAttachment {
    /// What `session::get-attachment` reads it by; absent on a picture that is
    /// only in the message (`session::get-message`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The file's name; a picture without a stored file has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub mime: String,
}

/// The files and pictures of a message. A stored picture is there as its file
/// and inline: it counts once, as the file.
fn prompt_attachments(content: &[crate::types::content::ContentBlock]) -> Vec<PromptAttachment> {
    use crate::types::content::ContentBlock::{File, Image};
    let stored = |id: &str| {
        let mut blocks = content.iter();
        blocks.any(|block| matches!(block, File { attachment_id, .. } if attachment_id == id))
    };
    content
        .iter()
        .filter_map(|block| match block {
            File {
                attachment_id,
                name,
                mime,
                ..
            } => Some(PromptAttachment {
                id: Some(attachment_id.clone()),
                name: Some(name.clone()),
                mime: mime.clone(),
            }),
            Image {
                mime,
                attachment_id,
                ..
            } if !attachment_id.as_deref().is_some_and(stored) => Some(PromptAttachment {
                id: attachment_id.clone(),
                name: None,
                mime: mime.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// The messages turn `turn_id` opens with among `entries`, oldest first: the
/// user messages after the last reply or call result. `window` is what the model
/// is shown of them, in its order and from the last compaction on. Nothing is
/// left out by its `origin`, which its writer chose; only what `turn_id` wrote
/// itself is, also a half reply of its own that a redelivered first step finds.
/// A reply that failed, was stopped or was never finished answered nothing,
/// although the model is shown what there is of it; nor did one it is not shown.
pub(crate) fn opening_prompt(
    entries: &[crate::clients::session::LoadedEntry],
    window: &crate::window::Window,
    turn_id: &str,
) -> Vec<PromptMessage> {
    use crate::types::event::StopReason::{Aborted, Error};
    use crate::types::message::AgentMessage;
    let own = format!("e_{turn_id}_");
    // The window's messages have their files rewritten for the model.
    let written: std::collections::HashMap<&str, _> = entries
        .iter()
        .map(|entry| (entry.entry_id.as_str(), entry))
        .collect();
    let mut prompt = Vec::new();
    for (id, _) in &window.candidate {
        let Some(entry) = written.get(id.as_str()).filter(|_| !id.starts_with(&own)) else {
            continue;
        };
        match &entry.message {
            Some(AgentMessage::User(user)) => {
                prompt.push(PromptMessage {
                    entry_id: entry.entry_id.clone(),
                    text: crate::types::attachment_names::words(&user.content),
                    attachments: prompt_attachments(&user.content),
                    origin: entry.origin.clone(),
                });
            }
            Some(AgentMessage::Assistant(reply)) => {
                // One that a crash cut off is still marked as streaming.
                if !reply.streaming && !matches!(reply.stop_reason, Aborted | Error) {
                    prompt.clear();
                }
            }
            Some(AgentMessage::FunctionResult(_)) => prompt.clear(),
            _ => {}
        }
    }
    prompt
}

/// A model as a turn's options name it. Without a `provider` the router picks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelRef {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl ModelRef {
    pub(crate) fn of(options: &crate::types::turn::TurnOptions) -> Self {
        Self::named(&options.model, options.provider.as_deref())
    }

    /// A caller may name both in the model (`provider::model`), with or without
    /// the provider beside it.
    pub(crate) fn named(model: &str, provider: Option<&str>) -> Self {
        let (bare, keyed) = crate::agents::split_catalog_key(model);
        match provider {
            Some(named) if keyed.as_deref() != Some(named) => Self {
                model: model.to_string(),
                provider: Some(named.to_string()),
            },
            _ => Self {
                model: bare,
                provider: keyed,
            },
        }
    }

    /// The switch from this model to the one `to` names, if it is another. The
    /// same model with a provider named on one side only is one: the router
    /// may have picked another provider.
    pub(crate) fn switch_to(self, to: &crate::types::turn::TurnOptions) -> Option<ModelSwitch> {
        let to = Self::of(to);
        (self != to).then_some(ModelSwitch { from: self, to })
    }
}

/// The model a conversation leaves and the one it takes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelSwitch {
    pub from: ModelRef,
    pub to: ModelRef,
}

impl ModelSwitch {
    /// The switch from one turn's options to the next one's, if there is one.
    pub(crate) fn between(
        from: &crate::types::turn::TurnOptions,
        to: &crate::types::turn::TurnOptions,
    ) -> Option<Self> {
        ModelRef::of(from).switch_to(to)
    }
}

/// What a delivery's `pre_model_switch` hook looked at.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum SwitchCheck<'a> {
    /// Any model goes: no observer judges this conversation, or it is new.
    #[default]
    Unwatched,
    /// The one switch it allowed, `None` when the delivery made none.
    Allowed(Option<&'a ModelSwitch>),
}

impl SwitchCheck<'_> {
    /// Whether a seed over a turn with `from` may take the model of `to`. The
    /// conversation can move on between the check and the seed.
    pub(crate) fn covers(
        &self,
        from: &crate::types::turn::TurnOptions,
        to: &crate::types::turn::TurnOptions,
    ) -> bool {
        match self {
            Self::Unwatched => true,
            Self::Allowed(allowed) => {
                let switch = ModelSwitch::between(from, to);
                switch.is_none() || switch.as_ref() == *allowed
            }
        }
    }
}

/// `harness::hook::on-pre-model-switch` and `on-post-model-switch` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ModelSwitchInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub switch: ModelSwitch,
}

/// Who refused a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RefusedBy {
    /// The turn's own function rules: no hook was asked.
    Rule,
    /// An observer of `harness::hook::on-pre-call`, or the limits the
    /// conversation itself has, which are judged with them.
    Hook,
    /// Whoever held the call (`held_by`), such as an approval a person denied.
    Holder,
}

/// Why a call did not run.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallRefusal {
    pub by: RefusedBy,
    /// The hook function that held the call, when its holder refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_by: Option<String>,
    /// What the model reads in place of a result.
    pub reason: String,
}

/// `harness::hook::on-post-call-refused` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallRefusedInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub call: CallInput,
    pub refusal: CallRefusal,
}

/// How a turn that did not complete ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailedOutcome {
    /// It ended on an error.
    Failed,
    /// A person, or whoever called `harness::stop`, ended it.
    Stopped,
}

/// What a turn that did not complete ended on.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FailedTurn {
    pub outcome: FailedOutcome,
    /// In words, as the chat shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// A failure's code, e.g. `llm.usage_limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The failure is temporary: a later message may succeed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<crate::types::turn::TurnFailureDetails>,
    /// Another turn of the conversation follows at once, for a message that
    /// waited.
    pub continues: bool,
}

/// `harness::hook::on-post-turn-failed` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TurnFailedInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub failure: FailedTurn,
}

/// The session that starts.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SessionInput {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The folder the session works in, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_directory: Option<String>,
}

/// `harness::hook::on-post-session-start` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostSessionStartInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub session: SessionInput,
    /// The spawning call, on a sub-agent's turn; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<crate::types::turn::ParentLink>,
    /// The session this turn's session is displayed under; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
}

/// What generation is about to send.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GenerateInput {
    pub system_prompt: String,
    pub messages: Vec<Value>,
    pub model: String,
    pub provider: String,
    pub functions_generation: u64,
    /// The decision tools the model is offered.
    pub tools: Vec<Value>,
    /// The session's function exposure mode.
    pub expose: Value,
}

/// `harness::hook::on-pre-generate` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreGenerateInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub generate: GenerateInput,
    /// The spawning call, on a sub-agent's turn; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<crate::types::turn::ParentLink>,
    /// The session this turn's session is displayed under; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
}

/// The generated assistant message.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GeneratedInput {
    pub message: Value,
}

/// `harness::hook::on-post-generate` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostGenerateInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub generated: GeneratedInput,
}

/// The function call a call hook runs around.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallInput {
    pub id: String,
    pub function_id: String,
    /// The engine namespace the call runs in.
    pub namespace: String,
    /// The namespace this id runs in when a call names none.
    pub implicit_namespace: String,
    pub arguments: Value,
    /// on-pre-call only: the `agent_call` wrapper's display-only
    /// `description` of this call, when the model gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// `harness::hook::on-pre-call` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreCallInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub call: CallInput,
    /// The session has limits of its own (a policy that asks the person):
    /// the harness judges the call by them after these hooks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    /// Set when a released hold resumes the chain after this holder's
    /// target; removed before any target is called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_after: Option<String>,
}

/// What the called function returned.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallResultInput {
    pub function_call_id: String,
    pub function_id: String,
    pub content: Vec<Value>,
    pub is_error: bool,
    pub details: Value,
}

/// `harness::hook::on-post-call` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostCallInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub call: CallInput,
    pub result: CallResultInput,
}

/// One finished call of a model reply.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BatchCall {
    pub id: String,
    pub function_id: String,
    /// The engine namespace the call ran in.
    pub namespace: String,
    /// The arguments as the model wrote them.
    pub arguments: Value,
    pub is_error: bool,
    /// The result as the model reads it.
    pub content: Vec<Value>,
}

/// `harness::hook::on-post-call-batch` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostCallBatchInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub calls: Vec<BatchCall>,
}

/// `harness::hook::on-pre-task-create` and `on-pre-task-complete` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreTaskInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    /// The tasks the call adds, or completes.
    pub tasks: Vec<crate::todo::TodoItem>,
    /// The whole list the call wants to save.
    pub items: Vec<crate::todo::TodoItem>,
}

/// `harness::hook::on-post-turn` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostTurnInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    /// The turn's result, validated by its output contract.
    pub result: Value,
    /// The spawning call, on a sub-agent's turn; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<crate::types::turn::ParentLink>,
    /// The session this turn's session is displayed under; as `harness::on-turn-completed` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
}

/// The sub-agent about to start.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SubagentInput {
    /// Its task, as text.
    pub task: String,
    /// The harness that runs it (`iii`, `claude-code`, …).
    pub harness: String,
    /// The agent profile the caller asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The model the caller asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The session the caller named for it, maybe one that exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The parent's call; absent on a direct spawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub function_call_id: Option<String>,
}

/// `harness::hook::on-pre-subagent` input. The session and the turn are the
/// parent's; a direct spawn names at most the session.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreSubagentInput {
    /// The hook point, as `harness::hooks::list` names it.
    pub point: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// The turn's `options.metadata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The namespace the harness runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The id of the agent profile the parent runs as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub subagent: SubagentInput,
}

/// The compaction about to run.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CompactInput {
    pub compaction_id: String,
    /// What started it. A deny of `limit` is ignored.
    pub trigger: crate::compaction::Trigger,
    /// The model that writes the summary.
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// What the summary was asked to keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// The threshold an automatic compaction crossed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_tokens: Option<u64>,
    /// The whole context's tokens now, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before: Option<u64>,
}

/// `harness::hook::on-pre-compact` input. A compaction belongs to a
/// conversation, not to a turn: the turn's fields are its latest turn's, and
/// absent when it never had one (a fork).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreCompactInput {
    /// The hook point, as `harness::hooks::list` names it.
    pub point: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// The turn's `options.metadata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The namespace the harness runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The id of the agent profile the session runs as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub compact: CompactInput,
}

/// The conversation that wrote a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FileWriter {
    pub session_id: String,
}

/// A file that changed since the agent read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangedFile {
    pub path: String,
    /// The other conversation of this harness that wrote it since; absent when
    /// none is known to have: an editor, a terminal, another program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<FileWriter>,
    /// The file's modification time in unix milliseconds, to the second.
    pub changed_at: i64,
}

/// `harness::hook::on-post-file-change` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileChangeInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub files: Vec<ChangedFile>,
}

/// A conversation's move to another working directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FolderChange {
    /// The folder it left; absent when it had none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The folder it works in now; absent when it has none any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// `harness::hook::on-post-folder-change` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FolderChangeInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub folder: FolderChange,
}

/// The folder a conversation works in for the first time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OpenedFolder {
    pub path: String,
}

/// `harness::hook::on-post-folder-opened` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FolderOpenedInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub folder: OpenedFolder,
}

/// `harness::hook::on-post-install` input: no conversation stands behind it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostInstallInput {
    /// The hook point, as `harness::hooks::list` names it.
    pub point: String,
    /// The namespace the harness runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The `version` of the observer's args.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// False when the target already ran here with another version.
    pub first: bool,
}

/// The text of a reply that is about to be shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShownMessage {
    /// The reply's transcript entry.
    pub entry_id: String,
    pub text: String,
}

/// `harness::hook::on-pre-message-shown` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreMessageShownInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    pub message: ShownMessage,
}

/// The slash command a message starts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlashCommand {
    /// Its name without the slash (`compact`). Not every name is a command
    /// somebody knows: this is what was typed.
    pub name: String,
    /// What was typed after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<String>,
    /// The harness the conversation runs in: `iii`, or the one the message
    /// goes to.
    pub harness: String,
}

impl SlashCommand {
    /// The command `text` starts with. A path of several parts is none, and
    /// neither is a slash before anything but a letter or a digit (`/* x */`).
    pub(crate) fn of(text: &str, harness: &str) -> Option<Self> {
        let rest = text.trim().strip_prefix('/')?;
        let (name, arguments) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if !name.starts_with(char::is_alphanumeric) || name.contains('/') {
            return None;
        }
        let arguments = arguments.trim();
        Some(Self {
            name: name.to_string(),
            arguments: (!arguments.is_empty()).then(|| arguments.to_string()),
            harness: harness.to_string(),
        })
    }
}

/// `harness::hook::on-pre-command` input. A command comes before its turn: the
/// turn's fields are the conversation's latest turn's, and absent when it had
/// none in iii.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreCommandInput {
    /// The hook point, as `harness::hooks::list` names it.
    pub point: String,
    /// Absent when the message opens a new conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// The turn's `options.metadata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The namespace the harness runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The id of the agent profile the message names, or else the latest
    /// turn's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub command: SlashCommand,
}

/// The args of an observer of a `harness::hook::on-<point>` function.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookArgs {
    /// on-pre-call, on-post-call, on-post-call-batch and on-post-call-refused only: called function
    /// id globs to consult on; a batch matches when one of its calls does.
    /// A `<namespace>/<pattern>` entry matches one engine namespace; a bare
    /// pattern matches every namespace. A harness older than this one matches
    /// no call for a `<namespace>/<pattern>` entry and skips the hook; register
    /// one only after a hook input carried `own_namespace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Vec<String>>,
    /// session_id globs this hook applies to (omit = every session).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<String>>,
    /// on-post-turn only: template mode — send THIS argument object to the
    /// target instead of the hook input, with the turn's parsed result
    /// injected at `result_into`. Lets a plain composition function
    /// (`fp::pipe`) validate turns without speaking the hook contract; its
    /// receipt is read as the verdict (`valid`, or `short_circuited`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    /// on-post-turn template mode: JSON pointer where the result lands in
    /// `payload` (default `/value`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_into: Option<String>,
    /// on-post-turn only: custom corrective prompt sent VERBATIM when this
    /// validator denies (replaces the generic "result was not accepted"
    /// wrapper). Placeholders: `{value}` = the validator's measured value
    /// (fp::pipe receipt `value_preview`), `{reason}` = the deny reason.
    /// Validator ERRORS keep the generic text — a task-shaped prompt must
    /// not mask a broken validator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_prompt: Option<String>,
    /// Chain order: ascending, ties broken by target function id (default 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    /// Per-call timeout (default 5000ms, for on-post-install 300000ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Failure policy, `fail_open` or `fail_closed` (default fail_closed for
    /// pre-* and post-turn, fail_open for the other post-*).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<String>,
    /// on-pre-generate only: a static system-prompt contribution. It joins
    /// the prompt before assembly of the turns the observer's `sessions`
    /// globs and filters select, and the observer's target is not called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inject_prompt: Option<String>,
    /// The hook-input fields the target reads, as dotted paths; `[]` after a
    /// name maps over a list (`generate.tools[].name` sends each tool as
    /// `{ name }`). The target gets those plus the envelope (`point`,
    /// `session_id`, `turn_id`, `step`, `depth`, `metadata`, `own_namespace`,
    /// `agent_id`).
    /// Omit to get the whole input. An on-pre-generate input carries the whole
    /// prompt, so a target that reads a few fields of it should list them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
    /// on-post-install only: the version of what the target sets up. The target
    /// runs again when it last finished with another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// The approval worker's pre-call target: a call it may hold must be one it can show.
pub const APPROVAL_GATE_ID: &str = "approval::gate";

/// One observer of a hook point, as the chain runs it.
#[derive(Debug, Clone)]
pub struct HookBinding {
    /// The observer's id: the chain calls its target through it.
    pub observer_id: String,
    /// The observer's target function id: the chain order's tie-break and
    /// the identity a hold names (`held_by`).
    pub target: String,
    pub inject_prompt: Option<String>,
    pub functions: Option<Vec<String>>,
    pub sessions: Option<Vec<String>>,
    pub payload: Option<Value>,
    pub result_into: Option<String>,
    pub retry_prompt: Option<String>,
    pub priority: i64,
    pub timeout_ms: u64,
    pub fail_closed: bool,
    /// The input paths the target reads ([`HookArgs::input`]).
    pub input: Option<Vec<String>>,
    /// What the target sets up ([`HookArgs::version`]).
    pub version: Option<String>,
}

impl HookBinding {
    /// Parse an observer's args for `point`.
    pub fn parse(
        point: HookPoint,
        observer_id: &str,
        target: &str,
        args: &Value,
    ) -> Result<Self, String> {
        let raw = if args.is_null() {
            Value::Object(Default::default())
        } else {
            args.clone()
        };
        let args: HookArgs =
            serde_json::from_value(raw).map_err(|e| format!("invalid hook args: {e}"))?;
        let fail_closed = match args.on_error.as_deref() {
            Some("fail_closed") => true,
            Some("fail_open") => false,
            Some(other) => return Err(format!("invalid on_error `{other}`")),
            None => point.default_fail_closed(),
        };
        Ok(HookBinding {
            observer_id: observer_id.to_string(),
            target: target.to_string(),
            inject_prompt: args.inject_prompt.filter(|prompt| !prompt.is_empty()),
            functions: args.functions,
            // No session to match: a list would keep the target from ever running.
            sessions: args.sessions.filter(|_| point != HookPoint::PostInstall),
            payload: args.payload,
            result_into: args.result_into,
            retry_prompt: args.retry_prompt,
            priority: args.priority.unwrap_or(0),
            timeout_ms: args.timeout_ms.unwrap_or(point.default_timeout_ms()),
            fail_closed,
            input: args.input,
            version: args.version,
        })
    }

    pub fn from_observer(point: HookPoint, obs: &Observer) -> Result<Self, String> {
        Self::parse(point, obs.id(), obs.target(), obs.args_value())
    }

    /// Whether `other` is the same hook: every parsed field but the observer
    /// id is equal.
    fn same_hook(&self, other: &HookBinding) -> bool {
        let HookBinding {
            observer_id: _,
            target,
            inject_prompt,
            functions,
            sessions,
            payload,
            result_into,
            retry_prompt,
            priority,
            timeout_ms,
            fail_closed,
            input,
            version,
        } = self;
        *target == other.target
            && *inject_prompt == other.inject_prompt
            && *functions == other.functions
            && *sessions == other.sessions
            && *payload == other.payload
            && *result_into == other.result_into
            && *retry_prompt == other.retry_prompt
            && *priority == other.priority
            && *timeout_ms == other.timeout_ms
            && *fail_closed == other.fail_closed
            && *input == other.input
            && *version == other.version
    }
}

/// The bindings of `observers`, each given with its observer's filters, with
/// one binding per group of identical observers: the same target, the same
/// parsed binding fields and the same filters. The first of each group is
/// kept. Only static prompt injections collapse this way, so an
/// `inject_prompt` observed twice adds its text once; the hook chain keeps
/// every observer.
pub fn dedupe(observers: Vec<(HookBinding, Value)>) -> Vec<HookBinding> {
    let mut kept: Vec<(HookBinding, Value)> = Vec::with_capacity(observers.len());
    for (binding, filters) in observers {
        let duplicate = kept
            .iter()
            .any(|(seen, seen_filters)| *seen_filters == filters && seen.same_hook(&binding));
        if !duplicate {
            kept.push((binding, filters));
        }
    }
    kept.into_iter().map(|(binding, _)| binding).collect()
}

/// Bindings sorted into chain order: ascending priority, ties by target.
pub fn ordered(mut bindings: Vec<HookBinding>) -> Vec<HookBinding> {
    bindings.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.target.cmp(&b.target))
    });
    bindings
}

/// Whether a pre_generate chain for `session_id` may call Memory's hook, the
/// only reader of recall provenance: an observer targeting it without a static
/// `inject_prompt`, whose `sessions` globs select the session. Filters need the
/// assembled input, so a filtered one counts.
pub(crate) fn pre_generate_calls_memory(bindings: &[HookBinding], session_id: &str) -> bool {
    bindings.iter().any(|binding| {
        binding.target == runner::MEMORY_PRE_GENERATE
            && binding.inject_prompt.is_none()
            && runner::sessions_match(binding, session_id)
    })
}

/// Whether any of `bindings` targets `target_function_id` and consults on
/// calls of `function_id`.
pub fn has_function_binding(
    bindings: &[HookBinding],
    target_function_id: &str,
    function_id: &str,
) -> bool {
    // shortcut: boundary uses the no-namespace route; thread the call namespace if a watch ever registers a qualified filter.
    let namespace = crate::clients::engine::resolve_namespace(function_id, None);
    bindings.iter().any(|binding| {
        binding.target == target_function_id
            && runner::functions_match(binding, &namespace, function_id)
    })
}

/// The hook functions plus the engine handle the harness calls them
/// with. Cloned into [`crate::deps::Deps`].
#[derive(Clone)]
pub struct HookRegistry {
    pub iii: Arc<IIIClient>,
    /// Agent-created post-turn validators: observer id → (owner session,
    /// handle). The `harness::observe` intercept records here so teardown
    /// stays owner-checked.
    /// ponytail: in-memory only — a harness restart forgets the ownership
    /// (the observer is disposed with the old connection; nothing re-creates
    /// it). Persist to state if that bites.
    owned: Arc<Mutex<HashMap<String, (String, ObserverHandle)>>>,
    /// The folder each session's turn last ran the `post_folder_opened` hooks
    /// for: a failed one waits for the next turn, not the next step.
    folders_seen: folder_opened::Seen,
    /// The `post_install` observers still to be asked.
    installs: installed::Waiting,
    /// Memory hook ownership the registry confirmed for a running turn.
    memory_owner: runner::MemoryOwnership,
    /// How long all hooks of one point may take together.
    pub(crate) chain_timeout: std::time::Duration,
    /// What is known of the project's approval gate while it is away.
    pub(crate) gate: Arc<gate::Gate>,
    /// The turns' stop signals ([`crate::deps::Deps::cancels`]): a stopped
    /// turn's call does not wait for the gate.
    pub(crate) cancels: crate::locks::TurnCancels,
}

impl HookRegistry {
    /// Set each hook function's hooks, then register it, and return the
    /// registry.
    pub fn register(iii: &Arc<IIIClient>) -> Self {
        let registry = Self::new(iii.clone());
        for point in HookPoint::all() {
            let id = point.function_id();
            let gate = registry.gate.clone();
            let installs = registry.installs.clone();
            iii.on_observer_added_for(id, move |obs: Observer| {
                let gate = gate.clone();
                let installs = installs.clone();
                async move {
                    let binding = HookBinding::from_observer(point, &obs)
                        .map_err(|message| ObserveRejection::new("CONFIG_ERROR", message))?;
                    if point == HookPoint::PreCall && binding.target == APPROVAL_GATE_ID {
                        gate.added().await;
                    }
                    if point == HookPoint::PostInstall {
                        installs.add(obs);
                    }
                    Ok::<(), ObserveRejection>(())
                }
            });
            iii.on_observation_deliver_for(id, {
                let iii = iii.clone();
                move |call: Call, observers: Vec<Observer>| {
                    let iii = iii.clone();
                    async move { Ok::<Value, Error>(runner::deliver(iii, point, call, observers).await) }
                }
            });
            iii.register_function(
                id,
                RegisterFunction::new(|input: Value| Ok::<Value, Error>(input))
                    .description(point.description())
                    .request_format(point.input_format())
                    .response_format(point.input_format())
                    .args_format::<HookArgs>()
                    .private(),
            );
        }
        tracing::info!("registered the harness::hook::on-* functions");
        registry
    }

    /// A registry over `iii` that registers nothing.
    pub fn new(iii: Arc<IIIClient>) -> Self {
        HookRegistry {
            iii,
            owned: Arc::new(Mutex::new(HashMap::new())),
            folders_seen: Default::default(),
            installs: Default::default(),
            memory_owner: runner::MemoryOwnership::default(),
            chain_timeout: runner::CHAIN_TIMEOUT,
            gate: Arc::new(gate::Gate::new()),
            cancels: crate::locks::TurnCancels::new(),
        }
    }

    /// The active observers of `point`, in chain order. Identical observers
    /// are all kept: each one is a hook of its own.
    pub fn bindings(&self, point: HookPoint) -> Vec<HookBinding> {
        ordered(
            self.iii
                .observers(point.function_id())
                .iter()
                .filter_map(|obs| HookBinding::from_observer(point, obs).ok())
                .collect(),
        )
    }

    /// Whether an observer of `point` judges this session, by its `sessions`
    /// globs. Its filters need the input, so they count as matching.
    pub fn judges(&self, point: HookPoint, session_id: &str) -> bool {
        self.bindings(point)
            .iter()
            .any(|binding| runner::sessions_match(binding, session_id))
    }

    /// Whether no more than one observer judges this session.
    pub(crate) fn judges_alone(&self, point: HookPoint, session_id: &str) -> bool {
        let bindings = self.bindings(point);
        let judging = bindings
            .iter()
            .filter(|binding| runner::sessions_match(binding, session_id));
        judging.count() < 2
    }

    /// Whether an observer that judges this session ([`Self::judges`]) denies
    /// when it cannot be asked.
    pub(crate) fn fails_closed(&self, point: HookPoint, session_id: &str) -> bool {
        self.bindings(point)
            .iter()
            .any(|binding| binding.fail_closed && runner::sessions_match(binding, session_id))
    }

    /// What a delivery to `session_id` may do to its model, after its
    /// `pre_model_switch` hook allowed `allowed`.
    pub(crate) fn switch_check<'a>(
        &self,
        session_id: &str,
        allowed: Option<&'a ModelSwitch>,
    ) -> SwitchCheck<'a> {
        if self.judges(HookPoint::PreModelSwitch, session_id) {
            SwitchCheck::Allowed(allowed)
        } else {
            SwitchCheck::Unwatched
        }
    }

    /// Whether approval-gate's [`APPROVAL_GATE_ID`] observes the pre-call
    /// hook now: the engine runs the approval gate. Read from the observers
    /// the engine last announced, with no round trip.
    pub fn approval_gate_bound(&self) -> bool {
        self.bindings(HookPoint::PreCall)
            .iter()
            .any(|b| b.target == APPROVAL_GATE_ID)
    }

    /// The `on-pre-generate` observers with a static `inject_prompt` that
    /// apply to `input`, in chain order. They are selected as the chain
    /// selects observers: `sessions` globs on `input.session_id`, and the
    /// observer's filters on the call. `input` is the turn's pre_generate
    /// hook input ([`HookRegistry::static_injection_input`]). Identical
    /// observers inject once ([`dedupe`]).
    pub fn static_injections(&self, input: &Value) -> Vec<HookBinding> {
        let call = Call {
            function_id: ON_PRE_GENERATE_FN.to_string(),
            input: input.clone(),
            output: Some(input.clone()),
            ..Call::default()
        };
        let session_id = input
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        ordered(dedupe(
            self.iii
                .observers(ON_PRE_GENERATE_FN)
                .iter()
                .filter(|obs| obs.matches(&call))
                .filter_map(|obs| {
                    HookBinding::from_observer(HookPoint::PreGenerate, obs)
                        .ok()
                        .map(|binding| (binding, obs.filters().clone()))
                })
                .filter(|(binding, _)| {
                    binding.inject_prompt.is_some() && runner::sessions_match(binding, session_id)
                })
                .collect(),
        ))
    }

    /// Record an agent-created post-turn validator; the observer id is what
    /// the agent gets back.
    pub fn record_owned(&self, session_id: &str, handle: ObserverHandle) -> String {
        let id = handle.id().to_string();
        self.owned
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.clone(), (session_id.to_string(), handle));
        id
    }

    /// The session that made post-turn validator `id` and has it still.
    pub(crate) fn owner_of(&self, id: &str) -> Option<String> {
        let owned = self.owned.lock().unwrap_or_else(|p| p.into_inner());
        owned.get(id).map(|(session, _)| session.clone())
    }

    /// Swap in `observe()`'s handle for validator `id` while an agent still
    /// owns it; nothing is observed once it was removed.
    pub fn replace_owned(&self, id: &str, observe: impl FnOnce() -> ObserverHandle) {
        let mut owned = self.owned.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, handle)) = owned.get_mut(id) {
            *handle = observe();
        }
    }

    /// Owner-checked teardown for an agent-created post-turn validator.
    /// `None` = not one of ours (or not this caller's) — fall through to the
    /// binding path.
    pub async fn dispose_owned(&self, id: &str, session_id: &str) -> Option<bool> {
        let handle = {
            let mut owned = self.owned.lock().unwrap_or_else(|p| p.into_inner());
            match owned.get(id) {
                Some((owner, _)) if owner == session_id => {
                    owned.remove(id).map(|(_, handle)| handle)
                }
                _ => None,
            }
        }?;
        if let Err(error) = handle.dispose().await {
            tracing::warn!(observer = %id, %error, "post-turn validator dispose failed");
        }
        Some(true)
    }

    /// Dispose the validators a session still owns; returns how many.
    pub async fn dispose_session(&self, session_id: &str) -> usize {
        let handles: Vec<ObserverHandle> = {
            let mut owned = self.owned.lock().unwrap_or_else(|p| p.into_inner());
            let ids: Vec<String> = owned
                .iter()
                .filter(|(_, (owner, _))| owner == session_id)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| owned.remove(id).map(|(_, handle)| handle))
                .collect()
        };
        let count = handles.len();
        for handle in handles {
            if let Err(error) = handle.dispose().await {
                tracing::warn!(observer = %handle.id(), %error, "post-turn validator dispose failed");
            }
        }
        count
    }

    /// The boundary a call of `target_function_id` runs under. The project's
    /// approval gate counts as watching while it is away, and while it is back
    /// with its watch still to come: a call that waits for the gate is stamped
    /// before the wait.
    pub async fn filesystem_boundary(
        &self,
        target_function_id: &str,
    ) -> crate::filesystem_scope::FilesystemBoundary {
        use crate::filesystem_scope::{FilesystemBoundary, is_stamped_function};
        let watched = filesystem_boundary(&self.bindings(HookPoint::PostCall), target_function_id);
        if watched == FilesystemBoundary::ConfiguredRoots
            && is_stamped_function(target_function_id)
            && Box::pin(self.has_gate()).await
        {
            return FilesystemBoundary::Workspace;
        }
        watched
    }
}

/// The boundary a call of `target_function_id` runs under, given the live
/// post-call observers.
pub fn filesystem_boundary(
    post_call: &[HookBinding],
    target_function_id: &str,
) -> crate::filesystem_scope::FilesystemBoundary {
    // fp::pipe and fp::batch are stamped on behalf of their scoped steps:
    // give them the boundary a direct scoped call would get, or a step
    // would run under a WIDER jail than the same call made directly.
    // shell::exec represents the watch's fixed shell::*/coder::* observer set.
    let target_function_id = if crate::filesystem_scope::carries_scoped_steps(target_function_id) {
        "shell::exec"
    } else {
        target_function_id
    };
    if has_function_binding(
        post_call,
        crate::filesystem_scope::FILESYSTEM_ACCESS_WATCH_ID,
        target_function_id,
    ) {
        crate::filesystem_scope::FilesystemBoundary::Workspace
    } else {
        crate::filesystem_scope::FilesystemBoundary::ConfiguredRoots
    }
}

pub(crate) mod recall;
pub mod runner;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slash_command_is_a_word_and_what_follows_it() {
        let of =
            |text| SlashCommand::of(text, "iii").map(|command| (command.name, command.arguments));
        let command = |name: &str, arguments: Option<&str>| {
            Some((name.to_string(), arguments.map(str::to_string)))
        };
        assert_eq!(of("/compact"), command("compact", None));
        assert_eq!(
            of("  /compact  keep the ids\nand the plan "),
            command("compact", Some("keep the ids\nand the plan"))
        );
        assert_eq!(of("/review\nsrc/a.rs"), command("review", Some("src/a.rs")));
        assert_eq!(of("/plugin:skill"), command("plugin:skill", None));
        for text in [
            "",
            "/",
            "/ compact",
            "/etc/hosts is wrong",
            "//",
            "/* x */",
            "/** x",
            "run /compact",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
    }
    use serde_json::json;

    #[test]
    fn a_provider_named_in_the_model_or_beside_it_is_the_same_model() {
        let options = |model: &str, provider: Option<&str>| {
            let mut options = crate::types::turn::tests::record().options;
            options.model = model.into();
            options.provider = provider.map(str::to_string);
            options
        };
        let forms = [
            options("p::m", None),
            options("p::m", Some("p")),
            options("m", Some("p")),
        ];
        for from in &forms {
            for to in &forms {
                assert_eq!(ModelSwitch::between(from, to), None);
            }
            for other in [
                options("m", None),
                options("m", Some("q")),
                options("n", Some("p")),
                options("p::m", Some("q")),
            ] {
                assert!(ModelSwitch::between(from, &other).is_some(), "{other:?}");
            }
        }
    }

    fn binding(point: HookPoint, id: &str, target: &str, args: Value) -> HookBinding {
        HookBinding::parse(point, id, target, &args).unwrap()
    }

    #[test]
    fn bindings_order_by_priority_then_target() {
        let order: Vec<String> = ordered(vec![
            binding(HookPoint::PreCall, "a", "z::hook", json!({ "priority": 5 })),
            binding(HookPoint::PreCall, "b", "a::hook", json!({ "priority": 5 })),
            binding(HookPoint::PreCall, "c", "m::hook", json!({ "priority": 1 })),
        ])
        .into_iter()
        .map(|b| b.target)
        .collect();
        assert_eq!(order, vec!["m::hook", "a::hook", "z::hook"]);
    }

    #[test]
    fn bindings_keep_identical_observers() {
        let point = HookPoint::PreCall;
        let kept = ordered(vec![
            binding(point, "first", "approval::gate", Value::Null),
            binding(point, "second", "approval::gate", json!({})),
        ]);
        let ids: Vec<&str> = kept.iter().map(|b| b.observer_id.as_str()).collect();
        assert_eq!(ids, vec!["first", "second"]);
    }

    #[test]
    fn dedupe_keeps_one_of_identical_injections() {
        let point = HookPoint::PreGenerate;
        let args = json!({ "inject_prompt": "guidance" });
        let kept = dedupe(vec![
            (
                binding(point, "first", "fp::inject", args.clone()),
                json!({}),
            ),
            (binding(point, "second", "fp::inject", args), json!({})),
        ]);
        let ids: Vec<&str> = kept.iter().map(|b| b.observer_id.as_str()).collect();
        assert_eq!(ids, vec!["first"]);
    }

    #[test]
    fn bindings_keep_observers_with_different_args() {
        let point = HookPoint::PreCall;
        let kept = dedupe(vec![
            (
                binding(
                    point,
                    "shell",
                    "approval::gate",
                    json!({ "functions": ["shell::*"] }),
                ),
                json!({}),
            ),
            (
                binding(
                    point,
                    "fs",
                    "approval::gate",
                    json!({ "functions": ["fs::*"] }),
                ),
                json!({}),
            ),
        ]);
        let ids: Vec<&str> = kept.iter().map(|b| b.observer_id.as_str()).collect();
        assert_eq!(ids, vec!["shell", "fs"]);
    }

    #[test]
    fn bindings_keep_observers_with_different_filters() {
        let point = HookPoint::PreCall;
        let kept = dedupe(vec![
            (
                binding(point, "a", "approval::gate", json!({})),
                json!({ "input.session_id": { "$eq": "a" } }),
            ),
            (
                binding(point, "b", "approval::gate", json!({})),
                json!({ "input.session_id": { "$eq": "b" } }),
            ),
        ]);
        let ids: Vec<&str> = kept.iter().map(|b| b.observer_id.as_str()).collect();
        assert_eq!(ids, vec!["a", "b"]);
    }

    #[test]
    fn static_injection_is_applied_once_for_identical_observers() {
        let point = HookPoint::PreGenerate;
        let args = json!({ "inject_prompt": "guidance" });
        let injections = ordered(dedupe(vec![
            (binding(point, "a", "fp::inject", args.clone()), json!({})),
            (binding(point, "b", "fp::inject", args), json!({})),
        ]));
        assert_eq!(
            runner::with_static_prompts(&injections, Some("base".to_string())).as_deref(),
            Some("base\n\nguidance")
        );
    }

    #[test]
    fn static_prompt_injection_comes_from_the_observer_args() {
        let fp = binding(
            HookPoint::PreGenerate,
            "fp",
            "fp::inject-guidance",
            json!({ "inject_prompt": "fp guidance" }),
        );
        assert_eq!(fp.inject_prompt.as_deref(), Some("fp guidance"));

        let empty = binding(
            HookPoint::PreGenerate,
            "empty",
            "empty::hook",
            json!({ "inject_prompt": "" }),
        );
        assert!(empty.inject_prompt.is_none());
    }

    #[test]
    fn static_prompts_join_in_chain_order() {
        let bindings = ordered(vec![
            binding(
                HookPoint::PreGenerate,
                "b",
                "b::hook",
                json!({ "priority": 2, "inject_prompt": "second" }),
            ),
            binding(
                HookPoint::PreGenerate,
                "a",
                "a::hook",
                json!({ "priority": 1, "inject_prompt": "first" }),
            ),
        ]);
        let base = || Some("base".to_string());
        assert_eq!(runner::with_static_prompts(&[], base()), base());
        assert_eq!(
            runner::with_static_prompts(&bindings, base()).as_deref(),
            Some("base\n\nfirst\n\nsecond")
        );
        assert_eq!(
            runner::with_static_prompts(&bindings, None).as_deref(),
            Some("first\n\nsecond")
        );
    }

    #[test]
    fn filesystem_boundary_tracks_the_live_access_watch_observer() {
        use crate::filesystem_scope::{FILESYSTEM_ACCESS_WATCH_ID, FilesystemBoundary};
        assert_eq!(
            filesystem_boundary(&[], "shell::fs::ls"),
            FilesystemBoundary::ConfiguredRoots
        );
        let watch = vec![binding(
            HookPoint::PostCall,
            "access-watch",
            FILESYSTEM_ACCESS_WATCH_ID,
            json!({ "functions": ["shell::*", "coder::*"] }),
        )];
        assert_eq!(
            filesystem_boundary(&watch, "shell::fs::ls"),
            FilesystemBoundary::Workspace
        );
        assert_eq!(
            filesystem_boundary(&watch, "web::fetch"),
            FilesystemBoundary::ConfiguredRoots
        );
        // watch bound to shell::*/coder::* only — the pipe must still pick up
        // Workspace, or its steps would run under a wider jail than direct calls
        assert_eq!(
            filesystem_boundary(&watch, "fp::pipe"),
            FilesystemBoundary::Workspace
        );
        assert_eq!(
            filesystem_boundary(&watch, "fp::batch"),
            FilesystemBoundary::Workspace
        );
    }

    #[test]
    fn only_a_called_memory_pre_generate_observer_counts_as_called() {
        let point = HookPoint::PreGenerate;
        let memory = "memory::hook::pre-generate";
        let injection = binding(point, "fp", memory, json!({ "inject_prompt": "g" }));
        let scoped = binding(point, "m", memory, json!({ "sessions": ["other-*"] }));
        let other = binding(point, "ade", "ade::mention", json!({}));
        assert!(!pre_generate_calls_memory(&[], "s"));
        assert!(!pre_generate_calls_memory(
            &[injection, scoped.clone(), other],
            "s"
        ));
        assert!(pre_generate_calls_memory(&[scoped], "other-1"));
    }

    #[test]
    fn on_error_default_depends_on_point() {
        assert!(binding(HookPoint::PreCall, "a", "h", json!({})).fail_closed);
        assert!(!binding(HookPoint::PostCall, "a", "h", json!({})).fail_closed);
        assert!(binding(HookPoint::PostTurn, "a", "h", json!({})).fail_closed);
    }

    fn opens_with(
        entries: &[crate::clients::session::LoadedEntry],
        window_start: usize,
        turn_id: &str,
    ) -> Value {
        let window =
            crate::window::build("s", entries, window_start, &Default::default(), None, None);
        serde_json::to_value(opening_prompt(entries, &window, turn_id)).unwrap()
    }

    // Prevents: a hook that judges other messages than the model will read.
    #[test]
    fn a_turn_opens_with_what_the_model_is_shown() {
        let entry = |value: Value| -> crate::clients::session::LoadedEntry {
            serde_json::from_value(value).unwrap()
        };
        let user = |id: &str| {
            entry(
                json!({ "entry_id": id, "message": { "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": id }] } }),
            )
        };
        let reply = |id: &str, stop: crate::types::event::StopReason, streaming: bool| {
            let mut reply = crate::types::message::empty_assistant("p", "m");
            reply.streaming = streaming;
            reply.content = vec![crate::types::content::ContentBlock::text("half or whole")];
            reply.stop_reason = stop;
            let message = crate::types::message::AgentMessage::Assistant(reply);
            entry(json!({ "entry_id": id, "message": message }))
        };
        let ids = |prompt: Value| -> Vec<String> {
            let prompt = prompt.as_array().unwrap().iter();
            prompt
                .map(|m| m["entry_id"].as_str().unwrap().into())
                .collect()
        };
        use crate::types::event::StopReason::{Aborted, End, Error};

        // e_2 came while the reply was written, which never saw it.
        let order = json!({ "entry_id": "e_o", "custom": { "custom_type": crate::window::MESSAGE_ORDER,
            "data": { "after": "e_a", "moved": ["e_2"] } } });
        let late = [
            user("e_1"),
            user("e_2"),
            reply("e_a", End, false),
            entry(order),
            user("e_3"),
        ];
        assert_eq!(ids(opens_with(&late, 0, "t")), ["e_2", "e_3"]);

        for (stop, streaming, opens) in [
            (End, false, vec!["e_2"]),
            (End, true, vec!["e_1", "e_2"]),
            (Aborted, false, vec!["e_1", "e_2"]),
            (Error, false, vec!["e_1", "e_2"]),
        ] {
            let entries = [user("e_1"), reply("e_a", stop, streaming), user("e_2")];
            assert_eq!(
                ids(opens_with(&entries, 0, "t")),
                opens,
                "{stop:?} {streaming}"
            );
        }

        // A compaction summarised e_1; the whole transcript was read.
        assert_eq!(
            ids(opens_with(&[user("e_1"), user("e_2")], 1, "t")),
            ["e_2"]
        );
    }

    #[test]
    fn a_turn_opens_with_the_messages_nothing_answered_yet() {
        let entry = |value: Value| -> crate::clients::session::LoadedEntry {
            serde_json::from_value(value).unwrap()
        };
        let user = |id: &str, text: &str, origin: Value| {
            entry(json!({ "entry_id": id, "origin": origin, "message": {
                "role": "user", "timestamp": 1, "content": [{ "type": "text", "text": text }] } }))
        };
        let blank = crate::types::message::empty_assistant("p", "m");
        let mut reply = blank.clone();
        reply.content = vec![crate::types::content::ContentBlock::text("done")];
        let blank = crate::types::message::AgentMessage::Assistant(blank);
        let reply = crate::types::message::AgentMessage::Assistant(reply);
        let entries = [
            user("e_1", "answered", Value::Null),
            entry(json!({ "entry_id": "e_t_0_0_assistant", "message": reply })),
            user("e_2", "refused before", Value::Null),
            // A generation that failed before it wrote anything.
            entry(json!({ "entry_id": "e_t_1_0_assistant", "message": blank })),
            user(
                "e_t_1_skills",
                "skills changed",
                json!({ "turn_id": "t_1" }),
            ),
            entry(
                json!({ "entry_id": "e_t_1_error", "custom": { "custom_type": "error", "data": {} } }),
            ),
            user("e_3", "a timer fired", json!({ "notification": true })),
            user("e_t_2_skills", "the turn's own", Value::Null),
            // The half reply of a first step that is delivered again.
            entry(json!({ "entry_id": "e_t_2_0_assistant", "message": reply })),
        ];
        assert_eq!(
            opens_with(&entries, 0, "t_2"),
            json!([
                { "entry_id": "e_2", "text": "refused before" },
                { "entry_id": "e_t_1_skills", "text": "skills changed", "origin": { "turn_id": "t_1" } },
                { "entry_id": "e_3", "text": "a timer fired", "origin": { "notification": true } },
            ])
        );
        assert_eq!(opens_with(&entries[..2], 0, "t_2"), json!([]));
    }

    #[test]
    fn a_prompt_names_its_files_and_pictures_once_each() {
        let entry = json!({ "entry_id": "e_1", "message": {
            "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "Summarise @attachment(id=\"a_1\")" },
                { "type": "file", "attachment_id": "a_1", "name": "report.pdf",
                  "mime": "application/pdf", "size": 9 },
                { "type": "file", "attachment_id": "a_2", "name": "gate.png",
                  "mime": "image/png", "size": 9 },
                { "type": "image", "mime": "image/png", "data": "QQ==", "attachment_id": "a_2" },
                { "type": "image", "mime": "image/jpeg", "data": "QQ==" },
            ] } });
        let entries = [serde_json::from_value(entry).unwrap()];
        assert_eq!(
            opens_with(&entries, 0, "t_1"),
            json!([{ "entry_id": "e_1", "text": "Summarise report.pdf", "attachments": [
                { "id": "a_1", "name": "report.pdf", "mime": "application/pdf" },
                { "id": "a_2", "name": "gate.png", "mime": "image/png" },
                { "mime": "image/jpeg" },
            ] }])
        );
    }

    #[test]
    fn invalid_args_are_rejected() {
        assert!(
            HookBinding::parse(
                HookPoint::PreTurn,
                "a",
                "h",
                &json!({ "on_error": "maybe" })
            )
            .is_err()
        );
        assert!(
            HookBinding::parse(HookPoint::PreTurn, "a", "h", &json!({ "prority": 1 })).is_err(),
            "a typo in the args is refused, never silently ignored"
        );
        assert!(HookBinding::parse(HookPoint::PreTurn, "a", "h", &Value::Null).is_ok());
    }
}

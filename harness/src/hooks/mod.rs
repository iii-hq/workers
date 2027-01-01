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

use crate::types::turn::TurnStatus;

pub mod foreign;
pub(crate) mod gate;
mod point;
pub(crate) mod prompt_note;
pub use point::{
    HookAnswer, HookPoint, ON_POST_CALL_FN, ON_POST_GENERATE_FN, ON_POST_TURN_FN, ON_PRE_CALL_FN,
    ON_PRE_GENERATE_FN, ON_PRE_PROMPT_FN, ON_PRE_TURN_FN,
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
}

/// `harness::hook::on-pre-prompt` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PrePromptInput {
    /// The hook point, as `harness::hooks::list` names it (`pre_prompt`).
    pub point: String,
    /// The harness that runs the chat (`claude-code`).
    pub harness: String,
    pub session_id: String,
    pub turn_id: String,
    /// `{ fs_scope: { root } }`: the folder the turn runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// The namespace the harness runs in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_namespace: Option<String>,
    /// The session of the iii agent that started the chat as its sub-agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The chat's turn before this one. When it did not complete, its agent
    /// may never have got its message, nor what hooks said with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_turn: Option<PreviousTurn>,
    /// The message the turn opens with.
    pub prompt: Vec<PromptMessage>,
}

/// How a chat's turn ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreviousTurn {
    pub turn_id: String,
    /// `completed`, `cancelled` or `failed`.
    pub status: TurnStatus,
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

/// The turn a function call belongs to, in an iii chat or another harness's.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CallTurn {
    /// The hook point, as `harness::hooks::list` names it (`pre_call`).
    pub point: String,
    /// The harness that runs the chat (`claude-code`); absent in iii's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    pub session_id: String,
    pub turn_id: String,
    /// Absent in another harness's chat, which counts none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    /// 0 for a top-level turn. Absent in another harness's chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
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

/// `harness::hook::on-pre-call` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreCallInput {
    #[serde(flatten)]
    pub turn: CallTurn,
    pub call: CallInput,
    /// The session has limits of its own (a policy that asks the person):
    /// the harness judges the call by them after these hooks.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    /// The agent's own sub-agent that makes the call, in another harness's
    /// chat: `{ id, name? }`. `session_id` stays the chat's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<Value>,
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
    pub turn: CallTurn,
    pub call: CallInput,
    pub result: CallResultInput,
    /// The agent's own sub-agent that made the call, in another harness's
    /// chat: `{ id, name? }`. `session_id` stays the chat's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent: Option<Value>,
}

/// `harness::hook::on-post-turn` input.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PostTurnInput {
    #[serde(flatten)]
    pub turn: HookTurn,
    /// The turn's result, validated by its output contract.
    pub result: Value,
}

/// The args of an observer of a `harness::hook::on-<point>` function.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HookArgs {
    /// on-pre-call / on-post-call only: called function id globs to consult on.
    /// A `<namespace>/<pattern>` entry matches one engine namespace; a bare
    /// pattern matches every namespace. A harness older than this one matches
    /// no call for a `<namespace>/<pattern>` entry and skips the hook; register
    /// one only after a hook input carried `own_namespace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<Vec<String>>,
    /// session_id globs this hook applies to (omit = every session).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<Vec<String>>,
    /// on-pre-call, on-post-call and on-pre-prompt: globs of the harnesses whose chats this
    /// hook applies to, ids of `harness::harnesses::list` (`iii`,
    /// `claude-code`, `*`). Omit for iii's own chats alone, on on-pre-prompt
    /// for every other harness's. That list says under `hooks` what a hook can
    /// do in each. A harness older than this one refuses the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harnesses: Option<Vec<String>>,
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
    /// Per-call timeout (default 5000ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Failure policy, `fail_open` or `fail_closed` (default fail_closed for
    /// pre-* and post-turn, fail_open for the other post-*). on-pre-prompt
    /// always goes on.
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
    /// `session_id`, `turn_id`, `harness`, `step`, `depth`, `metadata`,
    /// `own_namespace`, `agent_id`).
    /// Omit to get the whole input. An on-pre-generate input carries the whole
    /// prompt, so a target that reads a few fields of it should list them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Vec<String>>,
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
    /// The harnesses it is asked for ([`HookBinding::covers`]).
    pub harnesses: Option<Vec<String>>,
    pub payload: Option<Value>,
    pub result_into: Option<String>,
    pub retry_prompt: Option<String>,
    pub priority: i64,
    pub timeout_ms: u64,
    pub fail_closed: bool,
    /// The input paths the target reads ([`HookArgs::input`]).
    pub input: Option<Vec<String>>,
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
            // It holds nothing back: a hook set like that would seem to.
            Some("fail_closed") if point == HookPoint::PrePrompt => {
                return Err(format!(
                    "{} stops no message, so it takes no `on_error: \"fail_closed\"`; leave it out, \
                     or say `fail_open`",
                    point.function_id()
                ));
            }
            Some("fail_closed") => true,
            Some("fail_open") => false,
            Some(other) => return Err(format!("invalid on_error `{other}`")),
            None => point.default_fail_closed(),
        };
        foreign::check_harnesses(point, args.harnesses.as_deref())?;
        Ok(HookBinding {
            observer_id: observer_id.to_string(),
            target: target.to_string(),
            inject_prompt: args.inject_prompt.filter(|prompt| !prompt.is_empty()),
            functions: args.functions,
            sessions: args.sessions,
            // on-pre-prompt is for other harnesses' chats alone.
            harnesses: args
                .harnesses
                .filter(|names| !names.is_empty())
                .or_else(|| (point == HookPoint::PrePrompt).then(|| vec!["*".to_string()])),
            payload: args.payload,
            result_into: args.result_into,
            retry_prompt: args.retry_prompt,
            priority: args.priority.unwrap_or(0),
            timeout_ms: args.timeout_ms.unwrap_or(5_000),
            fail_closed,
            input: args.input,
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
            harnesses,
            payload,
            result_into,
            retry_prompt,
            priority,
            timeout_ms,
            fail_closed,
            input,
        } = self;
        *target == other.target
            && *inject_prompt == other.inject_prompt
            && *functions == other.functions
            && *sessions == other.sessions
            && *harnesses == other.harnesses
            && *payload == other.payload
            && *result_into == other.result_into
            && *retry_prompt == other.retry_prompt
            && *priority == other.priority
            && *timeout_ms == other.timeout_ms
            && *fail_closed == other.fail_closed
            && *input == other.input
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
    /// Memory hook ownership the registry confirmed for a running turn.
    memory_owner: runner::MemoryOwnership,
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
            iii.on_observer_added_for(id, move |obs: Observer| {
                let gate = gate.clone();
                async move {
                    let binding = HookBinding::from_observer(point, &obs)
                        .map_err(|message| ObserveRejection::new("CONFIG_ERROR", message))?;
                    if point == HookPoint::PreCall && binding.is_own_gate() {
                        gate.added().await;
                    }
                    Ok(())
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
            memory_owner: runner::MemoryOwnership::default(),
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

    /// Whether anybody observes `point`.
    pub(crate) fn judged(&self, point: HookPoint) -> bool {
        self.iii.is_observed(point.function_id())
    }

    /// The observers of `point` asked for iii's own chats: one that names only
    /// other harnesses says nothing about a call here.
    pub(crate) fn own_bindings(&self, point: HookPoint) -> Vec<HookBinding> {
        let mut bindings = self.bindings(point);
        bindings.retain(|binding| binding.covers(crate::functions::harnesses::III));
        bindings
    }

    /// Whether approval-gate's [`APPROVAL_GATE_ID`] observes the pre-call
    /// hook now: the engine runs the approval gate. Read from the observers
    /// the engine last announced, with no round trip.
    pub fn approval_gate_bound(&self) -> bool {
        self.own_bindings(HookPoint::PreCall)
            .iter()
            .any(HookBinding::is_own_gate)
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
        let watched =
            filesystem_boundary(&self.own_bindings(HookPoint::PostCall), target_function_id);
        if watched == FilesystemBoundary::ConfiguredRoots
            && is_stamped_function(target_function_id)
            && crate::stack::boxed(|| self.has_gate()).await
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
    use serde_json::json;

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

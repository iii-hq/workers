//! `harness::send` — the entry point: ensure the session, persist the incoming
//! user message, and CAS-seed the first turn step (or merge into a running
//! turn). Returns fast (harness.md § `harness::send`).

use std::collections::BTreeMap;

use futures_util::future::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calling_chat::Sender;
use crate::clients::session::MetaPatch;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::held_queue::{HeldFor, Release};
use crate::ids;
use crate::policy;
use crate::private_form::{Held, NOBODY, Reader};
use crate::prompt::{self, SystemPromptStrategy};
use crate::side_chat::HELD_TO_READS;
use crate::stack::boxed;
use crate::turn_loop;
use crate::types::attachment_names::words;
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, UserMessage, UserRoleTag};
use crate::types::model::{Model, ProviderDefaults, ThinkingLevel};
use crate::types::output::OutputContract;
use crate::types::turn::{
    FunctionContractLedgerEntry, FunctionPolicy, Hold, IdemRecord, ParentLink, ResponseLanguage,
    SkillContext, TurnOptions, TurnRecord, TurnStatus,
};

/// `message` is either a plain string (sugar for a user text message) or a
/// full `AgentMessage` (`user` or `custom` role — `normalize_message` rejects
/// the rest).
///
/// The advertised schema is `string` only: the structured arm stays an
/// undocumented compatibility path for programmatic callers (the console
/// sends `role: user` messages carrying `#file(...)` blocks). Deriving
/// `JsonSchema` here would drag the whole transcript type tree — fourteen
/// definitions, half of them shapes the runtime refuses — into every request
/// schema that names this type (MOT-4640).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageInput {
    Text(String),
    Message(Box<AgentMessage>),
}

impl JsonSchema for MessageInput {
    fn schema_name() -> String {
        "MessageInput".into()
    }

    fn is_referenceable() -> bool {
        false
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        String::json_schema(generator)
    }
}

impl From<String> for MessageInput {
    fn from(text: String) -> Self {
        MessageInput::Text(text)
    }
}

/// Per-send options frozen onto the turn record (harness.md § `harness::send`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SendOptions {
    /// Refuse a missing session and never ensure/create it. Durable ask
    /// delivery uses this so an answer cannot resurrect a deleted session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require_existing_session: bool,
    /// Hold this message when the harness starts again, or the person stops
    /// with `harness::stop_and_hold`, while it still waits in the queue:
    /// `harness::resume_queued` or the person's next message releases it. For
    /// a client that shows held messages (`harness::status` →
    /// `queued[].held`). Only for a person's own message, not one said aloud.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_on_restart: bool,
    /// While a turn runs, wait for its end instead of joining it: the message gets a turn
    /// of its own, and `harness::send_queued` sends it at once after all. In an idle
    /// session it changes nothing. Implies `hold_on_restart`. Only for a person's own
    /// message, not one said aloud.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_turn: bool,
    /// The model, provider, effort and provider options of this send are what the
    /// conversation is set to, not picked for this message. While it waits for a turn of
    /// its own, `harness::repick_queued` puts what is picked since in their place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub model_follows: bool,
    /// Explicit continuation of a user entry on this session's active path.
    /// Resolved and bounded by Harness; never inferred from message text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation_entry_id: Option<String>,
    /// Directory agent profile id (`directory::agents::*`) replacing the
    /// built-in identity; new sessions only, refused with a prompt field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
    /// How `system_prompt` combines with the built-in prompt; omitting both
    /// prompt fields on an existing session inherits the prior prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_strategy: Option<SystemPromptStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_turns: Option<u32>,
    /// Per-generation output-token ceiling forwarded to the router.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// Hard input-plus-output token budget for the complete root-and-subagent
    /// session tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u64>,
    /// Hard USD budget for the complete root-and-subagent session tree.
    /// Every model used by the tree must advertise catalog pricing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_cost_usd: Option<f64>,
    /// Reserved for the workflow worker: join this session tree to a run's
    /// shared budget ledger, created by its first join with these limits.
    /// Any other caller is refused. Fixed by the first send that names one
    /// (a session whose turn finished without one may join); a later send
    /// omits it and inherits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_ledger: Option<crate::types::turn::BudgetLedger>,
    /// Omitting both reasoning fields on an existing session inherits the
    /// prior turn's; naming either resolves fresh (`provider_options: {}`
    /// resets to the provider default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    /// Provider-native per-call options, namespaced by provider id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>,
    /// Ask the harness to pick the effort from the model's catalog row
    /// instead of naming one: `lowest` is the model's lowest reasoning effort
    /// (never `off`), or the provider default when the model offers no effort
    /// choices. Exclusive with `thinking_level` and `provider_options`; the
    /// choice is returned as `reasoning` on the send response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ReasoningPreset>,
    /// The turn's deliverable; default `{ type: "text" }`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<OutputContract>,
    /// Fail-closed dispatch policy; omitted means deny all on a new session
    /// and inherit on an existing one (`{ allow: [] }` strips explicitly).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
    /// Exact skill ids advertised to the model; omitted or empty means all on
    /// a new session (existing: omitted inherits, empty resets).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    /// Tracing passthrough.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Per-turn override of the validation-retry budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_validation_retries: Option<u32>,
    /// Run this request in parallel (chat-ux W3.5): the turn's first step
    /// asks the agent to split it into the parts it names, one sub-agent
    /// each (a `parallel-request` notice). Ignored on a session that may not
    /// start sub-agents, and on `/compact`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel: Option<bool>,
    /// The message was said aloud and its reply will be read aloud. In a side
    /// chat a notice asks for a short reply that names file and line;
    /// anywhere else it changes nothing. Such a message never answers a
    /// question of the agent: that takes a tap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<crate::side_chat::voice::SpokenMessage>,
    /// Only in a side chat of another harness's conversation: the person's
    /// yes to the provider whose model consults that conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consult: Option<crate::side_chat::consult::ConsultOptions>,
    /// Nobody sits in front of this message, as with a schedule's: a turn that
    /// answers it and fails at the provider's usage limit goes on by itself, and so
    /// does one that got no answer because the provider is away or wants a new
    /// sign-in, unless it had written something. `harness::status` says so meanwhile
    /// (`waiting_for_limit`, `waiting_for_provider`). Not for a later message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_on: Option<bool>,
    /// Only with a `/compact` message: compact even when the conversation
    /// still fits, keeping only the last exchange verbatim. Ignored on a
    /// prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<bool>,
}

/// Session create/ensure options applied when this send creates the session.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SessionInit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Session kind stored on creation: `user` (default), `automation` or
    /// `e2e`. Opaque to the harness; validated by session-manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SendRequest {
    /// Omit to create a new session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The incoming user message text.
    pub message: MessageInput,
    /// Required on a new session unless `options.agent` supplies a model;
    /// an existing session inherits its last turn's model when omitted. The
    /// `id` of a row of `harness::harnesses::models`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The model's group: the `provider` of its `harness::harnesses::models`
    /// row. Omit to let the model id pick it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Webhook dedupe: a repeated key returns the original `{session_id,
    /// turn_id}` and appends nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Applied when this send creates/ensures the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionInit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub options: Option<SendOptions>,
    /// The harness that runs the conversation (`harness::harnesses::list`).
    /// Omit it to run in the session's own harness, else in `iii`, this
    /// worker's own loop; only `harness::switch` moves a conversation to
    /// another harness. Another described harness runs in its worker, which
    /// writes the replies. Refused with `unsupported_harness` when nobody
    /// describes the id, `harness_unavailable` when its worker is not running,
    /// `harness_mismatch` when the session runs in another harness, and
    /// `unsupported_by_harness` for `/compact` on a harness whose
    /// capabilities do not name `compact` (one that does gets the command as
    /// its turn's message).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
}

/// An effort the harness resolves from the model's catalog row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningPreset {
    Lowest,
}

/// What a `reasoning` preset resolved to for this send. `reasoning_effort`
/// is the provider-native effort (the catalog's own string); both fields are
/// absent when the model offers no effort choices and the provider decides.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResolvedReasoning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// The model's lowest reasoning effort. A catalog effort list is in
/// ascending order, so its first entry other than `none` wins; a model that
/// only says it can reason takes the lowest shared level, `minimal`; anything
/// else gets no effort at all.
fn lowest_reasoning(model: &Model) -> ResolvedReasoning {
    let native = model
        .reasoning_efforts
        .iter()
        .flatten()
        .map(|effort| effort.effort.trim())
        .find(|effort| !effort.is_empty() && *effort != "none" && *effort != "off");
    match native {
        Some(effort) => ResolvedReasoning {
            thinking_level: serde_json::from_value(Value::String(effort.to_lowercase())).ok(),
            reasoning_effort: Some(effort.to_string()),
        },
        None if model.supports_thinking == Some(true)
            && model.reasoning_efforts.as_ref().is_none_or(Vec::is_empty) =>
        {
            ResolvedReasoning {
                thinking_level: Some(ThinkingLevel::Minimal),
                reasoning_effort: None,
            }
        }
        None => ResolvedReasoning::default(),
    }
}

/// Provider-option keys that carry reasoning. Every other key (`speed`,
/// `prompt_cache_key`, ...) is an independent knob that rides alongside.
const REASONING_OPTION_KEYS: &[&str] = &["reasoning_effort", "thinking"];

/// True when some provider's options name a native reasoning setting.
fn names_native_reasoning(provider_options: Option<&BTreeMap<String, Value>>) -> bool {
    provider_options.into_iter().flatten().any(|(_, options)| {
        REASONING_OPTION_KEYS
            .iter()
            .any(|key| options.get(key).is_some())
    })
}

/// Apply a resolved preset to the turn's reasoning fields: the native effort
/// rides under the model's provider, exactly as an explicit send would.
/// Merged into the provider's options so independent knobs sent with the
/// preset (`speed`) survive; an effort-less preset clears only the reasoning
/// keys.
fn apply_resolved_reasoning(
    options: &mut TurnOptions,
    provider: &str,
    resolved: &ResolvedReasoning,
) {
    options.thinking_level = resolved.thinking_level;
    let mut map = options.provider_options.take().unwrap_or_default();
    for value in map.values_mut().filter_map(Value::as_object_mut) {
        for key in REASONING_OPTION_KEYS {
            value.remove(*key);
        }
    }
    if let Some(effort) = &resolved.reasoning_effort {
        let entry = map
            .entry(provider.to_string())
            .or_insert_with(|| serde_json::json!({}));
        if !entry.is_object() {
            *entry = serde_json::json!({});
        }
        entry["reasoning_effort"] = Value::String(effort.clone());
    }
    map.retain(|_, value| value.as_object().is_none_or(|object| !object.is_empty()));
    options.provider_options = (!map.is_empty()).then_some(map);
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SendResponse {
    pub session_id: String,
    pub turn_id: String,
    pub accepted: bool,
    /// True when folded into an in-flight turn (steering).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<bool>,
    /// True when the message was queued while a step was streaming; it lands
    /// in the transcript when the stream ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    /// True when `idempotency_key` matched an earlier send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deduplicated: Option<bool>,
    /// What `options.reasoning` resolved to; absent when the send named none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ResolvedReasoning>,
    /// Set when the message was the `/compact` command: nothing was appended
    /// and no turn ran. The compaction runs in the background; its start and
    /// outcome reach every client through the transcript and
    /// `harness::on-compaction`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<CompactionStarted>,
    /// Set when the message was the `/clear` command, and no turn ran: true
    /// when a fresh session began, false when nothing was said since the last
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleared: Option<bool>,
}

/// What a `/compact` send started.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CompactionStarted {
    pub compaction_id: String,
    /// The transcript row its start notice takes (the `idempotency_key`'s
    /// `e_idem_` id when the send carried one).
    pub entry_id: String,
}

/// The shared result of starting (or merging) a turn.
pub struct StartOutcome {
    pub session_id: String,
    pub turn_id: String,
    pub merged: bool,
    pub queued: bool,
    pub deduplicated: bool,
    /// What `options.reasoning` resolved to, when the send named a preset.
    pub reasoning: Option<ResolvedReasoning>,
}

impl StartOutcome {
    /// The answer to a send that was already taken in.
    pub(crate) fn deduplicated(first: &IdemRecord) -> Self {
        Self {
            session_id: first.session_id.clone(),
            turn_id: first.turn_id.clone(),
            merged: false,
            queued: false,
            deduplicated: true,
            reasoning: None,
        }
    }
}

pub async fn handle(deps: &Deps, req: SendRequest) -> Result<SendResponse, HarnessError> {
    let direct = DeliveryChannel::Direct;
    // Boxed, as below: a send's future is deep, and callers wrap this one.
    boxed(|| handle_with_delivery_lock(deps, req, false, direct, None, false, None, None)).await
}

/// The registered `harness::send`: [`handle`], then a person's message
/// settles the open cards of the iii model it answers
/// ([`crate::ask_store::settle_by_message`]), in the background: the send's
/// result and latency never depend on the ask store. Every client answers
/// such a card with an ordinary send of its `Header: answer` lines, the way
/// the card's function result tells the agent its answer arrives. Which sends
/// are a person's: [`is_person`].
pub async fn handle_call(deps: &Deps, req: SendRequest) -> Result<SendResponse, HarnessError> {
    Ok(send_and_settle(deps, req).await?.0)
}

/// [`handle_call`], with the handle of the settle it started (tests await it).
pub(crate) async fn send_and_settle(
    deps: &Deps,
    req: SendRequest,
) -> Result<(SendResponse, Option<tokio::task::JoinHandle<()>>), HarnessError> {
    let sent_at = AgentMessage::now_ms();
    let person = is_person(iii_sdk::current_invocation().as_ref(), &req);
    // Before anything is awaited: a stop pressed after it comes later, however
    // long the send takes to start its turn.
    let written_at = person.then(|| deps.cancels.tick(None));
    let answer = person_text(person, &req);
    let after_turn = req
        .options
        .as_ref()
        .is_some_and(|options| options.after_turn);
    let sender = crate::calling_chat::current(deps, req.session_id.as_deref()).await;
    // Boxed: a send's future is deep, and this one wraps it.
    let response = boxed(|| {
        handle_with_delivery_lock(
            deps,
            req,
            false,
            DeliveryChannel::Direct,
            None,
            false,
            written_at,
            sender,
        )
    })
    .await?;
    // What waits for the end of the turn is about what comes then, not the open question.
    let answer = answer.filter(|_| !(after_turn && response.queued == Some(true)));
    let settle = answer.map(|text| {
        let (deps, session_id) = (deps.clone(), response.session_id.clone());
        let known = response.deduplicated.is_some();
        tokio::spawn(async move {
            if !known {
                crate::ask_store::note_message(&deps, &session_id, sent_at, &text).await;
                return;
            }
            // A deduplicated retry answers nothing itself, and a card asked
            // since is not its own. But the harness may have died before the
            // first send settled its card: look for that one, as at boot.
            let only = std::collections::BTreeSet::from([session_id]);
            if let Err(error) = crate::ask_store::heal_answered(&deps, Some(&only)).await {
                tracing::warn!(%error, "could not check the cards a repeated message answered");
            }
        })
    });
    Ok((response, settle))
}

/// The workers of this repository that send into conversations on their
/// own, with an idempotency key: none of their sends is a person's answer.
/// The engine names the calling connection's worker (`caller.worker_name`),
/// which a caller cannot set. Person relays send keyed too and are not here:
/// `slack` and `telegram-bot` (people's messages; Slack's bot messages are
/// dropped), `harness-tui` (a person's terminal client) and
/// `provider-claude-code` (prompts typed in a Claude Code terminal, into its
/// own sessions, which hold no card of the iii model).
pub(crate) const AUTOMATED_SENDERS: [&str; 12] = [
    // A surface action, as a custom row (never text).
    "a2ui",
    // Another agent's task (`<ns>::task`).
    "acp-client",
    // Notes that wait on a canvas: its reminder, and a hand-off.
    "canvas",
    // Guest code: an agent could answer its own card.
    "code-runner",
    // The writer's summaries and the controller's status prompts.
    "control-plane",
    // Evaluation runs.
    "eval",
    // A hand-off into a chat.
    "iii-cloud",
    // A board card's dispatch.
    "kanban",
    // What a message in a queue calls: it doesn't say who queued it, and guest code can.
    "queue",
    "security-scan",
    // Investigations.
    "sentinel",
    // Workflow nodes and their corrections.
    "workflow",
];

/// Whether a send is a person's own message to an existing session
/// ([`written_by_a_person`]): not `/compact`.
fn is_person(ctx: Option<&iii_sdk::InvocationCtx>, req: &SendRequest) -> bool {
    written_by_a_person(ctx, req) && req.session_id.is_some() && command_of(req).is_none()
}

/// Whether a person wrote a send's message. A person's client always sends with an
/// `idempotency_key` (the apps, the ADE, the terminal client), so a send
/// without one is no person's: the iii CLI or a script an agent runs, or a
/// worker it triggers (a nested call carries no session stamp). Nor is an
/// observer's activation, a call an agent made (its harness stamps the
/// session it calls for: a send to another session, a child's report, a
/// binding's notification), a send of an [`AUTOMATED_SENDERS`] worker, or a
/// custom row.
fn written_by_a_person(ctx: Option<&iii_sdk::InvocationCtx>, req: &SendRequest) -> bool {
    let automated = ctx.is_some_and(is_automated);
    let written = match &req.message {
        MessageInput::Text(_) => true,
        MessageInput::Message(message) => matches!(message.as_ref(), AgentMessage::User(_)),
    };
    !automated && written && req.idempotency_key.is_some()
}

/// An agent's call, an observer's, or one of an [`AUTOMATED_SENDERS`] worker.
fn is_automated(ctx: &iii_sdk::InvocationCtx) -> bool {
    for_a_session(ctx) || called_by(ctx, &AUTOMATED_SENDERS)
}

/// What a person writes with. The engine says who calls, and a caller that is
/// not here is a worker like any other: what it says is cut ([`typed`]).
const PERSONS_CLIENTS: [&str; 4] = ["provider-claude-code", "slack", "telegram-bot", "voice"];
/// The same, by how their names begin: each window has one of its own. The
/// last is a page in a browser, as the ADE is.
const PERSONS_WINDOWS: [&str; 5] = [
    "ide-android-",
    "ide-apple-",
    "iii-desktop-",
    "harness-tui-",
    "browser:",
];

/// Whether a person typed or said this message, so that it is theirs to say
/// whatever they like. By who sends it alone: a worker that tries again sends
/// with an `idempotency_key` too, and quotes what it was given.
fn typed(ctx: Option<&iii_sdk::InvocationCtx>, req: &SendRequest) -> bool {
    let client = ctx
        .and_then(|ctx| ctx.caller.as_ref())
        .and_then(|caller| caller.worker_name.as_deref())
        .is_some_and(|name| {
            PERSONS_CLIENTS.contains(&name)
                || PERSONS_WINDOWS
                    .iter()
                    .any(|window| name.starts_with(window))
        });
    client && written_by_a_person(ctx, req)
}

/// The text of a person's message that may answer a card, `None` when it has
/// none (attachments only), is `/clear`, or was said aloud (`options.voice`): a
/// card takes a tap, never a voice.
fn person_text(person: bool, req: &SendRequest) -> Option<String> {
    let text = (person && !spoken(req) && !is_clear(req)).then(|| message_text(&req.message))?;
    (!text.is_empty()).then_some(text)
}

/// Trusted in-process ask delivery. Reserved keys never cross the public
/// `harness::send` boundary, so an agent cannot pre-empt a person's answer.
pub(crate) async fn handle_ask(
    deps: &Deps,
    req: SendRequest,
) -> Result<SendResponse, HarnessError> {
    if !req
        .idempotency_key
        .as_deref()
        .is_some_and(is_ask_idempotency_key)
    {
        return Err(HarnessError::InvalidRequest(
            "internal ask delivery requires an ask: or ask-expiry: idempotency key".into(),
        ));
    }
    // Boxed, as in `send_and_settle`: an ask's delivery wraps this future in four more.
    let direct = DeliveryChannel::Direct;
    boxed(|| handle_with_delivery_lock(deps, req, false, direct, None, true, None, None)).await
}

/// Trusted in-process entry from the invocation chokepoint. Lock ownership is
/// derived from its caller and never deserialized from the send request.
pub(crate) async fn handle_from_invoke(
    deps: &Deps,
    req: SendRequest,
    caller_session_id: &str,
    caller_holds_session_lock: bool,
    sender: Option<Sender>,
) -> Result<SendResponse, HarnessError> {
    let caller_holds_target_session_lock = caller_holds_target_session_lock(
        caller_session_id,
        req.session_id.as_deref(),
        caller_holds_session_lock,
    );
    // Boxed: the turn loop's own future is around this one.
    boxed(|| {
        handle_with_delivery_lock(
            deps,
            req,
            caller_holds_target_session_lock,
            DeliveryChannel::InvokedAgent,
            Some(caller_session_id),
            false,
            None,
            sender,
        )
    })
    .await
}

/// `asked_by`: the conversation whose agent sends, where the caller knows it.
#[allow(clippy::too_many_arguments)]
async fn handle_with_delivery_lock(
    deps: &Deps,
    mut req: SendRequest,
    caller_holds_target_session_lock: bool,
    channel: DeliveryChannel,
    asked_by: Option<&str>,
    allow_reserved_idempotency_key: bool,
    written_at: Option<i64>,
    sender: Option<Sender>,
) -> Result<SendResponse, HarnessError> {
    if !allow_reserved_idempotency_key
        && req
            .idempotency_key
            .as_deref()
            .is_some_and(is_ask_idempotency_key)
    {
        return Err(HarnessError::InvalidRequest(
            "ask: and ask-expiry: idempotency keys are reserved for harness ask delivery".into(),
        ));
    }
    // Written, not spoken, by a person.
    let writes = written_at.is_some() && !spoken(&req);
    if let Some(options) = req.options.as_mut() {
        options.hold_on_restart &= writes;
        options.after_turn &= writes;
        // It has waited long by the time the harness starts again.
        options.hold_on_restart |= options.after_turn;
    }
    // A program that asks for structured output isn't holding a conversation.
    let named_after_send = !req
        .options
        .as_ref()
        .and_then(|options| options.output.as_ref())
        .is_some_and(OutputContract::is_json);
    // A worker's message, or a script's, can quote what no conversation may
    // hold. What a person wrote is theirs, and what the agent wrote it knew.
    let a_workers = channel == DeliveryChannel::Direct
        && !allow_reserved_idempotency_key
        && !typed(iii_sdk::current_invocation().as_ref(), &req);
    let through = a_workers.then(sent_for).flatten();
    let asked_by = asked_by.or(through.as_deref());
    // A schedule's, a script's: nobody can say for which conversation.
    let asked_by = asked_by.or(a_workers.then_some(NOBODY));
    if let (true, Some(by)) = (a_workers, asked_by) {
        let to = req.session_id.clone();
        let reader = Reader::sent(to.as_deref(), by);
        req.message = without_private_values(deps, reader, req.message).await?;
    }
    if asks_the_person(&req) && made_by_an_agent(channel) {
        return Err(HarnessError::rejected(
            "limits_not_yours",
            "What a conversation asks the person about is set by the person, not by an agent: \
             send without `functions.ask` and `functions.ask_each`.",
            Value::Null,
        ));
    }
    if compacts(&req) && may_be_an_agents(channel) {
        return Err(HarnessError::rejected(
            "compact_not_yours",
            "`/compact` is the person's command: an agent, a script or a queued message does \
             not send it. Ask the person to send it.",
            Value::Null,
        ));
    }
    let (route, stored) =
        super::harnesses::resolve_route(deps, req.harness.as_deref(), req.session_id.as_deref())
            .await?;
    if let super::harnesses::Route::Foreign(target) = route {
        // A harness that takes `/compact` gets it as its turn's message: its
        // agent compacts its own conversation.
        if spoken(&req)
            && message_text(&req.message).starts_with(crate::delegation::COMMAND_PREFIXES)
        {
            return Err(HarnessError::rejected(
                "spoken_command",
                format!(
                    "Words said aloud are never a command, and {} would read these as one.",
                    target.name
                ),
                serde_json::json!({ "harness": target.harness }),
            ));
        }
        // Never passed on: the agent would start a session the chat doesn't
        // follow.
        if is_clear(&req) {
            return clear(
                deps,
                req,
                Some(&target),
                caller_holds_target_session_lock,
                written_at,
                sender,
            )
            .await;
        }
        if !target.compact && compact_command(&req.message).is_some() {
            return Err(no_compaction(&target));
        }
        let text = message_text(&req.message);
        let entry_id = req.idempotency_key.as_deref().map(ids::idem_user_entry_id);
        // Said aloud it answers no card there either.
        let person = channel == DeliveryChannel::Direct
            && !spoken(&req)
            && written_by_a_person(iii_sdk::current_invocation().as_ref(), &req);
        let response = boxed(|| {
            super::ext_turn::send(
                deps, req, target, stored, person, written_at, asked_by, sender,
            )
        })
        .await?;
        // Read now: the Stop it was sent before may have come meanwhile.
        let arrives_held =
            entry_id.is_some_and(|id| deps.expected_held.has(&response.session_id, &id));
        // One message per turn there: what was held follows the new one. When that waits, what
        // goes on with it was let go before it.
        if let Some(at) = written_at.filter(|_| writes && !arrives_held)
            && response.deduplicated.is_none()
            && response.queued.is_none()
        {
            let session_id = &response.session_id;
            if let Err(error) = crate::held_queue::follow(deps, session_id, &text, at).await {
                tracing::warn!(session_id, %error, "could not release the held messages");
            }
        }
        if named_after_send {
            crate::titles::after_send(deps, &response.session_id);
        }
        return Ok(response);
    }
    if is_clear(&req) {
        return boxed(|| {
            clear(
                deps,
                req,
                None,
                caller_holds_target_session_lock,
                written_at,
                sender,
            )
        })
        .await;
    }
    if let Some(command) = command_of(&req) {
        return boxed(|| {
            start_compaction(
                deps,
                req,
                command,
                caller_holds_target_session_lock,
                written_at,
                sender,
            )
        })
        .await;
    }
    let out = boxed(|| {
        start_with_delivery_lock(
            deps,
            req,
            caller_holds_target_session_lock,
            channel,
            asked_by,
            written_at,
            sender.as_ref(),
        )
    })
    .await?;
    if named_after_send {
        crate::titles::after_send(deps, &out.session_id);
    }
    Ok(SendResponse {
        session_id: out.session_id,
        turn_id: out.turn_id,
        accepted: true,
        merged: out.merged.then_some(true),
        queued: out.queued.then_some(true),
        deduplicated: out.deduplicated.then_some(true),
        reasoning: out.reasoning,
        compaction: None,
        cleared: None,
    })
}

fn no_compaction(target: &super::harnesses::ForeignTarget) -> HarnessError {
    HarnessError::rejected(
        "unsupported_by_harness",
        format!("{} does not support /compact.", target.name),
        json!({ "harness": target.harness, "what": "compact" }),
    )
}

/// What a worker sends, without private values. When it cannot be said that
/// there is none in it, the send is refused: its sender would hear that it was
/// taken in, and the agent would read why it was held back in place of its
/// task.
async fn without_private_values(
    deps: &Deps,
    reader: Reader<'_>,
    message: MessageInput,
) -> Result<MessageInput, HarnessError> {
    use crate::private_form::{checked_message, clean_value};
    let checked = match message {
        MessageInput::Text(text) => match clean_value(deps, reader, Value::String(text)).await {
            Ok(Value::String(text)) => Ok(MessageInput::Text(text)),
            Ok(_) => Err(Held::Unchecked),
            Err(held) => Err(held),
        },
        MessageInput::Message(message) => checked_message(deps, reader, *message)
            .await
            .map(|message| MessageInput::Message(Box::new(message))),
    };
    checked.map_err(not_taken_in)
}

/// What the sender of a message that is held back hears.
pub(crate) fn not_taken_in(held: Held) -> HarnessError {
    match held {
        Held::Unchecked => HarnessError::Dependency(
            "the message was not taken in: a person gave this engine a private value, and \
             `secrets`, which cuts such values out of what workers send, does not answer. Send \
             it again later."
                .into(),
        ),
        Held::Late => HarnessError::Dependency(
            "the message was not taken in: it could not be checked for private values in time. \
             Send it again, or a shorter one."
                .into(),
        ),
        Held::Guesses | Held::Again => HarnessError::rejected(
            "message_held_back",
            "The message was not taken in: it has a person's private value in it, among others \
             like it or once more after several. Send it without them.",
            Value::Null,
        ),
    }
}

/// The conversation that a worker's send comes from: stamped by the harness, or
/// in the baggage of the call that it is a part of. A schedule has neither, nor
/// has a script of `code-runner`.
pub(crate) fn sent_for() -> Option<String> {
    use iii_helpers::observability::opentelemetry::{Context, baggage::BaggageExt as _};
    let ctx = iii_sdk::current_invocation()?;
    let stamped = (ctx.metadata.as_ref())
        .and_then(|metadata| metadata.get(crate::clients::engine::SESSION_STAMP))
        .and_then(Value::as_str)
        .map(str::to_owned);
    stamped.or_else(|| {
        let context = Context::current();
        let session = context.baggage().get("iii.session.id")?.to_string();
        (!session.is_empty()).then_some(session)
    })
}

/// The send brings a policy that asks, which replaces the one its session has.
fn asks_the_person(req: &SendRequest) -> bool {
    let functions = req.options.as_ref().and_then(|o| o.functions.as_ref());
    functions.is_some_and(FunctionPolicy::asks)
}

/// An agent's call, or an observer's: the harness says which session either
/// is for.
fn made_by_an_agent(channel: DeliveryChannel) -> bool {
    channel != DeliveryChannel::Direct
        || iii_sdk::current_invocation().is_some_and(|ctx| for_a_session(&ctx))
}

/// [`made_by_an_agent`], or by a worker that doesn't say for whom: code-runner
/// calls for its scripts, which can queue a call as well.
fn may_be_an_agents(channel: DeliveryChannel) -> bool {
    made_by_an_agent(channel)
        || iii_sdk::current_invocation()
            .is_some_and(|ctx| called_by(&ctx, &["code-runner", "queue"]))
}

fn called_by(ctx: &iii_sdk::InvocationCtx, workers: &[&str]) -> bool {
    let caller = ctx.caller.as_ref();
    caller
        .and_then(|caller| caller.worker_name.as_deref())
        .is_some_and(|worker| workers.contains(&worker))
}

/// The call was made for a session: an observer's activation, or stamped by
/// the harness that made it for an agent.
fn for_a_session(ctx: &iii_sdk::InvocationCtx) -> bool {
    ctx.activation.is_some()
        || ctx
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get(crate::clients::engine::SESSION_STAMP))
            .is_some()
}

fn is_ask_idempotency_key(key: &str) -> bool {
    key.starts_with("ask:") || key.starts_with("ask-expiry:")
}

/// The text a person typed, as the `command` row keeps it.
fn message_text(message: &MessageInput) -> String {
    match message {
        MessageInput::Text(text) => text.trim().to_string(),
        MessageInput::Message(message) => match message.as_ref() {
            AgentMessage::User(user) => words(&user.content).trim().to_string(),
            _ => String::new(),
        },
    }
}

/// The `/compact` command, whatever client typed it.
fn compact_command(message: &MessageInput) -> Option<crate::compaction::Command> {
    match message {
        MessageInput::Text(text) => crate::compaction::parse(text),
        MessageInput::Message(message) => crate::compaction::parse_message(message),
    }
}

/// The message was said aloud (`options.voice`).
fn spoken(req: &SendRequest) -> bool {
    req.options.as_ref().is_some_and(|o| o.voice.is_some())
}

/// The command a send is. Words said aloud are none: nobody says a command on
/// purpose, and a television might.
fn command_of(req: &SendRequest) -> Option<crate::compaction::Command> {
    compact_command(&req.message).filter(|_| !spoken(req))
}

/// The message's words are `/clear` and nothing else: whether it carries no
/// file either.
fn clear_command(message: &MessageInput) -> Option<bool> {
    let bare = match message {
        MessageInput::Text(_) => true,
        MessageInput::Message(message) => match message.as_ref() {
            AgentMessage::User(user) => user
                .content
                .iter()
                .all(|block| matches!(block, ContentBlock::Text { .. })),
            _ => return None,
        },
    };
    crate::fresh::is_command(&message_text(message)).then_some(bare)
}

fn is_clear(req: &SendRequest) -> bool {
    !spoken(req) && clear_command(&req.message).is_some()
}

/// Why nobody but a person gets a chat cleared: the command is never passed on as words
/// either.
fn only_a_person_clears(session_id: &str) -> HarnessError {
    let message = "Only a person's own message clears a chat: /clear, sent in the chat itself.";
    crate::fresh::refused(session_id, "not_a_person", message)
}

/// `/clear` is a command, not a prompt: the next turn starts a fresh session
/// ([`crate::fresh`]). `target`: the agent worker that runs the chat. While
/// the chat works or messages wait it takes its place in the queue
/// ([`crate::stands_alone`]). A box made in its own frame, as in [`crate::held_queue`]:
/// a send runs deep in a turn's stack. `written_at`: only a person's message has one
/// ([`handle_call`]).
fn clear<'a>(
    deps: &'a Deps,
    req: SendRequest,
    target: Option<&'a super::harnesses::ForeignTarget>,
    caller_holds_session_lock: bool,
    written_at: Option<i64>,
    sender: Option<Sender>,
) -> BoxFuture<'a, Result<SendResponse, HarnessError>> {
    Box::pin(async move {
        let session_id = req.session_id.clone().ok_or_else(|| {
            HarnessError::InvalidRequest(
                "nothing to clear: /clear needs an existing session (`session_id`)".into(),
            )
        })?;
        if written_at.is_none() {
            return Err(only_a_person_clears(&session_id));
        }
        if clear_command(&req.message) == Some(false) {
            let message = "/clear takes no files. Remove them, or write what to do with them.";
            return Err(crate::fresh::refused(&session_id, "has_files", message));
        }
        if let Some(target) = target {
            crate::fresh::can_let_go(&session_id, target)?;
        }
        let line_id = req
            .idempotency_key
            .as_deref()
            .map(ids::idem_user_entry_id)
            .unwrap_or_else(ids::line_entry_id);
        let queued = queue_command(
            deps,
            &req,
            target,
            caller_holds_session_lock,
            (written_at, sender),
            &line_id,
            crate::stands_alone::Alone::CLEAR,
        );
        if let Some(response) = Box::pin(queued).await? {
            return Ok(response);
        }
        let _guard = delivery_guard(&deps.locks, &session_id, caller_holds_session_lock).await;
        let _clearing = deps.clearing.enter(&session_id);
        let timeout = deps.cfg().await.session_timeout_ms;
        let answer = |turn_id: String| super::ext_turn::accepted(session_id.clone(), turn_id);
        if let Some(key) = &req.idempotency_key
            && let Some(first) = crate::state::get_idem(&deps.iii, key, timeout).await?
        {
            validate_idempotency_session(&first, Some(&session_id))?;
            return Ok(SendResponse {
                deduplicated: Some(true),
                ..answer(first.turn_id)
            });
        }
        super::delete_session_tree::ensure_live(deps, &session_id).await?;
        // A switch may have moved the chat since its route was read.
        if let Some(stored) = deps.session().await.stored(&session_id).await? {
            let runs_in = stored
                .harness
                .as_deref()
                .filter(|harness| !harness.is_empty());
            super::harnesses::check_session_harness(
                Some(target.map_or(super::harnesses::III, |target| &target.harness)),
                &session_id,
                runs_in.unwrap_or(super::harnesses::III),
            )?;
        }
        let (turn_id, running) = last_turn(deps, &session_id, target)
            .await?
            .map_or((None, false), |last| (Some(last.turn_id), last.running));
        let refuse =
            |reason: &str, message: &str| Err(crate::fresh::refused(&session_id, reason, message));
        if running || deps.arriving.contains(&session_id) {
            let message =
                "This chat is still working. Wait for the turn to end or stop it, then clear.";
            return refuse("turn_running", message);
        }
        if !crate::state::list_queued(&deps.iii, &session_id, timeout)
            .await?
            .is_empty()
        {
            let message = "Messages wait in this chat. Send or remove them, then clear.";
            return refuse("queued_messages", message);
        }
        let turn_id = turn_id.unwrap_or_else(|| line_id.clone());
        // A retry whose first send drew its line but not its idempotency record.
        if req.idempotency_key.is_some()
            && deps
                .session()
                .await
                .entry(&session_id, &line_id)
                .await?
                .is_some()
        {
            remember_command(deps, &req, &session_id, &turn_id, &line_id).await;
            return Ok(SendResponse {
                deduplicated: Some(true),
                cleared: Some(true),
                ..answer(turn_id)
            });
        }
        // Held to the end: the summary of one that ran meanwhile would land
        // behind the line and bring the old session back.
        let Some(_compacting) = deps.compactions.begin(&session_id, &line_id) else {
            let message = "This chat is being compacted. Wait until that is done, then clear.";
            return refuse("compacting", message);
        };
        let cleared = crate::fresh::begin(deps, &session_id, target, &line_id, true).await?;
        remember_command(deps, &req, &session_id, &turn_id, &line_id).await;
        Ok(SendResponse {
            cleared: Some(cleared),
            ..answer(turn_id)
        })
    })
}

/// The session's last turn, in whichever harness.
struct LastTurn {
    turn_id: String,
    /// It still runs, or owes something it goes on with.
    running: bool,
    /// Of iii's own loop: when it was stopped.
    stopped_at: Option<i64>,
}

async fn last_turn(
    deps: &Deps,
    session_id: &str,
    target: Option<&super::harnesses::ForeignTarget>,
) -> Result<Option<LastTurn>, HarnessError> {
    if target.is_some() {
        let turn = super::ext_turn::get_record(deps, session_id).await?;
        return Ok(turn.map(|turn| LastTurn {
            running: turn.status == TurnStatus::Running,
            turn_id: turn.turn_id,
            stopped_at: None,
        }));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    // One that still owes its end goes on after a restart.
    Ok(turn.map(|turn| {
        let ended = turn.status.is_terminal() && !turn.continues && !turn.owes_completion;
        LastTurn {
            turn_id: turn.turn_id,
            running: !ended,
            stopped_at: turn.stopped_at,
        }
    }))
}

/// A `/clear` or `/compact` while the chat works: it goes to the end of the queue, and waits
/// for the person when anything there does. `/clear` also while messages wait in an idle
/// chat: those belong to the old session, and a compaction is in nobody's way. `None`:
/// nothing to wait for, or this send was seen before, which the caller answers. No session
/// lock before it stands in the queue: a turn holds that as long as its functions run.
async fn queue_command(
    deps: &Deps,
    req: &SendRequest,
    target: Option<&super::harnesses::ForeignTarget>,
    caller_holds_session_lock: bool,
    (written_at, sender): (Option<i64>, Option<Sender>),
    line_id: &str,
    command: crate::stands_alone::Alone,
) -> Result<Option<SendResponse>, HarnessError> {
    let session_id = req.session_id.as_deref().unwrap_or_default();
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(last) = last_turn(deps, session_id, target).await? else {
        return Ok(None);
    };
    // Sent before a Stop that held the queue: it joins it, whether a turn runs or not.
    let expected_held = || {
        deps.expected_held.has(session_id, line_id)
            || deps.expected_held.came_before(session_id, written_at)
    };
    let rows = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
    let behind_others = command.fresh_session && !rows.is_empty();
    if !last.running && !behind_others && !expected_held() {
        return Ok(None);
    }
    if let Some(key) = &req.idempotency_key
        && crate::state::get_idem(&deps.iii, key, timeout)
            .await?
            .is_some()
    {
        return Ok(None);
    }
    // Refused now, not when its turn comes: nobody could get the queue going again.
    if command.fresh_session {
        crate::fresh::check_clearable(deps, session_id).await?;
    }
    let options = req.options.as_ref();
    let any_held = rows.iter().any(crate::held_queue::holds_up);
    let arrives_held = any_held || expected_held();
    // Behind messages that all wait for a usage limit it waits along with them.
    let all_for_limit = rows
        .iter()
        .filter(|row| crate::held_queue::holds_up(row))
        .all(|row| row.held_for == Some(HeldFor::Limit));
    let at_limit = any_held && all_for_limit && !expected_held();
    let row = crate::state::QueuedMessage {
        id: line_id.to_string(),
        session_id: session_id.to_string(),
        message: normalize_message(req.message.clone())?,
        entry_id: line_id.to_string(),
        origin: None,
        sender,
        channel: Some(DeliveryChannel::Direct),
        written_at,
        turn_opts: None,
        voice: None,
        carry_on: false,
        carry_on_at: None,
        hold_on_restart: options.is_some_and(|options| options.hold_on_restart),
        held: arrives_held,
        held_for: match at_limit {
            true => Some(HeldFor::Limit),
            false => arrives_held.then_some(HeldFor::Stop),
        },
        alone: Some(command),
        after_turn: false,
        model_follows: options.is_some_and(|options| options.model_follows),
        picks: command.compact.then(|| summariser(req)).flatten(),
        editors: Vec::new(),
        queued_at: AgentMessage::now_ms(),
    };
    {
        let _topology = deps.topology.lock().await;
        super::delete_session_tree::ensure_live(deps, session_id).await?;
        let session = deps.session().await;
        if session.entry(session_id, line_id).await?.is_some() {
            return Ok(None);
        }
        crate::state::enqueue_message(&deps.iii, &row, timeout).await?;
    }
    remember_command(deps, req, session_id, &last.turn_id, line_id).await;
    deps.events
        .emit_queued(session_id, line_id, row.queued_at)
        .await;
    let runs = || async {
        let turn = last_turn(deps, session_id, target).await;
        matches!(turn, Ok(Some(LastTurn { running: true, .. })))
    };
    // The wait for the limit may have ended while the row was written.
    let stays = arrives_held
        && (!at_limit || crate::limit_wait::queue::keeps(deps, session_id, line_id).await?);
    if stays {
        // It waits for the person, or for the limit, with the rest.
    } else if expected_held() {
        // The Stop came while the row was written.
        crate::held_queue::hold_again(deps, vec![row]).await;
    } else if runs().await {
        crate::stands_alone::go_on_later(deps, session_id, target.is_some());
    } else {
        // The turn ended meanwhile, and may have read the queue before.
        let _guard = delivery_guard(&deps.locks, session_id, caller_holds_session_lock).await;
        match target {
            Some(_) => super::ext_turn::start_idle(deps, session_id, None).await?,
            None => crate::turn_loop::alone::start_waiting(deps, session_id, true).await?,
        }
    }
    Ok(Some(SendResponse {
        queued: Some(true),
        ..super::ext_turn::accepted(session_id.to_string(), last.turn_id)
    }))
}

/// The model a waiting `/compact` was sent with. Without one it takes the chat's, then.
fn summariser(req: &SendRequest) -> Option<crate::stands_alone::Picks> {
    Some(crate::stands_alone::Picks {
        model: req.model.clone()?,
        provider: req.provider.clone(),
        thinking_level: None,
        provider_options: None,
        functions: None,
        metadata: None,
    })
}

/// Whether the send compacts its chat, whichever harness runs it. Another one
/// than iii may read the command beside a file, too.
fn compacts(req: &SendRequest) -> bool {
    crate::compaction::compacts_somewhere(&message_text(&req.message))
}

/// [`compacts`], of the payload of a call that is not made yet.
pub(crate) fn is_compact_command(payload: &Value) -> bool {
    SendRequest::deserialize(payload).is_ok_and(|req| compacts(&req))
}

/// `/compact` is a command, not a prompt: the model never sees it (it used to
/// answer it with a made-up "summary" and compact nothing). Starts the
/// compaction in the background and returns at once, like any send. While the
/// chat works it takes its place in the queue ([`crate::stands_alone`]). A box made
/// in its own frame, as for [`clear`].
fn start_compaction(
    deps: &Deps,
    req: SendRequest,
    command: crate::compaction::Command,
    caller_holds_session_lock: bool,
    written_at: Option<i64>,
    sender: Option<Sender>,
) -> BoxFuture<'_, Result<SendResponse, HarnessError>> {
    Box::pin(async move {
        let session_id = req.session_id.clone().ok_or_else(|| {
            HarnessError::InvalidRequest(
                "nothing to compact: /compact needs an existing session (`session_id`)".into(),
            )
        })?;
        let prev = super::compact::compactable_session(deps, &session_id).await?;
        let cfg = deps.cfg().await;
        if let Some(key) = &req.idempotency_key
            && let Some(existing) =
                crate::state::get_idem(&deps.iii, key, cfg.session_timeout_ms).await?
        {
            validate_idempotency_session(&existing, req.session_id.as_deref())?;
            return Ok(SendResponse {
                session_id: existing.session_id,
                turn_id: existing.turn_id,
                accepted: true,
                merged: None,
                queued: None,
                deduplicated: Some(true),
                reasoning: None,
                compaction: None,
                cleared: None,
            });
        }
        let (model, provider) = resolve_model_route(
            None,
            &req,
            prev.as_ref().map(|record| &record.options),
            None,
        )?;
        let compaction_id = ids::new_compaction_id();
        // The person's command stays in the transcript as a `command` row, under
        // the sender's `e_idem_` id so its optimistic row reconciles into it;
        // the model never reads it (window.rs). The start notice has its own id.
        let entry_id = req
            .idempotency_key
            .as_deref()
            .map(ids::idem_user_entry_id)
            .unwrap_or_else(|| ids::compaction_command_entry_id(&compaction_id));
        let session = deps.session().await;
        // A retry whose first send wrote its row but not its idempotency record:
        // the row is there, so this is the same command, already answered.
        let existing = match req.idempotency_key {
            Some(_) => session
                .entry(&session_id, &entry_id)
                .await
                .unwrap_or_else(|error| {
                    tracing::debug!(session_id, %error, "could not look for the /compact row");
                    None
                }),
            None => None,
        };
        if let Some(existing) = existing {
            let turn_id = prev.map(|record| record.turn_id).unwrap_or_else(|| {
                existing["custom"]["data"]["compaction_id"]
                    .as_str()
                    .unwrap_or(&compaction_id)
                    .to_string()
            });
            remember_command(deps, &req, &session_id, &turn_id, &entry_id).await;
            return Ok(SendResponse {
                session_id,
                turn_id,
                accepted: true,
                merged: None,
                queued: None,
                deduplicated: Some(true),
                reasoning: None,
                compaction: None,
                cleared: None,
            });
        }
        let force = req.options.as_ref().and_then(|options| options.force) == Some(true);
        let queued = queue_command(
            deps,
            &req,
            None,
            caller_holds_session_lock,
            (written_at, sender),
            &entry_id,
            crate::stands_alone::Alone {
                force,
                ..crate::stands_alone::Alone::COMPACT
            },
        );
        if let Some(response) = Box::pin(queued).await? {
            return Ok(response);
        }
        // No turn starts: answer with the session's current one.
        let turn_id = prev
            .map(|record| record.turn_id)
            .unwrap_or_else(|| compaction_id.clone());
        let ready = crate::compact_command::Asked {
            session_id: session_id.clone(),
            words: message_text(&req.message),
            command,
            model,
            provider,
            force,
            entry_id: entry_id.clone(),
            compaction_id: compaction_id.clone(),
        }
        .begin(deps)
        .await?;
        remember_command(deps, &req, &session_id, &turn_id, &entry_id).await;
        crate::compact_command::run_later(deps, &session_id, ready);
        Ok(SendResponse {
            session_id,
            turn_id,
            accepted: true,
            merged: None,
            queued: None,
            deduplicated: None,
            reasoning: None,
            compaction: Some(CompactionStarted {
                compaction_id,
                entry_id,
            }),
            cleared: None,
        })
    })
}

/// The idempotency record of a command's send, so a retry is answered as a
/// duplicate. Best effort: a retry that misses it finds the row instead.
async fn remember_command(
    deps: &Deps,
    req: &SendRequest,
    session_id: &str,
    turn_id: &str,
    entry_id: &str,
) {
    let Some(key) = &req.idempotency_key else {
        return;
    };
    let record = IdemRecord {
        session_id: session_id.to_string(),
        turn_id: turn_id.to_string(),
        entry_id: entry_id.to_string(),
        ts: AgentMessage::now_ms(),
        person: false,
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Err(error) = crate::state::put_idem(&deps.iii, key, &record, timeout).await {
        tracing::warn!(session_id, %error, "a command's idempotency record was not written");
    }
}

/// Ensure the session, persist the message, and seed/merge the turn.
pub async fn start(deps: &Deps, req: SendRequest) -> Result<StartOutcome, HarnessError> {
    let direct = DeliveryChannel::Direct;
    boxed(|| start_with_delivery_lock(deps, req, false, direct, None, None, None)).await
}

async fn start_with_delivery_lock(
    deps: &Deps,
    req: SendRequest,
    caller_holds_target_session_lock: bool,
    channel: DeliveryChannel,
    asked_by: Option<&str>,
    written_at: Option<i64>,
    sender: Option<&Sender>,
) -> Result<StartOutcome, HarnessError> {
    // Only the workflow worker's own direct send joins a run ledger: an
    // agent's send is dispatched by the harness, so it cannot escape its cap.
    if req
        .options
        .as_ref()
        .is_some_and(|options| options.budget_ledger.is_some())
    {
        crate::budget::require_ledger_caller(
            "options.budget_ledger",
            channel == DeliveryChannel::Direct,
        )?;
    }
    if let Some(id) = req.session_id.as_deref() {
        super::delete_session_tree::ensure_live(deps, id).await?;
    }
    let cfg = deps.cfg().await;
    let session = deps.session().await;
    if req
        .session
        .as_ref()
        .and_then(|init| init.metadata.as_ref())
        .and_then(Value::as_object)
        .is_some_and(is_read_only)
    {
        return Err(read_only_error(
            req.session_id.as_deref().unwrap_or("new session"),
        ));
    }
    let existing_metadata = match req.session_id.as_deref() {
        Some(session_id) => writable_session_metadata(&session, session_id).await?,
        None => None,
    };
    let require_existing = req
        .options
        .as_ref()
        .is_some_and(|o| o.require_existing_session);
    if require_existing && existing_metadata.is_none() {
        return Err(HarnessError::InvalidRequest(
            "require_existing_session needs an existing session_id".into(),
        ));
    }
    // A side chat runs on its conversation's options (chat-projects D14):
    // its lock is enforced, and written into what the send leaves out,
    // before anything below reads the request.
    let mut req = req;
    let side_chat = match (req.session_id.clone(), existing_metadata.as_ref()) {
        (Some(id), Some(metadata)) => {
            crate::side_chat::prepare_send(
                deps,
                &id,
                metadata,
                &mut req,
                caller_holds_target_session_lock,
            )
            .await?
        }
        _ => None,
    };
    // Steering an EXISTING session may omit `model`: inherit the last turn's
    // model (and provider, unless overridden) instead of failing on a raw
    // missing-field error — a user nudging a live run should not have to
    // re-name the model every time. A NEW session has nothing to inherit.
    let prev = match req.session_id.as_deref() {
        Some(sid) => crate::state::get_turn(&deps.iii, sid, cfg.session_timeout_ms).await?,
        None => None,
    };
    // After the turn: one that replaced another in between noted its keys first.
    let idempotent = match &req.idempotency_key {
        Some(key) => known_send(deps, key, prev.as_ref(), cfg.session_timeout_ms).await?,
        None => None,
    };
    if let Some(outcome) = resolve_send_gate(
        idempotent,
        req.session_id.as_deref(),
        prev.as_ref()
            .is_some_and(|record| !record.status.is_terminal()),
        req.options
            .as_ref()
            .is_some_and(|options| options.skills.is_some()),
    )? {
        return Ok(outcome);
    }
    let voice = req
        .options
        .as_ref()
        .and_then(|o| o.voice.as_ref())
        .and_then(|voice| match &side_chat {
            Some(_) => Some(voice.clone()),
            None => voice.outside_side_chats(),
        });
    if voice.as_ref().is_some_and(|voice| voice.settles) && req.idempotency_key.is_none() {
        return Err(HarnessError::InvalidRequest(
            "options.voice.settles needs an idempotency_key: settling names the message".into(),
        ));
    }
    if let Some(session_id) = req.session_id.as_deref() {
        crate::side_chat::voice::refuse_waiting(deps, session_id, voice.as_ref())?;
    }
    if prev.is_none()
        && existing_metadata
            .as_ref()
            .is_some_and(|metadata| metadata.contains_key("external_source"))
    {
        validate_existing_session_start(&req)?;
    }
    // Resolve the agent profile (if named) BEFORE the model gate and session
    // creation: the profile's model is a fallback for a session-creating send,
    // and a failed resolve must leave no session or budget ledger behind.
    // The one dispatch-policy rule for this send: persisted as
    // `options.functions` AND the policy its profile's contracts freeze under.
    let mut functions = send_functions(
        &cfg,
        &req,
        prev.as_ref().and_then(|p| p.options.functions.as_ref()),
    )
    .cloned();
    clamp_to_inherited_profile(&mut functions, &req, prev.as_ref());
    let is_side_chat = existing_metadata
        .as_ref()
        .or_else(|| {
            req.session
                .as_ref()
                .and_then(|init| init.metadata.as_ref())
                .and_then(Value::as_object)
        })
        .is_some_and(|metadata| metadata.contains_key("side_chat_question"));
    if is_side_chat {
        cap_side_chat_functions(&mut functions, &cfg.side_chat_functions);
        let explicit_functions = req
            .options
            .as_ref()
            .is_some_and(|options| options.functions.is_some());
        if let Some(previous) = prev.as_ref().filter(|turn| !turn.status.is_terminal())
            && (explicit_functions || previous.options.functions != functions)
        {
            // A queued send normally keeps the running policy. Tighten it
            // when the marker or ceiling changed.
            let narrow = |running: Option<FunctionPolicy>| {
                let mut narrowed = if explicit_functions {
                    functions.clone()
                } else {
                    running
                };
                cap_side_chat_functions(&mut narrowed, &cfg.side_chat_functions);
                narrowed
            };
            boxed(|| {
                change_last_policy(
                    deps,
                    &previous.session_id,
                    caller_holds_target_session_lock,
                    |turn| !turn.status.is_terminal(),
                    narrow,
                )
            })
            .await?;
        }
    }
    let mut agent =
        boxed(|| resolve_send_agent(deps, &cfg, &req, prev.as_ref(), &mut functions)).await?;

    // A profile-associated model is authoritative for that profile. Console
    // locks its picker to the same value, while this server-side precedence
    // keeps non-Console callers from accidentally running the identity on a
    // different model. Catalog keys may carry `provider::model`; split them
    // before routing.
    let agent_route = agent
        .as_ref()
        .and_then(|profile| profile.model_and_provider());
    // A send naming only a provider starts on that provider's declared
    // default model (router-checked against its live catalog). One router
    // round trip, and only on the path that would otherwise fail.
    let provider_defaults = match (&agent_route, &req.model, &prev, &req.provider) {
        (None, None, None, Some(provider)) => deps.router().await.provider_defaults(provider).await,
        _ => None,
    };
    let (model, provider) = resolve_model_route(
        agent_route,
        &req,
        prev.as_ref().map(|p| &p.options),
        provider_defaults
            .as_ref()
            .and_then(|d| d.default_model.clone()),
    )?;

    // Freeze the per-send options before moving the message out of `req`.
    let inherits_prompt = prev.is_some() && prompt_fields_omitted(req.options.as_ref());
    // A profile IS the identity, so the stored/embedded default is only
    // fetched (a directory round trip) when no profile is set.
    let json = (req.options.as_ref())
        .and_then(|options| options.output.as_ref())
        .is_some_and(OutputContract::is_json);
    let identity = {
        let prev = prev.as_ref().map(|turn| &turn.options);
        identity(deps, functions.as_ref(), prev, json, agent.as_mut()).await
    };
    let mut options = build_options(&cfg, &req, model, provider, agent.as_ref(), &identity);
    // A new session that names neither reasoning field starts on the
    // provider's declared default level (`None` keeps today's "provider
    // decides"). An existing session inherits its prior turn's instead.
    if prev.is_none()
        && options.thinking_level.is_none()
        && !names_native_reasoning(options.provider_options.as_ref())
    {
        options.thinking_level = provider_default_thinking(deps, &options, provider_defaults).await;
    }
    options.functions = functions;
    // Before anything of this message is stored.
    if let Some(prev) = prev.as_ref() {
        check_hold(prev, &options)?;
    } else if options.filesystem_root().is_some()
        && let Some(session_id) = req.session_id.as_deref()
        && let Some(hold) = hold_of_a_copy(deps, &cfg, session_id).await?
    {
        check_folder(&hold, &options)?;
    }
    // A policy that asks holds from the message that brings it on, also for
    // the turn it joins and the turns the queue starts after that one. And
    // where the last turn has ended: the message can wait behind it, for a
    // usage limit or in a held queue, and runs with that turn's options.
    if options.functions.as_ref().is_some_and(FunctionPolicy::asks)
        && let Some(prev) = prev.as_ref()
        && prev.options.functions != options.functions
    {
        let mut next = options.clone();
        next.stay_held_as(&prev.options);
        // Boxed: a send's future is deep, and few of them get here.
        boxed(|| {
            change_last_policy(
                deps,
                &prev.session_id,
                caller_holds_target_session_lock,
                |_| true,
                |last| {
                    next.keep_asking_as(last.as_ref());
                    next.functions
                },
            )
        })
        .await?;
    }
    if req.options.as_ref().and_then(|o| o.parallel) == Some(true) {
        turn_loop::mark_parallel_request(&mut options);
    }
    if let Some(voice) = &voice {
        let entry_id = req.idempotency_key.as_deref().map(ids::idem_user_entry_id);
        crate::side_chat::voice::mark(&mut options, voice, entry_id.as_deref());
    }
    if let (true, Some(prev)) = (inherits_prompt, prev.as_ref()) {
        inherit_prior_system_prompt(&mut options, &prev.options);
    }
    // A conversation in a folder starts with the folder functions'
    // contracts preloaded (chat-ux W3.1), as many as fit its model's share
    // (`subagent::folder_preload_budget`); later sends carry them with the
    // prompt.
    if prev.is_none() && options.filesystem_root().is_some() && !cfg.folder_preload.is_empty() {
        let lookup = deps
            .router()
            .await
            .model_lookup(options.provider.as_deref(), &options.model)
            .await;
        let model = folder_preload_model(&options.model, lookup);
        boxed(|| seed_folder_contracts(deps, &cfg, &mut options, model.as_ref())).await;
    }
    if let (true, Some(prev)) = (
        reasoning_fields_omitted(req.options.as_ref()),
        prev.as_ref(),
    ) {
        inherit_prior_reasoning(&mut options, &prev.options);
    }
    let resolved_reasoning = match req.options.as_ref().and_then(|o| o.reasoning) {
        Some(ReasoningPreset::Lowest) => {
            // Independent provider knobs (`speed`) may ride with the preset;
            // a second effort may not.
            let explicit_effort = req.options.as_ref().is_some_and(|o| {
                o.thinking_level.is_some() || names_native_reasoning(o.provider_options.as_ref())
            });
            if explicit_effort {
                return Err(HarnessError::InvalidRequest(
                    "options.reasoning names the effort itself; send it without \
                     thinking_level or a provider_options reasoning_effort"
                        .into(),
                ));
            }
            let model = deps
                .router()
                .await
                .models_get(options.provider.as_deref(), &options.model)
                .await
                .ok_or_else(|| {
                    HarnessError::InvalidRequest(format!(
                        "options.reasoning: no catalog row for model {}",
                        options.model
                    ))
                })?;
            let resolved = lowest_reasoning(&model);
            let provider = options.provider.clone().unwrap_or(model.provider);
            // Only knobs this send names ride with the preset: options the
            // prior turn left (a `speed` it chose) are not carried forward.
            if req
                .options
                .as_ref()
                .is_none_or(|o| o.provider_options.is_none())
            {
                options.provider_options = None;
            }
            apply_resolved_reasoning(&mut options, &provider, &resolved);
            Some(resolved)
        }
        None => None,
    };
    // A profile's skills are PRELOADED into its prompt (agents.rs), never a
    // filter: only an explicit `options.skills` narrows the skills index, and
    // a profile with `skills_index: false` drops it.
    boxed(|| {
        prepare_skill_context(
            deps,
            &mut options,
            prev.as_ref().map(|record| &record.options),
            req.options
                .as_ref()
                .and_then(|options| options.skills.as_deref()),
            agent.as_ref().is_none_or(|profile| profile.skills_index),
        )
    })
    .await?;

    // Normalise the incoming message and validate its role.
    let message = normalize_message(req.message)?;
    tag_send_span_with_message(&message);
    let settings = send_metadata(existing_metadata.as_ref(), req.session.as_ref());
    options.response_language = resolve_response_language(
        settings.and_then(crate::language::from_metadata),
        prev.as_ref().map(|record| &record.options),
        &message,
    );
    // Re-read on every send that seeds a turn; a merged send keeps the
    // running turn's (`seed_or_merge`), and `seed_new` never inherits it.
    options.composer_args = settings.and_then(|metadata| {
        crate::composer_args::from_metadata(
            metadata,
            options.agent.as_ref().map(|agent| agent.id.as_str()),
        )
    });

    // Resolve the session (ensure if id given, else create).
    let (title, metadata, kind) = req
        .session
        .as_ref()
        .map(|s| (s.title.clone(), s.metadata.clone(), s.kind.clone()))
        .unwrap_or((None, None, None));
    let metadata = session_metadata_with_agent(metadata, agent.as_ref());
    let metadata = session_metadata_with_language(metadata, options.response_language.as_ref());
    // A session another client starts (a workflow node, a kit, the CLI) has
    // no console draft naming its folder and model, so the Chat read
    // "Choose folder" and "Choose model" on it: both lived on the turn record
    // only. Mirror them into the session's metadata, under the keys the
    // console writes for its own chats, the way `harness::spawn` does for a
    // child. Keys the session already names are kept.
    let mirror = session_route_mirror(
        &options,
        prev.as_ref().map(|record| &record.options),
        cfg.resolved_default_filesystem_root().as_deref(),
        is_side_chat,
    );
    let metadata = session_metadata_with_mirror(metadata, &mirror);
    let topology = deps.topology.lock().await;
    if let Some(parent) = metadata
        .as_ref()
        .and_then(|m| m.get("parent_session_id"))
        .and_then(Value::as_str)
    {
        super::delete_session_tree::ensure_live(deps, parent).await?;
    }
    if let Some(id) = req.session_id.as_deref() {
        super::delete_session_tree::ensure_live(deps, id).await?;
    }
    let session_id = match &req.session_id {
        Some(id) if require_existing => id.clone(),
        Some(id) => {
            let ensured = session
                .ensure(
                    id,
                    super::harnesses::III,
                    title.as_deref(),
                    metadata.as_ref(),
                    kind.as_deref(),
                )
                .await?;
            super::harnesses::check_session_harness(req.harness.as_deref(), id, &ensured.harness)?;
            // Console materialises its draft before calling harness::send, so
            // ensure cannot apply the authoritative Directory snapshot, nor a
            // response language pinned by this send, on creation. Merge them
            // into the stored metadata once.
            let agent_snapshot = agent
                .as_ref()
                .map(|agent| agent.session_metadata())
                .filter(|snapshot| ensured.metadata.get("agent_profile") != Some(snapshot));
            let language = options
                .response_language
                .as_ref()
                .map(crate::language::metadata_value)
                .filter(|value| ensured.metadata.get(crate::language::METADATA_KEY) != Some(value));
            // The folder and model mirror, for a session created by the
            // caller's own `session::create` (a workflow node) before this
            // send: `ensure` keeps its metadata as stored.
            let missing_mirror: Vec<(&String, &Value)> = mirror
                .iter()
                .filter(|(key, _)| !ensured.metadata.contains_key(key.as_str()))
                .collect();
            if agent_snapshot.is_some() || language.is_some() || !missing_mirror.is_empty() {
                // Only these keys: the rest may have changed since `ensure`.
                let mut patch = MetaPatch::default();
                let agent_stale = agent_snapshot.is_some();
                if let Some(snapshot) = agent_snapshot {
                    patch.set.insert("agent_profile".into(), snapshot);
                }
                if let Some(language) = language {
                    patch
                        .set
                        .insert(crate::language::METADATA_KEY.into(), language);
                }
                for (key, value) in missing_mirror {
                    patch.set.insert(key.clone(), value.clone());
                }
                match session.patch_meta(id, &patch).await {
                    Err(error) if agent_stale => return Err(error),
                    // The turn record carries the language, folder and
                    // model too; only their durable mirror is missing, so
                    // the send goes on.
                    Err(error) => tracing::warn!(
                        session_id = %id,
                        error = %error,
                        "could not store the response language, folder or model in session metadata"
                    ),
                    Ok(_) => {}
                }
            }
            id.clone()
        }
        None => {
            session
                .create(
                    super::harnesses::III,
                    title.as_deref(),
                    metadata.as_ref(),
                    kind.as_deref(),
                )
                .await?
        }
    };
    tag_failed_send_with_session(
        &session_id,
        crate::budget::prepare_root(
            deps,
            &session_id,
            &mut options,
            prev.as_ref(),
            req.options.as_ref().and_then(|o| o.budget_ledger.as_ref()),
        )
        .await,
    )?;

    drop(topology);
    // Its first turn is no person's: it counts with the one that asked for it.
    if prev.is_none()
        && let Some(asked_by) = asked_by
    {
        crate::private_form::opened(deps, &session_id, asked_by).await?;
    }
    // Membership on send (D8): a conversation without `project_id` whose
    // working folder belongs to a project joins it before its turn, through
    // session::patch-meta. `"none"` (kept out on purpose) is never stamped.
    let stamp_root = options
        .filesystem_root()
        .map(str::to_string)
        .or_else(|| {
            prev.as_ref()
                .and_then(|record| record.options.filesystem_root())
                .map(str::to_string)
        })
        .or_else(|| {
            existing_metadata
                .as_ref()
                .and_then(|m| m.get(crate::types::turn::FS_SCOPE_KEY))
                .and_then(|scope| scope.get("root"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or_else(|| {
            prev.is_none()
                .then(|| cfg.resolved_default_filesystem_root())
                .flatten()
        });
    let known_metadata = existing_metadata
        .as_ref()
        .or(metadata.as_ref().and_then(Value::as_object));
    super::projects::stamp_on_send(
        deps,
        &session,
        &session_id,
        known_metadata,
        stamp_root.as_deref(),
    )
    .await;
    // Entry id: idempotent when a dedupe key is set.
    let entry_id = req
        .idempotency_key
        .as_ref()
        .map(|k| ids::idem_user_entry_id(k));

    // Queue path: a `Running` step may be streaming — park the message as a
    // durable queue row the loop drains after the stream ends, instead of
    // appending mid-transcript.
    let lineage = TurnLineage::default();
    let (outcome, entry) = tag_failed_send_with_session(
        &session_id,
        boxed(|| {
            deliver(
                deps,
                &cfg,
                &session_id,
                options,
                Delivery {
                    channel,
                    continuation_entry_id: req
                        .options
                        .as_ref()
                        .and_then(|o| o.continuation_entry_id.as_deref()),
                    message: &message,
                    entry_id: entry_id.as_deref(),
                    origin: None,
                    sender,
                    lineage: &lineage,
                    caller_holds_session_lock: caller_holds_target_session_lock,
                    skills_explicit: req
                        .options
                        .as_ref()
                        .is_some_and(|options| options.skills.is_some()),
                    written_at,
                    keyed: req.idempotency_key.is_some(),
                    hold_on_restart: req
                        .options
                        .as_ref()
                        .is_some_and(|options| options.hold_on_restart),
                    after_turn: req
                        .options
                        .as_ref()
                        .is_some_and(|options| options.after_turn),
                    model_follows: req
                        .options
                        .as_ref()
                        .is_some_and(|options| options.model_follows),
                    inherits_prompt,
                    budget_ledger: req
                        .options
                        .as_ref()
                        .and_then(|options| options.budget_ledger.as_ref())
                        .map(|ledger| ledger.id.as_str()),
                    voice: voice.as_ref(),
                    spoken: req
                        .options
                        .as_ref()
                        .is_some_and(|options| options.voice.is_some()),
                },
            )
        })
        .await,
    )?;

    // Record the idempotency mapping (TTL-bound by contract). It also stamps
    // a person's message: the transcript row itself cannot say (any origin
    // marks a row as no person's for memory, search and handoff).
    if let Some(key) = &req.idempotency_key {
        let person = written_at.is_some() && voice.is_none();
        let rec = IdemRecord::of(&session_id, &outcome.turn_id, &entry, &message, person);
        let _ = crate::state::put_idem(&deps.iii, key, &rec, cfg.session_timeout_ms).await;
    }
    if let Some(prepared) = side_chat {
        crate::side_chat::after_send(deps, &session_id, prepared).await;
    }

    Ok(StartOutcome {
        reasoning: resolved_reasoning,
        ..outcome
    })
}

/// Label the send's own root span with the message preview. The turn step
/// stamps the same `iii.tag.message` through baggage, but only once the queue
/// delivers it — well after `execute harness::send` has closed and been
/// listed. The Console's message-labelled trace rows read the tag from the
/// trace's merged tags, so without this the row first appeared as
/// `execute harness::send` and relabelled itself a second later (MOT-4621).
/// Only the label rides here: session/message identity stays on the step
/// (see `tag_failed_send_with_session`).
fn tag_send_span_with_message(message: &AgentMessage) {
    if let Some(preview) = message_preview(message) {
        iii_helpers::observability::set_current_span_attribute("iii.tag.message", preview);
    }
}

/// Attribute failures that happen after session creation but before the turn
/// trace exists. Successful sends deliberately stay untagged here: their
/// `harness::turn step` trace is the one the session-scoped Console should
/// list, without a duplicate `harness::send` row.
fn tag_failed_send_with_session<T>(
    session_id: &str,
    result: Result<T, HarnessError>,
) -> Result<T, HarnessError> {
    if result.is_err() {
        iii_helpers::observability::set_current_span_attribute(
            "iii.session.id",
            session_id.to_string(),
        );
    }
    result
}

fn caller_holds_target_session_lock(
    caller_session_id: &str,
    target_session_id: Option<&str>,
    caller_holds_session_lock: bool,
) -> bool {
    caller_holds_session_lock && target_session_id == Some(caller_session_id)
}

/// Inject a message into an EXISTING session and start/steer a turn, reusing the
/// session's last turn options (model / provider / dispatch policy / prompt) so
/// a notified turn keeps the agent's capabilities. Used by ephemeral subscriptions
/// to deliver a notification without polling — agents are never parked; events
/// arrive as messages.
///
/// Unlike [`start`], this never creates a session. It errors if the session has
/// no prior turn to inherit options from — in practice a session always has a
/// turn before it subscribes. A session another harness runs gets the message
/// as a turn there ([`super::ext_turn::inject`]). A deterministic `entry_id`
/// makes a redelivered identical fire idempotent.
pub async fn inject(
    deps: &Deps,
    session_id: &str,
    message: AgentMessage,
    entry_id: Option<&str>,
    origin: Option<&Value>,
) -> Result<StartOutcome, HarnessError> {
    let marks = super::ext_turn::Marks {
        origin,
        ..Default::default()
    };
    inject_from(deps, session_id, message, entry_id, marks).await
}

/// [`inject`] with all a message's entry says about it: who sent it, when
/// another chat's agent did, and whether a running turn is offered it at once.
pub(crate) async fn inject_from(
    deps: &Deps,
    session_id: &str,
    message: AgentMessage,
    entry_id: Option<&str>,
    marks: super::ext_turn::Marks<'_>,
) -> Result<StartOutcome, HarnessError> {
    if clear_command(&MessageInput::Message(Box::new(message.clone()))).is_some() {
        return Err(only_a_person_clears(session_id));
    }
    // Before it waits in a queue: a notification says what a worker said.
    let message = crate::private_form::clean_message(deps, session_id, &message)
        .await
        .unwrap_or(message);
    if let Some(stored) = deps.session().await.stored(session_id).await? {
        ensure_writable(&stored.metadata, session_id)?;
        if super::harnesses::wanted_harness(None, Some(session_id), Some(&stored))?
            != super::harnesses::III
        {
            // Boxed like the delivery below: an observer's fire wraps this.
            return boxed(|| super::ext_turn::inject(deps, session_id, message, entry_id, marks))
                .await;
        }
    }
    let cfg = deps.cfg().await;

    let options = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms)
        .await?
        .map(|rec| TurnOptions {
            // Its message asked for that, not this notification.
            carry_on: false,
            news: false,
            carry_on_at: None,
            ..rec.options
        })
        .ok_or_else(|| {
            HarnessError::InvalidRequest(format!(
                "cannot deliver notification to session `{session_id}`: it has no prior turn to \
                 inherit model/options from"
            ))
        })?;

    let lineage = TurnLineage::default();
    boxed(|| {
        deliver(
            deps,
            &cfg,
            session_id,
            options,
            Delivery {
                channel: DeliveryChannel::Notification,
                continuation_entry_id: None,
                message: &message,
                entry_id,
                origin: marks.origin,
                sender: marks.sender,
                lineage: &lineage,
                caller_holds_session_lock: false,
                skills_explicit: false,
                written_at: None,
                keyed: false,
                hold_on_restart: false,
                after_turn: false,
                model_follows: false,
                inherits_prompt: true,
                budget_ledger: None,
                voice: None,
                spoken: false,
            },
        )
    })
    .await
    .map(|(outcome, _)| outcome)
}

pub(crate) fn is_read_only(metadata: &serde_json::Map<String, Value>) -> bool {
    metadata.get("read_only").and_then(Value::as_bool) == Some(true)
}

/// Rejects a session whose metadata carries `read_only: true`, for callers that already hold it.
pub(crate) fn ensure_writable(
    metadata: &serde_json::Map<String, Value>,
    session_id: &str,
) -> Result<(), HarnessError> {
    if is_read_only(metadata) {
        return Err(read_only_error(session_id));
    }
    Ok(())
}

fn read_only_error(session_id: &str) -> HarnessError {
    HarnessError::InvalidRequest(format!(
        "session `{session_id}` is read-only and cannot accept messages"
    ))
}

/// The metadata a send reads its session settings (response language,
/// composer args) from: the stored session's, else the metadata a send that
/// creates the session carries.
fn send_metadata<'a>(
    existing: Option<&'a serde_json::Map<String, Value>>,
    init: Option<&'a SessionInit>,
) -> Option<&'a serde_json::Map<String, Value>> {
    existing.or_else(|| init?.metadata.as_ref()?.as_object())
}

async fn writable_session_metadata(
    session: &crate::clients::SessionClient,
    session_id: &str,
) -> Result<Option<serde_json::Map<String, Value>>, HarnessError> {
    let metadata = session.metadata_of(session_id).await?;
    if metadata.as_ref().is_some_and(is_read_only) {
        return Err(read_only_error(session_id));
    }
    Ok(metadata)
}

fn validate_existing_session_start(req: &SendRequest) -> Result<(), HarnessError> {
    if !req
        .model
        .as_deref()
        .is_some_and(|model| !model.trim().is_empty())
    {
        return Err(HarnessError::InvalidRequest(
            "harness::send starting an existing session with no prior turn requires an explicit `model`"
                .into(),
        ));
    }
    let root = req
        .options
        .as_ref()
        .and_then(|options| options.metadata.as_ref())
        .and_then(Value::as_object)
        .and_then(|metadata| metadata.get(crate::types::turn::FS_SCOPE_KEY))
        .and_then(Value::as_object)
        .and_then(|scope| scope.get(crate::types::turn::FS_SCOPE_ROOT_KEY))
        .and_then(Value::as_str);
    if !root.is_some_and(|root| !root.trim().is_empty()) {
        return Err(HarnessError::InvalidRequest(
            "harness::send starting an existing session with no prior turn requires an explicit `options.metadata.fs_scope.root`"
                .into(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UnqueueRequest {
    pub session_id: String,
    /// The queued row's transcript entry id, as surfaced by `harness::status`
    /// → `queued[].entry_id`. Stable and client-visible (the internal row id
    /// is not), so removals target it.
    pub entry_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UnqueueResponse {
    /// False when no still-parked row matched — already drained or unknown.
    pub removed: bool,
}

/// A drain can append a row and fail to delete it. Hold its guard while
/// checking the transcript and through the edit or withdrawal. If the
/// session worker cannot answer, leave the row and its receipt untouched.
pub(super) async fn claim_parked(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    timeout_ms: u64,
) -> Result<Option<(crate::state::QueuedMessage, crate::locks::LockGuard)>, HarnessError> {
    let rows = crate::state::list_queued(&deps.iii, session_id, timeout_ms).await?;
    let Some(row) = rows.into_iter().find(|r| r.entry_id == entry_id) else {
        return Ok(None);
    };
    let Some(guard) = crate::state::claim_queued(&deps.iii, &row, timeout_ms).await? else {
        return Ok(None);
    };
    let session = deps.session().await;
    if session.entry(session_id, entry_id).await?.is_some() {
        return Ok(None);
    }
    Ok(Some((row, guard)))
}

/// Remove a still-parked message from a session's mid-turn queue so a client
/// can pull it back (the console's "press ↑ to edit"). Best-effort: a row that
/// already drained into the turn is simply `removed: false`. The queue is
/// keyed by an internal row id, so match on the client-visible `entry_id` and
/// delete by the row's own id.
pub async fn unqueue(deps: &Deps, req: UnqueueRequest) -> Result<UnqueueResponse, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some((row, guard)) = claim_parked(deps, &req.session_id, &req.entry_id, timeout).await?
    else {
        return Ok(UnqueueResponse { removed: false });
    };
    crate::state::delete_queued(&deps.iii, &req.session_id, &row.id, timeout).await?;
    // A `/clear` waits behind a held message. Open to edit, it can have outlasted the turn
    // that would have gone on with that.
    if row.held_for == Some(crate::held_queue::HeldFor::Edit) {
        let record = super::ext_turn::get_record(deps, &req.session_id).await?;
        crate::stands_alone::go_on_later(deps, &req.session_id, record.is_some());
    }
    drop(guard);
    // An idle chat's other views have nothing else to hear it by.
    deps.events
        .emit_queued(&req.session_id, &row.entry_id, row.queued_at)
        .await;
    Ok(UnqueueResponse { removed: true })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct EditQueuedRequest {
    pub session_id: String,
    /// The queued row to edit (its client-visible `entry_id`).
    pub entry_id: String,
    /// The replacement user message text.
    pub message: MessageInput,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EditQueuedResponse {
    /// False when no still-parked row matched — already drained or unknown.
    pub updated: bool,
}

/// Edit a still-parked queued message IN PLACE — the console's "edit queued
/// message" preserving its delivery position. Replaces the row's `message`
/// while keeping the same internal id, `entry_id`, `queued_at`, and `origin`
/// (not `sender`: agents cannot edit, so the words are now the person's),
/// so re-writing the same state key leaves the message where it was in the
/// queue order (unlike remove + re-queue, which moves it to the tail). Emits
/// `harness::on-message-queued` so other clients refetch the new content.
pub async fn edit_queued(
    deps: &Deps,
    req: EditQueuedRequest,
) -> Result<EditQueuedResponse, HarnessError> {
    let clears = clear_command(&req.message);
    let mut command = clears.map(|_| crate::stands_alone::Alone::CLEAR);
    if clears == Some(false) {
        return Err(HarnessError::InvalidRequest(
            "/clear takes no files. Remove them, or write what to do with them.".into(),
        ));
    }
    if clears.is_some() {
        if iii_sdk::current_invocation().is_some_and(|ctx| is_automated(&ctx)) {
            return Err(only_a_person_clears(&req.session_id));
        }
        crate::fresh::check_clearable(deps, &req.session_id).await?;
        let route = super::harnesses::resolve_route(deps, None, Some(&req.session_id)).await?;
        if let (super::harnesses::Route::Foreign(target), _) = route {
            crate::fresh::can_let_go(&req.session_id, &target)?;
        }
    } else if compact_command(&req.message).is_some() {
        let route = super::harnesses::resolve_route(deps, None, Some(&req.session_id)).await?;
        match route.0 {
            super::harnesses::Route::Foreign(target) if !target.compact => {
                return Err(no_compaction(&target));
            }
            // Its agent gets it as a turn's message, as when it is sent.
            super::harnesses::Route::Foreign(_) => {}
            _ => command = Some(crate::stands_alone::Alone::COMPACT),
        }
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // Tried again when it only moved: `false` says that it left the queue.
    let Some((mut row, guard)) =
        super::send_queued::claim(deps, &req.session_id, &req.entry_id, false).await?
    else {
        return Ok(EditQueuedResponse { updated: false });
    };
    // The agent may have it as it is: other words are another message, or they would show as
    // what it has read. Whoever wrote them keeps them, and this one waits on.
    let id = std::slice::from_ref(&req.entry_id);
    if !(crate::steered::given(deps, &req.session_id, id).await?).is_empty() {
        return Ok(EditQueuedResponse { updated: false });
    }
    let original = std::mem::replace(&mut row.message, normalize_message(req.message)?);
    // It becomes the command at its place, or stops being one.
    if command.is_some() {
        row.alone = command;
        row.after_turn = false;
        row.picks = None;
    } else if row.alone.is_some_and(|alone| alone.command) {
        row.alone = None;
        row.picks = None;
    }
    row.sender = None;
    crate::state::enqueue_message(&deps.iii, &row, timeout).await?;
    crate::hooks::recall::edit_direct(
        deps,
        &req.session_id,
        &row.entry_id,
        &original,
        &row.message,
    )
    .await;
    drop(guard);
    deps.events
        .emit_queued(&req.session_id, &row.entry_id, row.queued_at)
        .await;
    Ok(EditQueuedResponse { updated: true })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct MoveQueuedRequest {
    pub session_id: String,
    /// The queued row to move (its client-visible `entry_id`).
    pub entry_id: String,
    /// The row it should go just before; absent moves it to the end of the
    /// queue. The console's "send next" passes the first row.
    #[serde(default)]
    pub before_entry_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MoveQueuedResponse {
    /// False when the row (or the row it goes before) is no longer parked.
    pub moved: bool,
}

/// The queue in its new order, each row given a `queued_at` that sorts it
/// there. The rows keep the same timestamps the queue already had, handed
/// out in the new order and nudged up where two would tie, so the moved
/// row needs no clock and the rest stay where they were relative to each
/// other. `None` when either row is not in `rows`.
fn reorder_queued(
    mut rows: Vec<crate::state::QueuedMessage>,
    entry_id: &str,
    before_entry_id: Option<&str>,
) -> Option<Vec<crate::state::QueuedMessage>> {
    if before_entry_id == Some(entry_id) {
        return rows.iter().any(|r| r.entry_id == entry_id).then_some(rows);
    }
    let mut stamps: Vec<i64> = rows.iter().map(|r| r.queued_at).collect();
    stamps.sort_unstable();
    let from = rows.iter().position(|r| r.entry_id == entry_id)?;
    let moving = rows.remove(from);
    let to = match before_entry_id {
        Some(before) => rows.iter().position(|r| r.entry_id == before)?,
        None => rows.len(),
    };
    rows.insert(to, moving);
    let mut last: Option<i64> = None;
    for (row, stamp) in rows.iter_mut().zip(stamps) {
        let at = match last {
            Some(prev) if stamp <= prev => prev + 1,
            _ => stamp,
        };
        row.queued_at = at;
        last = Some(at);
    }
    Some(rows)
}

/// Move a still-parked queued message to another place in the queue (the
/// console's drag to reorder, and its "send next"). Rewrites the rows whose
/// position changed under their own state keys, as `edit_queued` does, so
/// nothing is removed and re-added. A row that drains meanwhile is skipped,
/// never written back.
///
/// The rewrites are one swap per row, not one transaction. The moved row is
/// written last, and when a write fails the rows already rewritten are put
/// back, so a failure leaves the queue in its old order and the call
/// reports the error rather than a half-done move. When a row changed since
/// it was read, an edit say, the order is worked out again from what is there.
pub async fn move_queued(
    deps: &Deps,
    req: MoveQueuedRequest,
) -> Result<MoveQueuedResponse, HarnessError> {
    for _ in 1..MOVE_TRIES {
        let (moved, whole) = move_once(deps, &req).await?;
        if whole {
            return Ok(MoveQueuedResponse { moved });
        }
    }
    let (moved, whole) = move_once(deps, &req).await?;
    if whole || !moved {
        return Ok(MoveQueuedResponse { moved });
    }
    // Those around it kept changing: it counts as moved only where it was asked for.
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows = crate::state::list_queued(&deps.iii, &req.session_id, timeout).await?;
    let at = rows.iter().position(|row| row.entry_id == req.entry_id);
    let behind = at.and_then(|at| rows.get(at + 1));
    let moved = at.is_some() && behind.map(|row| &row.entry_id) == req.before_entry_id.as_ref();
    Ok(MoveQueuedResponse { moved })
}

/// How often [`move_queued`] works the order out before it leaves it at that.
const MOVE_TRIES: usize = 3;

/// Whether the message stands where it was asked for, and whether each row that had to
/// change was still as it was read.
async fn move_once(deps: &Deps, req: &MoveQueuedRequest) -> Result<(bool, bool), HarnessError> {
    let cfg = deps.cfg().await;
    let timeout = cfg.session_timeout_ms;
    let rows = crate::state::list_queued(&deps.iii, &req.session_id, timeout).await?;
    let before: std::collections::HashMap<String, crate::state::QueuedMessage> =
        rows.iter().map(|r| (r.id.clone(), r.clone())).collect();
    let Some(next) = reorder_queued(rows, &req.entry_id, req.before_entry_id.as_deref()) else {
        return Ok((false, true));
    };
    // The rows whose stamp changed, the moved row last.
    let mut changes: Vec<(&crate::state::QueuedMessage, &crate::state::QueuedMessage)> = next
        .iter()
        .filter_map(|row| {
            let old = before.get(&row.id)?;
            (old.queued_at != row.queued_at).then_some((old, row))
        })
        .collect();
    changes.sort_by_key(|(_, row)| row.entry_id == req.entry_id);
    let target_in_place = !changes.iter().any(|(_, row)| row.entry_id == req.entry_id);
    // Each changed row is swapped from exactly what was read: one a drain
    // delivered meanwhile fails the swap and is never written back.
    let mut applied: Vec<(&crate::state::QueuedMessage, &crate::state::QueuedMessage)> = Vec::new();
    let mut moved = target_in_place;
    let wanted = changes.len();
    for (old, row) in changes {
        match crate::state::swap_queued(&deps.iii, old, Some(row), timeout).await {
            Ok(swapped) => {
                if swapped {
                    applied.push((old, row));
                }
                if row.entry_id == req.entry_id {
                    moved = swapped;
                    if swapped {
                        deps.events
                            .emit_queued(&req.session_id, &row.entry_id, row.queued_at)
                            .await;
                    }
                }
            }
            Err(error) => {
                // Put back what this call already rewrote, newest first. A row
                // that drained since is gone and stays gone.
                for (old, row) in applied.into_iter().rev() {
                    let _ = crate::state::swap_queued(&deps.iii, row, Some(old), timeout).await;
                }
                return Err(error);
            }
        }
    }
    Ok((moved, applied.len() == wanted))
}

/// The queue path: while a turn step is `Running` a stream may be in flight,
/// so the message parks as a durable `harness_queue` row the loop drains after
/// the stream ends (harness.md § Concurrency & steering). Returns `None` when
/// no step is running and nothing that stands alone waits
/// ([`crate::stands_alone::waits`]) — the caller appends to the transcript as before.
///
/// After the (lock-free, blind-key) enqueue the turn record is re-read: a
/// still-live turn drains the row at its next step. A turn that went terminal
/// in the window is rechecked under the session lock: seed if still terminal,
/// or merge if another delivery already seeded. A row landing after the loop's
/// last queue check is appended by the finalize drain — queued messages are
/// never silently dropped.
async fn try_enqueue(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
    options: &TurnOptions,
    d: &Delivery<'_>,
) -> Result<Option<(StartOutcome, String)>, HarnessError> {
    let Some(existing) =
        crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?
    else {
        return Ok(None);
    };
    check_hold(&existing, options)?;
    // Sent before a Stop that held the queue: it joins it, whether a turn
    // runs or not. One the Stop did not name, from another tab or device, has
    // to have come while the turn ran: the first message of an idle chat is
    // the turn that Stop is for.
    let ran_then = existing.status == TurnStatus::Running
        || existing
            .stopped_at
            .is_some_and(|at| d.written_at.is_some_and(|came| came < at));
    let expected_held = || {
        let id = d.entry_id.filter(|_| d.hold_on_restart);
        id.is_some_and(|id| {
            deps.expected_held.has(session_id, id)
                || (ran_then && deps.expected_held.came_before(session_id, d.written_at))
        })
    };
    let arrives_held = expected_held();
    let at_limit = existing.status != TurnStatus::Running
        && !arrives_held
        && !d.is_persons()
        // Words said aloud want their answer now or never.
        && d.voice.is_none()
        && crate::limit_wait::queue::waits_since(deps, session_id, &existing.turn_id).await?;
    let person = d.releases_held().is_some() && !d.after_turn;
    let place = crate::stands_alone::place_of_answer(deps, session_id, d.entry_id, person).await;
    if existing.status != TurnStatus::Running
        && !existing.queue_next
        && !arrives_held
        && !at_limit
        && !crate::side_chat::voice::parks(d.voice, existing.status)
        && (place.is_some() || !crate::stands_alone::waits(deps, session_id).await?)
    {
        return Ok(None);
    }
    if let Some(send) = d.entry_id.and_then(|id| existing.took(id)) {
        let outcome = StartOutcome::deduplicated(send);
        return Ok(Some((outcome, send.entry_id.clone())));
    }
    if at_limit {
        check_waits_along(&existing, options, d)?;
    }
    refuse_other_ledger(&existing, d.budget_ledger)?;
    validate_active_skill_request(true, d.skills_explicit)?;

    let id = d
        .entry_id
        .map(str::to_string)
        .unwrap_or_else(ids::new_queued_id);
    let entry_id = d
        .entry_id
        .map(str::to_string)
        .unwrap_or_else(|| ids::queued_entry_id(&id));
    let d = Delivery {
        entry_id: Some(&entry_id),
        ..*d
    };
    record_recall_delivery(deps, session_id, &d).await?;
    let mut row = crate::state::QueuedMessage {
        alone: None,
        after_turn: d.after_turn,
        model_follows: d.model_follows,
        picks: d
            .after_turn
            .then(|| crate::stands_alone::Picks::of(options)),
        id,
        session_id: session_id.to_string(),
        message: d.message.clone(),
        entry_id: entry_id.clone(),
        origin: d.origin.cloned(),
        sender: d.sender.cloned(),
        channel: Some(d.channel),
        written_at: None,
        turn_opts: None,
        voice: d.voice.cloned(),
        hold_on_restart: d.hold_on_restart,
        // Said below, after the wait for the lock.
        held: false,
        held_for: None,
        editors: Vec::new(),
        carry_on: options.carry_on,
        carry_on_at: options.carry_on_at,
        queued_at: place.unwrap_or_else(AgentMessage::now_ms),
    };
    let topology = deps.topology.lock().await;
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    if !deps.session().await.exists(session_id).await? {
        return Err(HarnessError::InvalidRequest(
            "cannot queue a message into a deleted session".into(),
        ));
    }
    let after_stop = |at| deps.cancels.later_than(at, existing.stopped_at);
    row.written_at = d.written_at.map(after_stop);
    // The Stop may have come during the wait for the lock.
    let arrives_held = arrives_held || expected_held();
    row.held = arrives_held || at_limit;
    row.held_for = if at_limit {
        Some(crate::held_queue::HeldFor::Limit)
    } else {
        arrives_held.then_some(crate::held_queue::HeldFor::Stop)
    };
    // Before the new one is there, so the turn cannot read that one first.
    let released = match d.releases_held().filter(|_| !arrives_held).map(after_stop) {
        Some(at) if !d.takes_along(deps, session_id).await.is_empty() => {
            crate::held_queue::release(deps, session_id, crate::held_queue::Release::Message, at)
                .await?
        }
        _ => Vec::new(),
    };
    if let Err(error) = crate::state::enqueue_message(&deps.iii, &row, cfg.session_timeout_ms).await
    {
        crate::held_queue::hold_again(deps, released).await;
        return Err(error);
    }
    drop(topology);
    // The Stop may have come while the row was written: it names the message
    // before it reads the queue, so one of the two sees the other.
    let held_late = !arrives_held && expected_held();
    if held_late {
        let mut late = released.clone();
        late.push(row.clone());
        crate::held_queue::hold_again(deps, late).await;
    }
    // The chat may have carried on while the row was written: then it goes as
    // any other.
    let at_limit = at_limit && crate::limit_wait::queue::keeps(deps, session_id, &entry_id).await?;
    // Fire-and-forget: lets clients (e.g. the console's queued strip) refresh
    // `harness::status` → `queued` without polling.
    deps.events
        .emit_queued(session_id, &entry_id, row.queued_at)
        .await;
    let stays = |turn_id: String| StartOutcome {
        session_id: session_id.to_string(),
        turn_id,
        merged: false,
        queued: true,
        deduplicated: false,
        reasoning: None,
    };
    if arrives_held || held_late || at_limit {
        return Ok(Some((stays(existing.turn_id), entry_id)));
    }
    if d.after_turn {
        // Its turn may have hit the usage limit, and held the queue, before the row was
        // there: it waits with the rest.
        let hit_the_limit = existing.status == TurnStatus::Running
            && crate::limit_wait::queue::waits_since(deps, session_id, &existing.turn_id)
                .await
                .unwrap_or(false);
        if hit_the_limit {
            crate::limit_wait::queue::hold(deps, session_id).await;
        }
        // It may have ended, and read the queue, before the row was there.
        crate::stands_alone::go_on_later(deps, session_id, false);
        return Ok(Some((stays(existing.turn_id), entry_id)));
    }
    // It began to wait while the row was written: whoever announced it may
    // have looked at the queue before.
    if crate::side_chat::voice::refuse_waiting(deps, session_id, d.voice).is_err() {
        crate::side_chat::voice::give_back(deps, session_id).await;
        let outcome = StartOutcome {
            session_id: session_id.to_string(),
            turn_id: existing.turn_id,
            merged: true,
            queued: true,
            deduplicated: false,
            reasoning: None,
        };
        return Ok(Some((outcome, entry_id)));
    }

    let recheck = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    let merged = |turn_id: String| StartOutcome {
        session_id: session_id.to_string(),
        turn_id,
        merged: true,
        queued: true,
        deduplicated: false,
        reasoning: None,
    };
    // Behind one that stands alone: no turn may read it before that. The message is in the
    // queue by now, so an unreadable one is looked at again later instead of failing the send.
    let waits = crate::stands_alone::waits(deps, session_id)
        .await
        .unwrap_or(true);
    if waits {
        crate::stands_alone::go_on_later(deps, session_id, false);
    }
    let outcome = match recheck {
        Some(r) if waits && r.status.is_terminal() => merged(r.turn_id),
        Some(r) if !r.status.is_terminal() && !merge_refresh_needed(&r.options, options) => {
            merged(r.turn_id)
        }
        // It goes on with the queue, and looks once more when it is through. Not a
        // compaction that a restart cut off: nobody goes on after that one.
        Some(r) if r.queue_next => {
            if r.compacting.is_some() {
                crate::stands_alone::go_on_later(deps, session_id, false);
            }
            merged(r.turn_id)
        }
        _ => match boxed(|| seed_or_merge_queued(deps, cfg, session_id, options, &d))
            .await
            .and_then(|seeded| match seeded {
                Some(outcome) => Ok(Some(outcome)),
                None => check_waits_along(&existing, options, &d).map(|()| None),
            }) {
            // A turn that holds the session began meanwhile: what it refuses
            // doesn't wait for it to read either. Nor for a usage limit.
            Err(refused @ (HarnessError::InvalidRequest(_) | HarnessError::Rejected(_))) => {
                if crate::held_queue::take_back(deps, session_id, &entry_id).await? {
                    crate::held_queue::hold_again(deps, released).await;
                    return Err(refused);
                }
                // It has read the message already, in the folder it is held to.
                merged(existing.turn_id)
            }
            outcome => outcome?.unwrap_or_else(|| stays(existing.turn_id)),
        },
    };
    Ok(Some((outcome, entry_id)))
}

/// A send that names a run ledger must not land on a turn charging another
/// one, or on a live turn charging none: its work would run outside the
/// run's cap. A finished turn without one is seeded over with the send's.
fn refuse_other_ledger(turn: &TurnRecord, requested: Option<&str>) -> Result<(), HarnessError> {
    let Some(id) = requested else {
        return Ok(());
    };
    let stored = turn.options.budget_ledger.as_ref().map(|l| l.id.as_str());
    if stored == Some(id) || (stored.is_none() && turn.status.is_terminal()) {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "options.budget_ledger {id} cannot join session {}: its turn charges {}; a session's \
         budget ledger is fixed by the first send that names one",
        turn.session_id,
        stored.map_or_else(
            || "no budget ledger".into(),
            |s| format!("budget ledger {s}")
        )
    )))
}

/// A chat that waits for its usage limit reads what joins its queue with the
/// options of its last turn, as a running one does. What a send asks for and
/// would not get then is refused, never dropped. So is a sub-agent's new task
/// ([`crate::limit_wait::queue::refuse_task`]).
fn check_waits_along(
    last: &TurnRecord,
    incoming: &TurnOptions,
    d: &Delivery<'_>,
) -> Result<(), HarnessError> {
    // Only a spawn names whose turn it is: any other message continues the chat's.
    if d.lineage.parent.is_some() || d.lineage.display_parent_session_id.is_some() {
        return Err(crate::limit_wait::queue::refuse_task(&last.session_id));
    }
    let folder = filesystem_root_refresh_needed(&last.options, incoming)
        || (incoming.keeps_to_folder() && !last.options.keeps_to_folder());
    let ledger = d.budget_ledger.is_some() && last.options.budget_ledger.is_none();
    if !folder && !ledger && !d.skills_explicit {
        return Ok(());
    }
    Err(HarnessError::InvalidRequest(format!(
        "session {} waits for its usage limit and reads this with the options it has: another \
         folder or folder boundary, a budget ledger or skills can't come with it. Send this when \
         the chat has carried on, or to a new session.",
        last.session_id
    )))
}

/// What holds a session is not for a message to undo, and one that asks for a
/// hold gets it or is refused, never taken without it.
///
/// Its functions are narrowed without a word ([`TurnOptions::stay_held_as`]):
/// every client sends all of them with every message. A folder is somebody's
/// choice, and theirs would show one while the agent reads another.
fn check_hold(prior: &TurnRecord, incoming: &TurnOptions) -> Result<(), HarnessError> {
    if let Some(hold) = prior.options.hold() {
        return check_folder(&hold, incoming);
    }
    // Its turn would go on with the functions it started with, half held.
    if incoming.keeps_to_folder() && !prior.status.is_terminal() {
        return Err(HarnessError::InvalidRequest(format!(
            "session {} is running a turn that is not held to its folder. Send this when the \
             turn has ended, or to a new session.",
            prior.session_id
        )));
    }
    Ok(())
}

/// A folder outside the one a session is held to is refused.
fn check_folder(hold: &Hold, incoming: &TurnOptions) -> Result<(), HarnessError> {
    let root = incoming.filesystem_root();
    let Some(root) = root.filter(|root| !hold.may_move_to(root)) else {
        return Ok(());
    };
    let stays = match &hold.root {
        Some(own) => format!("this chat stays in {own}, and {root} is not inside it"),
        None => format!("this chat has no folder, and {root} would be one"),
    };
    Err(HarnessError::InvalidRequest(format!(
        "{stays}. Open a new chat to work there."
    )))
}

fn filesystem_root_refresh_needed(current: &TurnOptions, incoming: &TurnOptions) -> bool {
    incoming
        .filesystem_root()
        .is_some_and(|root| current.filesystem_root() != Some(root))
}

/// Whether a queued steer must still reach the running record: a new working
/// directory, or a response language the running turn has not pinned yet.
fn merge_refresh_needed(current: &TurnOptions, incoming: &TurnOptions) -> bool {
    filesystem_root_refresh_needed(current, incoming)
        || (current.response_language.is_none() && incoming.response_language.is_some())
}

/// `None`: the turn it was queued behind ended at a usage limit the chat waits
/// for, and it waits along.
async fn seed_or_merge_queued(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
    options: &TurnOptions,
    d: &Delivery<'_>,
) -> Result<Option<StartOutcome>, HarnessError> {
    let entry_id = d.entry_id.unwrap_or_default();
    with_delivery_guard(
        &deps.locks,
        session_id,
        d.caller_holds_session_lock,
        || async {
            let persons = d.is_persons();
            if !crate::limit_wait::queue::may_start(deps, session_id, entry_id, persons).await? {
                return Ok(None);
            }
            let mut outcome = Box::pin(seed_or_merge(
                deps,
                cfg,
                session_id,
                options.clone(),
                d,
                true,
            ))
            .await?;
            outcome.queued = true;
            Ok(Some(outcome))
        },
    )
    .await
}

fn latest_seed_record<'a>(
    initial: &'a TurnRecord,
    recheck: Option<&'a TurnRecord>,
) -> &'a TurnRecord {
    recheck.unwrap_or(initial)
}

/// The lineage supplied by a delivery: a spawn specifies it; a send or
/// notification inherits the session's existing lineage when seeding a turn.
// It exists so ONE seeding path can serve every entry point — before this,
// the child path hand-rolled its own `TurnRecord` and `put_turn`, which
// skipped the CAS/merge check and clobbered a running turn whenever a spawn
// reused a live session id.
#[derive(Debug, Clone, Default)]
pub(crate) struct TurnLineage {
    pub depth: u32,
    pub parent: Option<ParentLink>,
    pub display_parent_session_id: Option<String>,
    /// See `TurnRecord::dispatch_only_functions`.
    pub dispatch_only_functions: Vec<String>,
}

impl TurnLineage {
    /// A notification or ordinary send continues the same session. Losing its
    /// parent would let a notified leaf register mechanical calls and unbounded
    /// observers, and resetting depth would also reset its spawn budget.
    fn for_seed(&self, prior: Option<&TurnRecord>) -> Self {
        if self.depth == 0
            && self.parent.is_none()
            && self.display_parent_session_id.is_none()
            && self.dispatch_only_functions.is_empty()
            && let Some(prior) = prior
        {
            return Self::continuing(prior);
        }
        self.clone()
    }

    /// The lineage a turn that CONTINUES `record`'s session inherits (the
    /// finalize-drain reseed). Every lineage field is copied, deliberately as
    /// one unit: `record.options` keeps the injected child grants in its allow
    /// list, so dropping `dispatch_only_functions` here would turn those
    /// grants into native tools on the continued turn.
    pub(crate) fn continuing(record: &TurnRecord) -> Self {
        Self {
            depth: record.depth,
            parent: record.parent.clone(),
            display_parent_session_id: record.display_parent_session_id.clone(),
            dispatch_only_functions: record.dispatch_only_functions.clone(),
        }
    }
}

/// How a message reached a session: `direct` from a person (or a client
/// acting as one), `notification` from an observer or the system,
/// `invoked-agent` as a sub-agent's opening task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum DeliveryChannel {
    Direct,
    InvokedAgent,
    Notification,
}

/// One message on its way into a session: what to append, how to mark it, and
/// the lineage the seeded turn inherits. Bundled so every seeding path takes
/// the same shape.
pub(crate) struct Delivery<'a> {
    pub channel: DeliveryChannel,
    pub continuation_entry_id: Option<&'a str>,
    pub message: &'a AgentMessage,
    pub entry_id: Option<&'a str>,
    pub origin: Option<&'a Value>,
    /// The chat whose agent sent it ([`crate::calling_chat`]).
    pub sender: Option<&'a Sender>,
    pub lineage: &'a TurnLineage,
    pub caller_holds_session_lock: bool,
    pub skills_explicit: bool,
    /// When a person's own message came ([`is_person`]), as a
    /// [`crate::locks::TurnCancels::tick`]. `None`: it is no person's.
    pub written_at: Option<i64>,
    /// The send had an idempotency key: the turn that takes it in keeps it.
    pub keyed: bool,
    /// See [`SendOptions::hold_on_restart`].
    pub hold_on_restart: bool,
    /// See [`SendOptions::after_turn`].
    pub after_turn: bool,
    /// See [`SendOptions::model_follows`].
    pub model_follows: bool,
    /// The options carry the prior turn's prompt identity (the send named no
    /// prompt field): a seed re-takes it from the record it seeds over.
    pub inherits_prompt: bool,
    /// The run ledger id the send named (`options.budget_ledger`): checked
    /// against the session's turn before the message lands.
    pub budget_ledger: Option<&'a str>,
    /// The person said it aloud, in a side chat.
    pub voice: Option<&'a crate::side_chat::voice::SpokenMessage>,
    /// The person said it aloud, wherever: `voice` can be `None` all the same.
    pub spoken: bool,
}

impl Delivery<'_> {
    /// The person's own words, typed: what was held goes on with them.
    fn releases_held(&self) -> Option<i64> {
        self.written_at.filter(|_| !self.spoken)
    }

    /// Whether a person says it, who may try a usage limit at once: an answer
    /// to a card is theirs too.
    fn is_persons(&self) -> bool {
        let answer = || (self.entry_id).is_some_and(crate::ask_store::is_ask_delivery);
        self.written_at.is_some() || answer()
    }

    /// The held messages that go on with it.
    fn takes_along<'a>(
        &'a self,
        deps: &'a Deps,
        session_id: &'a str,
    ) -> BoxFuture<'a, Vec<crate::state::QueuedMessage>> {
        Box::pin(async move {
            let AgentMessage::User(user) = self.message else {
                return Vec::new();
            };
            let text = ContentBlock::join_text(&user.content);
            crate::held_queue::going_along(deps, session_id, &text).await
        })
    }

    /// What the turn that takes this send in keeps of it, `None` without a key.
    fn idem_record(&self, session_id: &str, turn_id: &str) -> Option<IdemRecord> {
        let entry_id = self.entry_id.filter(|_| self.keyed)?;
        Some(IdemRecord::of(
            session_id,
            turn_id,
            entry_id,
            self.message,
            self.written_at.is_some() && self.voice.is_none(),
        ))
    }
}

async fn delivery_guard(
    locks: &crate::locks::SessionLocks,
    session_id: &str,
    caller_holds_session_lock: bool,
) -> Option<crate::locks::LockGuard> {
    if caller_holds_session_lock {
        None
    } else {
        Some(locks.guard(session_id).await)
    }
}

async fn with_delivery_guard<T, F, Fut>(
    locks: &crate::locks::SessionLocks,
    session_id: &str,
    caller_holds_session_lock: bool,
    operation: F,
) -> T
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let _guard = delivery_guard(locks, session_id, caller_holds_session_lock).await;
    operation().await
}

// Record the route's final transcript identity before append or durable parking.
// Forwarded origin and metadata never participate in channel classification.
async fn record_recall_delivery(
    deps: &Deps,
    session_id: &str,
    d: &Delivery<'_>,
) -> Result<(), HarnessError> {
    if let Err(error) = crate::hooks::recall::record_delivery(deps, session_id, d).await {
        if d.continuation_entry_id.is_some() {
            return Err(error);
        }
        // Provenance storage unavailable, or an entry id re-delivered with new
        // text (a re-fired notice, a keyed retry): deliver normally and leave
        // the receipt as is. An append that keeps the stored entry still
        // matches it; otherwise the source resolves as unknown (rules only).
        // Memory enrichment must never block an ordinary send.
        tracing::warn!(session_id, %error, "recall receipt unavailable; delivering without recall authority");
    }
    Ok(())
}

/// The shared delivery tail of every turn-seeding path: park the message when a
/// step is streaming, else append it and CAS-seed the turn (or merge into the
/// running one). `start`, `inject` and the sub-agent spawn all end here, so
/// mid-stream parking, the merge double-check and the record shape are
/// identical for a user message, an observer's notification and a child's opening
/// task. Returns the outcome and the transcript entry id the message landed on.
pub(crate) async fn deliver(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
    options: TurnOptions,
    d: Delivery<'_>,
) -> Result<(StartOutcome, String), HarnessError> {
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    if d.skills_explicit {
        let active = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms)
            .await?
            .is_some_and(|record| !record.status.is_terminal());
        validate_active_skill_request(active, true)?;
    }
    if let Some((outcome, row_entry)) =
        boxed(|| try_enqueue(deps, cfg, session_id, &options, &d)).await?
    {
        return Ok((outcome, row_entry));
    }
    // Only the queue path mints e_q_ IDs. A direct append uses the session
    // manager's e_ format; caller-supplied IDs (including e_idem_) stay exact.
    // Freeze that identity before recording provenance or appending anything.
    let entry_id = d
        .entry_id
        .map(str::to_owned)
        .unwrap_or_else(|| format!("e_{}", uuid::Uuid::new_v4().simple()));
    let d = Delivery {
        entry_id: Some(&entry_id),
        ..d
    };
    record_recall_delivery(deps, session_id, &d).await?;
    let (at, held) = match d.releases_held() {
        Some(at) => (at, d.takes_along(deps, session_id).await),
        None => (0, Vec::new()),
    };
    // One turn can't read them all: the new one goes behind them, and the queue starts.
    let alone = !held.is_empty() && crate::stands_alone::is_among(deps, session_id).await;
    if alone && !d.caller_holds_session_lock {
        return queue_behind_held(deps, cfg, session_id, &options, &d, at).await;
    }
    let held_first = (!held.is_empty()).then_some(at);
    // Only what this send brings into the chat is owed a turn should it fail.
    let held = match held_first {
        Some(_) => crate::held_queue::not_in_chat(deps, session_id, held).await,
        None => held,
    };
    let delivered = append_and_seed(deps, cfg, session_id, options, &d, held_first).await;
    if delivered.is_err() && held_first.is_some() {
        Box::pin(with_delivery_guard(
            &deps.locks,
            session_id,
            d.caller_holds_session_lock,
            || crate::held_queue::answer_without(deps, session_id, at, &held),
        ))
        .await;
    }
    delivered
}

/// The person's message in a chat whose queue is held and has one that stands alone
/// ([`crate::stands_alone`]): it takes the last place, and the queue goes on as with
/// Resume. It runs with the chat's options, as any queued message does, unless the others
/// get a turn each: then so does this one.
fn queue_behind_held<'a>(
    deps: &'a Deps,
    cfg: &'a WorkerConfig,
    session_id: &'a str,
    options: &'a TurnOptions,
    d: &'a Delivery<'a>,
    at: i64,
) -> BoxFuture<'a, Result<(StartOutcome, String), HarnessError>> {
    Box::pin(async move {
        let entry_id = d.entry_id.unwrap_or_default().to_string();
        let stopped_at = last_turn(deps, session_id, None)
            .await?
            .and_then(|last| last.stopped_at);
        crate::held_queue::drop_delivered(deps, session_id).await?;
        let released = crate::held_queue::release_before(deps, session_id, at, stopped_at).await?;
        let after_turn = released.iter().any(|row| row.after_turn);
        let row = crate::state::QueuedMessage {
            id: entry_id.clone(),
            session_id: session_id.to_string(),
            message: d.message.clone(),
            entry_id: entry_id.clone(),
            origin: d.origin.cloned(),
            sender: d.sender.cloned(),
            channel: Some(d.channel),
            written_at: Some(deps.cancels.later_than(at, stopped_at)),
            turn_opts: None,
            voice: None,
            carry_on: options.carry_on,
            carry_on_at: options.carry_on_at,
            hold_on_restart: d.hold_on_restart || after_turn,
            held: false,
            held_for: None,
            editors: Vec::new(),
            alone: None,
            after_turn,
            model_follows: d.model_follows,
            picks: after_turn.then(|| crate::stands_alone::Picks::of(options)),
            queued_at: AgentMessage::now_ms(),
        };
        let timeout = cfg.session_timeout_ms;
        if let Err(error) = crate::state::enqueue_message(&deps.iii, &row, timeout).await {
            crate::held_queue::hold_again(deps, released).await;
            return Err(error);
        }
        if let Err(error) =
            crate::held_queue::resume_iii(deps, session_id, Release::Message, at).await
        {
            // Nothing would start it: whoever sent it has it, and hears why.
            crate::held_queue::hold_again(deps, released).await;
            crate::state::swap_queued(&deps.iii, &row, None, timeout).await?;
            return Err(error);
        }
        let turn = last_turn(deps, session_id, None).await?;
        let outcome = StartOutcome {
            session_id: session_id.to_string(),
            turn_id: turn.map(|last| last.turn_id).unwrap_or_default(),
            merged: false,
            queued: true,
            deduplicated: false,
            reasoning: None,
        };
        Ok((outcome, entry_id))
    })
}

/// The tail of [`deliver`] for a message no running turn takes: append it,
/// after the held ones it takes along (`held_first`: when it was written), and
/// seed or merge its turn.
fn append_and_seed<'a>(
    deps: &'a Deps,
    cfg: &'a WorkerConfig,
    session_id: &'a str,
    options: TurnOptions,
    d: &'a Delivery<'a>,
    held_first: Option<i64>,
) -> BoxFuture<'a, Result<(StartOutcome, String), HarnessError>> {
    Box::pin(async move {
        // Also while the held ones are written.
        let _arriving = deps.arriving.enter(session_id);
        // These checks read the turn under the lock its seed or merge takes, so
        // the message never lands on a turn they did not see. What was held promises
        // that turn on the record, which only the lock's holder writes.
        let names_a_folder = options.keeps_to_folder() || options.filesystem_root().is_some();
        let checks = d.skills_explicit || d.budget_ledger.is_some() || names_a_folder;
        let clearing = deps.clearing.contains(session_id);
        if checks || clearing || held_first.is_some() {
            return with_delivery_guard(
                &deps.locks,
                session_id,
                d.caller_holds_session_lock,
                || async move {
                    let topology = deps.topology.lock().await;
                    super::delete_session_tree::ensure_live(deps, session_id).await?;
                    let mut options = options;
                    let previous =
                        crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms)
                            .await?;
                    if let Some(previous) = previous.as_ref() {
                        refuse_other_ledger(previous, d.budget_ledger)?;
                        check_hold(previous, &options)?;
                    }
                    if let Some(at) = held_first {
                        crate::held_queue::deliver_first(deps, session_id, at).await?;
                    }
                    let session = deps.session().await;
                    let append = || {
                        session.append_from(
                            session_id, d.message, d.entry_id, None, d.origin, d.sender,
                        )
                    };
                    let appended = if d.skills_explicit {
                        boxed(|| {
                            append_explicit_after_terminal_rebase(
                                &mut options,
                                previous.as_ref(),
                                append,
                            )
                        })
                        .await?
                    } else {
                        append().await?
                    };
                    // As in ordinary delivery: topology guards liveness and the
                    // append, not the seed's enqueue retries.
                    drop(topology);
                    let outcome =
                        boxed(|| seed_or_merge(deps, cfg, session_id, options, d, false)).await?;
                    Ok((outcome, appended))
                },
            )
            .await;
        }
        let topology = deps.topology.lock().await;
        super::delete_session_tree::ensure_live(deps, session_id).await?;
        let appended = deps
            .session()
            .await
            .append_from(session_id, d.message, d.entry_id, None, d.origin, d.sender)
            .await?;
        drop(topology);
        // Every whole-record seed/merge writer uses the turn loop's session lock.
        // An in-turn send targeting its own session already holds that
        // non-reentrant lock; every other target acquires it here.
        let outcome =
            with_delivery_guard(&deps.locks, session_id, d.caller_holds_session_lock, || {
                // Boxed, as the others: a turn's records are large, and every send
                // carries this future.
                boxed(|| seed_or_merge(deps, cfg, session_id, options, d, false))
            })
            .await?;
        Ok((outcome, appended))
    })
}

pub(crate) fn normalize_message(input: MessageInput) -> Result<AgentMessage, HarnessError> {
    match input {
        MessageInput::Text(text) => Ok(AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content: vec![crate::types::content::ContentBlock::text(text)],
            timestamp: AgentMessage::now_ms(),
        })),
        MessageInput::Message(m) => match *m {
            mut m @ (AgentMessage::User(_) | AgentMessage::Custom(_)) => {
                crate::types::content::ContentBlock::drop_blank_text(m.content_mut());
                Ok(m)
            }
            other => Err(HarnessError::InvalidMessageRole(format!(
                "message role must be `user` or `custom`, got `{}`",
                other.role_str()
            ))),
        },
    }
}

/// First 30 chars of the user message, collapsed to a single line — the
/// `iii.tag.message` trace tag that labels message-grouped traces in the
/// console. `None` for non-user messages and empty text.
pub(crate) fn message_preview(message: &AgentMessage) -> Option<String> {
    const PREVIEW_CHARS: usize = 30;
    let AgentMessage::User(user) = message else {
        return None;
    };
    let text = words(&user.content);
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let preview: String = collapsed.chars().take(PREVIEW_CHARS).collect();
    (!preview.is_empty()).then_some(preview)
}

/// The model and provider a send runs on. A profile's model is
/// authoritative (Console locks its picker to the same value; this
/// server-side precedence keeps other callers from running the identity on
/// a different model, and catalog keys may carry `provider::model`, split
/// before routing). Then an explicit `model`, then the prior turn's, then
/// the named provider's declared default. A new session with none of those
/// is an error: the harness never picks a provider.
fn resolve_model_route(
    agent_route: Option<(String, Option<String>)>,
    req: &SendRequest,
    prev: Option<&TurnOptions>,
    provider_default_model: Option<String>,
) -> Result<(String, Option<String>), HarnessError> {
    Ok(match (agent_route, req.model.clone(), prev) {
        // A profile that names a plain router id leaves routing to the
        // router. The request's provider rides along only when the request
        // names that same model (a coherent pair, as in `spawn`): a provider
        // sent with another model, or guessed by a client, would pin the
        // profile's model to a provider that may not serve it.
        (Some((model, profile_provider)), req_model, _) => {
            let provider = profile_provider.or_else(|| {
                req.provider
                    .clone()
                    .filter(|_| req_model.as_deref() == Some(model.as_str()))
            });
            (model, provider)
        }
        (None, Some(model), _) => (model, req.provider.clone()),
        (None, None, Some(prev)) => (
            prev.model.clone(),
            req.provider.clone().or_else(|| prev.provider.clone()),
        ),
        (None, None, None) if provider_default_model.is_some() => (
            provider_default_model.expect("checked by the guard"),
            req.provider.clone(),
        ),
        (None, None, None) if req.session_id.is_some() => {
            return Err(HarnessError::InvalidRequest(
                "harness::send without `model` inherits from the session's prior \
                 turn, but this session has none — name a `model` (or a `provider` \
                 that declares a default model)"
                    .into(),
            ));
        }
        (None, None, None) => {
            return Err(HarnessError::InvalidRequest(
                "harness::send creating a NEW session requires `model`, or a `provider` \
                 that declares a default model (steering an existing session may omit both)"
                    .into(),
            ));
        }
    })
}

/// The provider's declared default thinking level, for a new session whose
/// send names neither reasoning field. `provider_defaults` is reused when the
/// model resolution already fetched it; otherwise the model's catalog entry
/// names the provider.
async fn provider_default_thinking(
    deps: &Deps,
    options: &TurnOptions,
    provider_defaults: Option<ProviderDefaults>,
) -> Option<ThinkingLevel> {
    if let Some(defaults) = provider_defaults {
        return defaults.default_thinking_level;
    }
    let router = deps.router().await;
    let provider = match &options.provider {
        Some(provider) => provider.clone(),
        None => router.models_get(None, &options.model).await?.provider,
    };
    router
        .provider_defaults(&provider)
        .await?
        .default_thinking_level
}

fn build_options(
    cfg: &WorkerConfig,
    req: &SendRequest,
    model: String,
    provider: Option<String>,
    agent: Option<&crate::agents::ResolvedAgent>,
    identity: &str,
) -> TurnOptions {
    let opts = req.options.clone().unwrap_or_default();
    let mut thinking_level = opts.thinking_level;
    // `{}` is the explicit reset; it reaches the router as no options at all.
    // The Claude Code account is the harness's to resolve when the turn
    // starts (chat-projects D139): a client's is dropped.
    let mut provider_options = opts
        .provider_options
        .map(|mut map| {
            crate::accounts::strip_account_option(&mut map);
            map
        })
        .filter(|map| !map.is_empty());
    let names_level = names_reasoning_level(
        thinking_level,
        provider_options.as_ref(),
        provider.as_deref(),
    );
    if let Some(agent) = agent.filter(|_| !names_level) {
        agent.apply_reasoning(
            provider.as_deref(),
            &mut thinking_level,
            &mut provider_options,
        );
    }
    TurnOptions {
        model,
        provider,
        // An agent profile supplies the prompt (validated exclusive with the
        // explicit prompt fields in resolve_send_agent) and IS the identity:
        // nothing built-in underneath.
        system_prompt: match agent {
            Some(a) => Some(a.prompt.clone()),
            None => prompt::resolve_system_prompt(
                opts.system_prompt,
                opts.system_prompt_strategy.unwrap_or_default(),
                identity,
            ),
        },
        system_prompt_ref: None,
        skills_prompt: None,
        skill_context: None,
        max_turns: opts.max_turns.unwrap_or(cfg.default_max_turns),
        max_output_tokens: opts.max_output_tokens,
        max_total_tokens: opts.max_total_tokens,
        max_cost_usd: opts.max_cost_usd,
        budget_root_session_id: None,
        // Set by `budget::prepare_root`, after the caller check.
        budget_ledger: None,
        thinking_level,
        provider_options,
        output: opts.output.unwrap_or_default(),
        functions: opts.functions,
        metadata: opts.metadata,
        agent: agent.map(|a| a.identity.clone()),
        max_validation_retries: opts
            .max_validation_retries
            .unwrap_or(cfg.max_validation_retries),
        max_transient_resumes: cfg.max_transient_resumes,
        preloaded_contracts: agent.map(|a| a.contract_digests.clone()),
        seeded_contracts: None,
        agent_extensions: Vec::new(),
        carry_on: opts.carry_on.unwrap_or_default(),
        news: false,
        carry_on_at: opts.carry_on.unwrap_or_default().then(AgentMessage::now_ms),
        // Resolved in `start` once the message is normalised.
        response_language: None,
        composer_args: None,
    }
}

/// The options a send that names nothing would start the session's next
/// turn on, after `prev`: its model, provider, reasoning, prompt, agent
/// identity, skills, policy, budget, language and composer args, with the
/// configured per-turn limits and none of the last send's own metadata, except
/// that its words were said aloud (`seed_new` keeps its working folder and what
/// marks a side chat that consults). `harness::retry` runs a failed turn again on
/// them (chat-projects §4.2.4), and `harness::resume` a stopped one, on what the person
/// has `picked` since; with the failed turn's output contract, the
/// part of the exchange it re-runs. The Claude Code account is left for the
/// turn's first step to resolve.
pub(crate) async fn next_turn_options(
    deps: &Deps,
    cfg: &WorkerConfig,
    prev: &TurnRecord,
    picked: &super::resume::Picked,
) -> Result<TurnOptions, HarnessError> {
    let req = SendRequest {
        session_id: Some(prev.session_id.clone()),
        message: MessageInput::Text(String::new()),
        model: picked.model.clone(),
        provider: picked.provider.clone(),
        idempotency_key: None,
        session: None,
        options: None,
        harness: None,
    };
    let functions = send_functions(cfg, &req, prev.options.functions.as_ref()).cloned();
    let (model, provider) = resolve_model_route(None, &req, Some(&prev.options), None)?;
    // The prompt is inherited below: no identity is resolved for it.
    let mut options = build_options(cfg, &req, model, provider, None, "");
    options.functions = functions;
    inherit_prior_system_prompt(&mut options, &prev.options);
    inherit_prior_reasoning(&mut options, &prev.options);
    // Together, as a send's: an effort left from before would beat the new level.
    if picked.names_effort() {
        options.thinking_level = picked.thinking_level;
        options.provider_options = picked.provider_options.clone();
    }
    boxed(|| prepare_skill_context(deps, &mut options, Some(&prev.options), None, true)).await?;
    options.response_language = prev.options.response_language.clone();
    options.composer_args = prev.options.composer_args.clone();
    options.output = prev.options.output.clone();
    crate::budget::prepare_root(deps, &prev.session_id, &mut options, Some(prev), None).await?;
    if let Some(provider_options) = options.provider_options.as_mut() {
        crate::accounts::strip_account_option(provider_options);
    }
    crate::side_chat::voice::keep(&mut options, &prev.options);
    Ok(options)
}

/// Merge the frozen agent display/configuration snapshot into session
/// metadata without disturbing console-owned or tenancy keys.
pub(crate) fn session_metadata_with_agent(
    metadata: Option<Value>,
    agent: Option<&crate::agents::ResolvedAgent>,
) -> Option<Value> {
    let Some(agent) = agent else {
        return metadata;
    };
    let mut object = metadata
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    object.insert("agent_profile".into(), agent.session_metadata());
    Some(Value::Object(object))
}

/// The keys a session's stored metadata should carry of the turn it starts
/// on, for clients that read a chat's folder and model from the session and
/// not from its turns (the console's `fs_scope.root` and `model`): the root
/// the turn runs in (the send's own, else the prior turn's, else the stack's
/// default for a brand-new session; a send that clears `fs_scope` on purpose
/// mirrors no root), and the model as the console's catalog key
/// (`provider::model`, or the router id alone when routing is automatic). A
/// side chat is locked to its conversation's model and names none itself.
fn session_route_mirror(
    options: &TurnOptions,
    prev: Option<&TurnOptions>,
    default_root: Option<&str>,
    is_side_chat: bool,
) -> serde_json::Map<String, Value> {
    let mut mirror = serde_json::Map::new();
    let names_fs_scope = options
        .metadata
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key(crate::types::turn::FS_SCOPE_KEY));
    let root = options.filesystem_root().or_else(|| {
        if names_fs_scope {
            None
        } else if let Some(prev) = prev {
            prev.filesystem_root()
        } else {
            default_root
        }
    });
    if let Some(root) = root {
        mirror.extend(
            crate::types::turn::fs_scope_metadata(root)
                .as_object()
                .cloned()
                .unwrap_or_default(),
        );
    }
    if !is_side_chat && !options.model.is_empty() {
        mirror.insert(
            "model".into(),
            Value::String(session_model_key(
                &options.model,
                options.provider.as_deref(),
            )),
        );
    }
    mirror
}

/// A model as the console's catalog key, the value its `model` metadata
/// holds: `provider::model`, or the router id alone when routing is
/// automatic.
pub(crate) fn session_model_key(model: &str, provider: Option<&str>) -> String {
    match provider {
        Some(provider) => format!("{provider}::{model}"),
        None => model.to_string(),
    }
}

/// Merge `mirror` into session metadata under the keys it does not name yet.
pub(crate) fn session_metadata_with_mirror(
    metadata: Option<Value>,
    mirror: &serde_json::Map<String, Value>,
) -> Option<Value> {
    if mirror.is_empty() {
        return metadata;
    }
    let mut object = metadata
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    for (key, value) in mirror {
        object.entry(key.clone()).or_insert_with(|| value.clone());
    }
    Some(Value::Object(object))
}

/// Mirror the pinned response language into session metadata (applied when
/// the session is created; `start` merges it into an existing one), so it
/// outlives the turn record and clients can read it.
fn session_metadata_with_language(
    metadata: Option<Value>,
    language: Option<&ResponseLanguage>,
) -> Option<Value> {
    let Some(language) = language else {
        return metadata;
    };
    let mut object = metadata
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    object.insert(
        crate::language::METADATA_KEY.into(),
        crate::language::metadata_value(language),
    );
    Some(Value::Object(object))
}

/// The session's response language for this send: the one its metadata pins,
/// else the prior turn's, else detected from this message — the first one
/// whose prose is long enough to tell (`None` waits for a later message).
/// Once pinned it never changes here; an explicit "answer in Portuguese" is
/// the prompt's rule to honor.
fn resolve_response_language(
    stored: Option<ResponseLanguage>,
    prev: Option<&TurnOptions>,
    message: &AgentMessage,
) -> Option<ResponseLanguage> {
    stored
        .or_else(|| prev.and_then(|options| options.response_language.clone()))
        .or_else(|| crate::language::detect(message))
}

/// The dispatch policy a send runs under — and the one its profile's
/// preloaded contracts freeze against. An explicit `options.functions` (even
/// `{ allow: [] }`, the deliberate strip) wins. A steer otherwise keeps the
/// prior turn's policy whole: `functions` is fail-closed, so `None` on a fresh
/// steer record would silently DISARM a live run. A prior policy that asks the
/// person stays too, unless the send brings another that asks
/// ([`TurnOptions::keep_asking_as`]). A profile send with neither
/// gets the configured default instead of deny-all — an identity picked to DO
/// something must be able to dispatch. A plain new send stays `None`.
/// `prev` and `options.agent` are mutually exclusive (`agent_send_id`).
fn send_functions<'a>(
    cfg: &'a WorkerConfig,
    req: &'a SendRequest,
    prev_functions: Option<&'a FunctionPolicy>,
) -> Option<&'a FunctionPolicy> {
    let options = req.options.as_ref();
    let sent = options.and_then(|o| o.functions.as_ref());
    prev_functions
        .filter(|prev| prev.asks() && !sent.is_some_and(|sent| sent.replaces(prev)))
        .or(sent)
        .or(prev_functions)
        .or_else(|| {
            options
                .and_then(|o| o.agent.as_ref())
                .and(cfg.default_functions.as_ref())
        })
}

/// Give the session's last turn, if `concerns` says so of it, the policy
/// `change` makes of its own, under the turn's writer lock.
async fn change_last_policy(
    deps: &Deps,
    session_id: &str,
    caller_holds_session_lock: bool,
    concerns: impl FnOnce(&TurnRecord) -> bool,
    change: impl FnOnce(Option<FunctionPolicy>) -> Option<FunctionPolicy>,
) -> Result<(), HarnessError> {
    let _guard = delivery_guard(&deps.locks, session_id, caller_holds_session_lock).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    let last = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
    let Some(mut last) = last.filter(concerns) else {
        return Ok(());
    };
    let changed = change(last.options.functions.clone());
    if last.options.functions == changed {
        return Ok(());
    }
    last.options.functions = changed;
    last.functions_acknowledged = None;
    if !last.status.is_terminal() {
        last.updated_at = AgentMessage::now_ms();
    }
    crate::state::put_turn(&deps.iii, &last, timeout).await
}

/// A later send that keeps the frozen identity (names no prompt field) stays
/// inside its profile's `functions_policy`: an explicit `options.functions`
/// wins over the prior turn's policy, so without this `allow: ["*"]` would
/// undo the profile. A prompt field sheds the identity, and the ceiling with
/// it. Idempotent, so an inherited (already clamped) policy is unchanged.
fn clamp_to_inherited_profile(
    functions: &mut Option<FunctionPolicy>,
    req: &SendRequest,
    prev: Option<&TurnRecord>,
) {
    if let Some(ceiling) = prev
        .filter(|_| prompt_fields_omitted(req.options.as_ref()))
        .and_then(|p| p.options.agent.as_ref())
        .and_then(|agent| agent.functions_policy.as_ref())
    {
        policy::clamp_to(functions, ceiling);
    }
}

fn cap_side_chat_functions(functions: &mut Option<FunctionPolicy>, ceiling: &[String]) -> bool {
    let Some(functions) = functions else {
        return false;
    };
    let before = functions.clone();
    policy::CompiledPolicy::from(Some(functions)).restrict(functions, ceiling);
    *functions != before
}

/// Refusal for a `skills` change on a session that has no skill context: a
/// legacy session, or one started as a profile with `skills_index: false`.
const NO_SKILL_CONTEXT: &str = "cannot change `skills` on a legacy session or one whose agent profile \
     sets `skills_index: false`; start a new session to use the names-only skill index";

fn select_skill_context(
    previous: Option<&TurnOptions>,
    requested: Option<&[String]>,
    view: &crate::skills::EffectiveView,
    index: bool,
) -> Result<Option<SkillContext>, HarnessError> {
    match previous.and_then(|options| options.skill_context.as_ref()) {
        Some(previous) => Ok(Some(crate::skills::next_context(previous, requested))),
        None if previous.is_some() && requested.is_some() => {
            Err(HarnessError::InvalidRequest(NO_SKILL_CONTEXT.into()))
        }
        None if previous.is_some() => Ok(None),
        // A `skills_index: false` profile starts with no index; the profile
        // beats an explicit `options.skills` on the opening send.
        None if !index => Ok(None),
        None => Ok(Some(crate::skills::new_context(requested, view))),
    }
}

pub(crate) fn validate_active_skill_request(
    active: bool,
    explicit: bool,
) -> Result<(), HarnessError> {
    if active && explicit {
        return Err(HarnessError::InvalidRequest(
            "cannot change `skills` while the session turn is active; retry after the turn finishes"
                .into(),
        ));
    }
    Ok(())
}

fn resolve_send_gate(
    idempotent: Option<IdemRecord>,
    requested_session_id: Option<&str>,
    active: bool,
    skills_explicit: bool,
) -> Result<Option<StartOutcome>, HarnessError> {
    if let Some(existing) = idempotent {
        validate_idempotency_session(&existing, requested_session_id)?;
        return Ok(Some(StartOutcome::deduplicated(&existing)));
    }
    validate_active_skill_request(active, skills_explicit)?;
    Ok(None)
}

/// The earlier send with this key: as it was noted, else as the session's
/// turn took it in, when the harness died before noting it.
async fn known_send(
    deps: &Deps,
    key: &str,
    turn: Option<&TurnRecord>,
    timeout_ms: u64,
) -> Result<Option<IdemRecord>, HarnessError> {
    if let Some(noted) = crate::state::get_idem(&deps.iii, key, timeout_ms).await? {
        return Ok(Some(noted));
    }
    let entry_id = ids::idem_user_entry_id(key);
    let taken = turn.and_then(|turn| turn.took(&entry_id));
    if let Some(send) = taken {
        crate::state::note_sends(&deps.iii, std::slice::from_ref(send), timeout_ms).await;
    }
    Ok(taken.cloned())
}

pub(crate) fn validate_idempotency_session(
    existing: &IdemRecord,
    requested_session_id: Option<&str>,
) -> Result<(), HarnessError> {
    if requested_session_id.is_some_and(|requested| requested != existing.session_id) {
        return Err(HarnessError::InvalidRequest(
            "idempotency key belongs to another session".into(),
        ));
    }
    Ok(())
}

fn merge_explicit_skill_filter(
    active: &mut TurnOptions,
    requested: &TurnOptions,
    explicit: bool,
) -> Result<bool, HarnessError> {
    if !explicit {
        return Ok(false);
    }
    let requested = requested
        .skill_context
        .as_ref()
        .ok_or_else(|| HarnessError::InvalidRequest(NO_SKILL_CONTEXT.into()))?;
    let active = active
        .skill_context
        .as_mut()
        .ok_or_else(|| HarnessError::InvalidRequest(NO_SKILL_CONTEXT.into()))?;
    if active.filter == requested.filter {
        return Ok(false);
    }
    active.filter = requested.filter.clone();
    Ok(true)
}

pub(crate) async fn prepare_skill_context(
    deps: &Deps,
    options: &mut TurnOptions,
    previous: Option<&TurnOptions>,
    requested: Option<&[String]>,
    index: bool,
) -> Result<(), HarnessError> {
    let functions = deps.functions().await;
    let skills = deps.skills().await;
    let policy = policy::CompiledPolicy::from(options.functions.as_ref());
    let view = crate::skills::effective_view(&skills, requested, &policy, &functions.functions);
    options.skill_context = select_skill_context(previous, requested, &view, index)?;
    if options.skill_context.is_none() {
        options.skills_prompt = previous.and_then(|options| options.skills_prompt.clone());
    } else {
        options.skills_prompt = None;
    }
    Ok(())
}

/// The catalog row a folder conversation's preload is sized by: the model's,
/// else for an id several providers serve (a send that names no provider)
/// the row with the smallest input window, so the block fits whichever
/// answers. A model the router does not list, or a lookup that failed, has
/// none and gets no preload; a failure is a warning, the router being
/// absent or stalled.
pub(crate) fn folder_preload_model(
    model_id: &str,
    lookup: crate::clients::router::ModelLookup,
) -> Option<Model> {
    use crate::clients::router::ModelLookup;
    match lookup {
        ModelLookup::Found(model) => Some(*model),
        ModelLookup::Shared(rows) => {
            let smallest = rows.into_iter().min_by_key(crate::subagent::input_window)?;
            tracing::info!(
                model = %model_id,
                provider = %smallest.provider,
                "folder preload sized by the smallest window of the providers serving this model id"
            );
            Some(smallest)
        }
        ModelLookup::Unlisted => {
            tracing::info!(model = %model_id, "no folder preload: the router does not list the model");
            None
        }
        ModelLookup::Failed(error) => {
            tracing::warn!(
                model = %model_id,
                %error,
                "no folder preload: the model's catalog lookup failed"
            );
            None
        }
    }
}

/// Seed a folder conversation's first turn with the `folder_preload`
/// contracts present on the engine and allowed by its policy, next to a
/// profile's own preload (chat-ux W3.1). `model` is the conversation's
/// catalog row: the block takes at most
/// [`folder_preload_budget`](crate::subagent::folder_preload_budget) of its
/// window, the list's last contracts left out first. Best effort: nothing
/// resolvable, or nothing that fits, seeds nothing.
pub(crate) async fn seed_folder_contracts(
    deps: &Deps,
    cfg: &WorkerConfig,
    options: &mut TurnOptions,
    model: Option<&Model>,
) {
    let ids = crate::subagent::folder_contract_ids(
        &cfg.folder_preload,
        options.functions.as_ref(),
        options.preloaded_contracts.as_ref(),
    );
    let budget = crate::subagent::folder_preload_budget(model);
    if budget == 0 && !ids.is_empty() && model.is_some() {
        tracing::debug!(
            model = %options.model,
            "no folder preload: the model's input window is under 32,000 tokens"
        );
    }
    let policy = crate::policy::CompiledPolicy::from(options.functions.as_ref());
    let (block, digests) = crate::subagent::seed_contracts_within(
        deps,
        ids,
        &policy,
        crate::subagent::FOLDER_SEED_SCOPE,
        Some(budget),
    )
    .await;
    if block.is_none() {
        return;
    }
    options.seeded_contracts = block;
    options
        .preloaded_contracts
        .get_or_insert_with(BTreeMap::new)
        .extend(digests);
}

/// True when the send names neither `system_prompt` nor
/// `system_prompt_strategy` — the condition under which an existing session
/// inherits the prior turn's prompt instead of resolving fresh.
fn prompt_fields_omitted(opts: Option<&SendOptions>) -> bool {
    opts.is_none_or(|o| o.system_prompt.is_none() && o.system_prompt_strategy.is_none())
}

/// A send that names no prompt fields inherits the prior turn's RESOLVED
/// system prompt, the same way model/provider/functions are inherited. A
/// prior `disabled` turn's `None` inherits too — disabled stays disabled.
/// Any explicit prompt field resolves fresh; a bare `system_prompt_strategy`
/// is the reset-to-default escape hatch. The frozen agent identity travels
/// with the prompt: inherited together, shed together (an explicit prompt
/// field also drops the identity).
fn inherit_prior_system_prompt(options: &mut TurnOptions, prev: &TurnOptions) {
    inherit_prior_identity(options, prev);
    options.skills_prompt = prev.skills_prompt.clone();
}

/// [`inherit_prior_system_prompt`] without `skills_prompt`, which a seed over
/// a finished turn leaves to its skill rebase.
fn inherit_prior_identity(options: &mut TurnOptions, prev: &TurnOptions) {
    options.system_prompt = prev.system_prompt.clone();
    options.agent = prev.agent.clone();
    options.preloaded_contracts = prev.preloaded_contracts.clone();
    options.seeded_contracts = prev.seeded_contracts.clone();
    options.agent_extensions = prev.agent_extensions.clone();
}

/// True when a send names neither `thinking_level` nor `provider_options` —
/// the condition under which an existing session keeps the prior turn's
/// reasoning instead of falling back to the provider default.
fn reasoning_fields_omitted(opts: Option<&SendOptions>) -> bool {
    opts.is_none_or(|o| o.thinking_level.is_none() && o.provider_options.is_none())
}

/// True when a send names its own effort, which then beats the profile's
/// `reasoning_effort`: `thinking_level`, or a native `reasoning_effort` /
/// `thinking` under the turn's provider (under any provider when routing is
/// automatic). Unlike `reasoning_fields_omitted`, an account-only or
/// unrelated `provider_options` does not count.
fn names_reasoning_level(
    level: Option<ThinkingLevel>,
    provider_options: Option<&BTreeMap<String, Value>>,
    provider: Option<&str>,
) -> bool {
    level.is_some()
        || provider_options
            .into_iter()
            .flatten()
            .filter(|(id, _)| provider.is_none_or(|p| p == id.as_str()))
            .any(|(_, v)| {
                // A JSON null names no level, so it keeps the profile's.
                ["reasoning_effort", "thinking"]
                    .iter()
                    .any(|key| v.get(key).is_some_and(|x| !x.is_null()))
            })
}

/// Reasoning is sticky like model and prompt: a silent effort change also
/// busts the provider's messages cache. The two fields travel as one unit so
/// a stale native effort never overrides an explicit `thinking_level` (the
/// same rule as `subagent::child_reasoning`).
fn inherit_prior_reasoning(options: &mut TurnOptions, prev: &TurnOptions) {
    options.thinking_level = prev.thinking_level;
    options.provider_options = prev.provider_options.clone();
}

/// Who a conversation that a person can answer is, with what the harness says
/// of the functions that are there: `agent`, whose words get that, or else the
/// default, which is the answer. The person's own default is left alone.
/// `prev`, `json`: as for [`with_lines`].
pub(crate) async fn identity(
    deps: &Deps,
    functions: Option<&FunctionPolicy>,
    prev: Option<&TurnOptions>,
    json: bool,
    agent: Option<&mut crate::agents::ResolvedAgent>,
) -> String {
    if let Some(agent) = agent {
        let iiis = agent.iiis_words;
        agent.prompt = with_lines(deps, functions, prev, iiis, json, &agent.prompt).await;
        return String::new();
    }
    let default = prompt::effective_default(deps).await;
    match default.stored {
        true => default.identity,
        false => with_lines(deps, functions, prev, true, json, &default.identity).await,
    }
}

/// `prompt`, and what the harness says of the functions that the engine has
/// and `functions` offers. `iiis`: the words are iii's own. Under a profile
/// that a person or another kit wrote goes only what is for every profile.
/// `json`: the turn owes a JSON value, so no person answers it. The first
/// prompt of a conversation decides all that: one that is resolved again
/// (`prev`) keeps what the conversation has.
pub(super) async fn with_lines(
    deps: &Deps,
    functions: Option<&FunctionPolicy>,
    prev: Option<&TurnOptions>,
    iiis: bool,
    json: bool,
    prompt: &str,
) -> String {
    if let Some(prev) = prev {
        let had = prev.system_prompt.as_deref();
        return prompt::with_lines(prompt, |line| {
            (iiis || line.every_profile) && line.is_in(had)
        });
    }
    let registry = deps.functions().await;
    let policy = crate::policy::CompiledPolicy::from(functions);
    prompt::with_lines(prompt, |line| {
        (iiis || line.every_profile)
            && !(json && line.asks)
            && registry.lists(line.function)
            && policy.offers(line.function)
    })
}

/// Resolve `options.agent` for this send, or `None` when absent, clamping
/// `functions` to the profile's `functions_policy`. Validation happens before
/// any session/budget side effects.
async fn resolve_send_agent(
    deps: &Deps,
    cfg: &WorkerConfig,
    req: &SendRequest,
    prev: Option<&TurnRecord>,
    functions: &mut Option<FunctionPolicy>,
) -> Result<Option<crate::agents::ResolvedAgent>, HarnessError> {
    let Some(id) = agent_send_id(req.options.as_ref(), prev.is_some())? else {
        return Ok(None);
    };
    crate::agents::resolve(deps, cfg, id, functions)
        .await
        .map(Some)
}

/// The pre-fetch half of agent-send validation: which id (if any) this send
/// resolves, or why it may not name one.
fn agent_send_id(
    options: Option<&SendOptions>,
    has_prev: bool,
) -> Result<Option<&str>, HarnessError> {
    let Some(id) = options.and_then(|o| o.agent.as_deref()) else {
        return Ok(None);
    };
    if has_prev {
        return Err(HarnessError::InvalidRequest(
            "`options.agent` applies only when starting a session; later sends inherit the \
             frozen identity — start a new session to use a different agent profile"
                .into(),
        ));
    }
    if !prompt_fields_omitted(options) {
        return Err(HarnessError::InvalidRequest(
            "`options.agent` selects an agent profile that supplies the system prompt; drop `system_prompt` / \
             `system_prompt_strategy` or drop `agent`"
                .into(),
        ));
    }
    Ok(Some(id))
}

/// The next turn of a session works in the folder of the one before it, unless it names
/// another, stays held to it as that was, and asks the person where that did.
pub(crate) fn keep_place(options: &mut TurnOptions, prior: &TurnOptions) {
    inherit_prior_filesystem_root(options, prior);
    options.keep_asking_as(prior.functions.as_ref());
    options.stay_held_as(prior);
}

/// A send whose metadata does not name the `fs_scope` key inherits the prior
/// turn's working directory — the same omitted-field rule as model, prompt,
/// and policy. The working-dir line in the system prompt must not flip when a
/// client omits `fs_scope` on a later send (it invalidates the provider's
/// prompt-cache prefix). An explicit `fs_scope` — even an empty `{}` — is an
/// intentional clear and blocks inheritance.
///
/// Called through [`keep_place`] only, for a turn that is about to start and with the
/// record it follows: an inherited root must never travel into the active-turn
/// merge path, where `refresh_filesystem_root_from` would let a stale
/// inherited value overwrite a root the running turn just changed.
fn inherit_prior_filesystem_root(options: &mut TurnOptions, prev: &TurnOptions) {
    let names_fs_scope = options
        .metadata
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|m| m.contains_key(crate::types::turn::FS_SCOPE_KEY));
    if names_fs_scope {
        return;
    }
    if let Some(root) = prev.filesystem_root() {
        options.set_filesystem_root(root);
    }
}

/// Default a BRAND-NEW session's working directory (MOT-3897): when the very
/// first turn arrives without `metadata.fs_scope.root`, scope it to the
/// configured default (the stack's launch folder). Existing sessions are never
/// retroactively scoped — their unscoped turns stay unscoped — and an explicit
/// root on the send always wins.
fn apply_default_filesystem_root(
    options: &mut TurnOptions,
    is_new_session: bool,
    default_root: Option<&str>,
) {
    if !is_new_session || options.filesystem_root().is_some() {
        return;
    }
    if let Some(root) = default_root {
        options.set_filesystem_root(root);
    }
}

/// Session metadata: what holds the session to its folder, as its last turn
/// was held. `session::fork` copies it with the rest, so a copy stays held
/// whatever becomes of the conversation it was made from.
const HELD_TO_FOLDER: &str = "held_to_folder";

/// What holds a session with no turn yet, which is what a copy is: it has the
/// words of a conversation and would otherwise start with whatever its message
/// brings. Its own metadata says so, or, in a copy of a conversation no turn
/// of this version ran in, the last turn of that one.
async fn hold_of_a_copy(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
) -> Result<Option<Hold>, HarnessError> {
    let session = deps.session().await;
    let mut seen = std::collections::BTreeSet::new();
    let mut at = session_id.to_string();
    // A copy of a copy of a copy, none of which was written in.
    while seen.insert(at.clone()) {
        let Some((source, metadata)) = session.origin(&at).await? else {
            return Ok(None);
        };
        if let Some(hold) = metadata.get(HELD_TO_FOLDER) {
            // One that can't be read holds the session to nothing at all.
            return Ok(Some(
                serde_json::from_value(hold.clone()).unwrap_or_default(),
            ));
        }
        let Some(source) = source else {
            return Ok(None);
        };
        let turn = crate::state::get_turn(&deps.iii, &source, cfg.session_timeout_ms).await?;
        if let Some(turn) = turn {
            return Ok(turn.options.hold());
        }
        at = source;
    }
    Ok(None)
}

/// Write what holds this turn into its session's metadata, for the copies a
/// person makes of it, and give a copy that says it only reads its own name
/// there. Best effort: a copy also looks at the conversation it came from.
async fn say_what_holds(deps: &Deps, session_id: &str, hold: &Hold) {
    let session = deps.session().await;
    let write = async {
        let Some((_, metadata)) = session.origin(session_id).await? else {
            return Ok(());
        };
        let mut patch = MetaPatch::default().quiet();
        let hold = json!(hold);
        if metadata.get(HELD_TO_FOLDER) != Some(&hold) {
            patch.set.insert(HELD_TO_FOLDER.into(), hold);
        }
        let named = metadata.get(HELD_TO_READS).and_then(Value::as_str);
        if named.is_some_and(|of| of != session_id) {
            patch.set.insert(HELD_TO_READS.into(), json!(session_id));
        }
        if !patch.set.is_empty() {
            session.patch_meta(session_id, &patch).await?;
        }
        Ok::<_, HarnessError>(())
    };
    if let Err(error) = write.await {
        tracing::warn!(session_id, %error, "could not write what holds the session to its folder");
    }
}

/// The turn CAS + merge double-check (harness.md § Concurrency & steering).
/// `queued`: the message waits in the queue, and the turn takes it from there.
/// Callers box it: it holds several turn records, and every way to start a
/// turn (a send, a spawn, an observer's fire) wraps it many calls deep.
async fn seed_or_merge(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
    mut options: TurnOptions,
    d: &Delivery<'_>,
    queued: bool,
) -> Result<StartOutcome, HarnessError> {
    let skills_explicit = d.skills_explicit;
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    let existing = crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    // The same send twice at once: the other one came first.
    if let (Some(turn), Some(id)) = (&existing, d.entry_id)
        && let Some(send) = turn.took(id)
    {
        return Ok(StartOutcome::deduplicated(send));
    }
    let copy = match &existing {
        None => hold_of_a_copy(deps, cfg, session_id).await?,
        Some(_) => None,
    };
    if let Some(hold) = &copy {
        check_folder(hold, &options)?;
        options.stay_held_by(hold);
    }
    apply_default_filesystem_root(
        &mut options,
        existing.is_none() && copy.is_none(),
        cfg.resolved_default_filesystem_root().as_deref(),
    );
    // Nobody sits in front of news that starts a turn of its own.
    let news = d.channel == DeliveryChannel::Notification
        && Box::pin(crate::limit_wait::may_wait(deps, session_id)).await;
    match existing {
        Some(rec) if !rec.status.is_terminal() => {
            // Merge path: the message is already appended; the running loop's
            // steering check folds it in. Double-check the record didn't go
            // terminal in the append window.
            let recheck =
                crate::state::get_turn(&deps.iii, session_id, cfg.session_timeout_ms).await?;
            match recheck {
                Some(mut r) if !r.status.is_terminal() => {
                    check_hold(&r, &options)?;
                    // The merged turn takes an observer's fire: it reads the entry
                    // at its next step, and predates the claim.
                    let changed = r.options.refresh_filesystem_root_from(&options)
                        | r.options.adopt_response_language_from(&options)
                        | crate::side_chat::voice::adopt(&mut r.options, &options)
                        | (!queued && r.options.carry_on_with(options.carry_on_at))
                        | merge_explicit_skill_filter(&mut r.options, &options, skills_explicit)?
                        | crate::bindings::note_fired_observer(
                            &mut r,
                            d.entry_id.unwrap_or_default(),
                            d.origin,
                        );
                    // For the end of a turn stopped before it reads this
                    // (`TurnRecord::written_after_stop`). A queued one has it
                    // on its row, and the person can still take that back.
                    let after_stop = |at| deps.cancels.later_than(at, r.stopped_at);
                    let written_at = d.written_at.filter(|_| !queued).map(after_stop);
                    r.written_at = r.written_at.max(written_at);
                    r.asked_now |= written_at.is_some() && !options.carry_on;
                    let send = d.idem_record(session_id, &r.turn_id).filter(|_| !queued);
                    if changed || written_at.is_some() || send.is_some() {
                        r.sends.extend(send);
                        r.updated_at = AgentMessage::now_ms();
                        crate::state::put_turn(&deps.iii, &r, cfg.session_timeout_ms).await?;
                    }
                    if !queued
                        && crate::steered::is_listed(Some(d.channel), d.origin)
                        && let Some(entry_id) = d.entry_id
                    {
                        crate::steered::taken(deps, session_id, &r.turn_id, entry_id, false).await;
                    }
                    Ok(StartOutcome {
                        session_id: session_id.to_string(),
                        turn_id: r.turn_id,
                        merged: true,
                        queued: false,
                        deduplicated: false,
                        reasoning: None,
                    })
                }
                recheck => {
                    let previous = latest_seed_record(&rec, recheck.as_ref());
                    if news {
                        options.carry_on_news(AgentMessage::now_ms());
                    }
                    rebase_seed_options(&mut options, Some(previous), d)?;
                    boxed(|| {
                        seed_new(
                            deps,
                            cfg,
                            session_id,
                            options,
                            Some(previous),
                            Opening::of(session_id, d, queued),
                            d.lineage,
                        )
                    })
                    .await
                }
            }
        }
        previous => {
            if news {
                options.carry_on_news(AgentMessage::now_ms());
            }
            rebase_seed_options(&mut options, previous.as_ref(), d)?;
            boxed(|| {
                seed_new(
                    deps,
                    cfg,
                    session_id,
                    options,
                    previous.as_ref(),
                    Opening::of(session_id, d, queued),
                    d.lineage,
                )
            })
            .await
        }
    }
}

/// A seed takes what the record it seeds over holds now, not what the send
/// read at its start: the skill state and, for a send that inherited it, the
/// prompt identity, which that turn may have extended in between.
fn rebase_seed_options(
    options: &mut TurnOptions,
    previous: Option<&TurnRecord>,
    d: &Delivery<'_>,
) -> Result<(), HarnessError> {
    // Only while that record runs as the agent the send inherited: the
    // send's function ceiling was clamped to that agent at its start.
    if d.inherits_prompt
        && let Some(previous) = previous
        && previous.options.agent == options.agent
    {
        inherit_prior_identity(options, &previous.options);
    }
    if !d.skills_explicit {
        rebase_terminal_skill_options(options, previous, false)?;
    }
    Ok(())
}

fn rebase_terminal_skill_options(
    options: &mut TurnOptions,
    previous: Option<&TurnRecord>,
    skills_explicit: bool,
) -> Result<(), HarnessError> {
    let Some(previous) = previous else {
        return Ok(());
    };
    if skills_explicit {
        let invalid_legacy_change = || HarnessError::InvalidRequest(NO_SKILL_CONTEXT.into());
        let filter = options
            .skill_context
            .as_ref()
            .ok_or_else(&invalid_legacy_change)?
            .filter
            .clone();
        let mut context = previous
            .options
            .skill_context
            .clone()
            .ok_or_else(&invalid_legacy_change)?;
        context.filter = filter;
        options.skill_context = Some(context);
        options.skills_prompt = previous.options.skills_prompt.clone();
        return Ok(());
    }
    options.skill_context = previous.options.skill_context.clone();
    options.skills_prompt = previous.options.skills_prompt.clone();
    Ok(())
}

async fn append_explicit_after_terminal_rebase<F, Fut>(
    options: &mut TurnOptions,
    previous: Option<&TurnRecord>,
    append: F,
) -> Result<String, HarnessError>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<String, HarnessError>>,
{
    validate_active_skill_request(
        previous.is_some_and(|record| !record.status.is_terminal()),
        true,
    )?;
    rebase_terminal_skill_options(options, previous, true)?;
    append().await
}

/// What a new turn opens with.
#[derive(Default)]
pub(crate) struct Opening {
    pub preview: Option<String>,
    /// See [`TurnRecord::written_at`].
    pub written_at: Option<i64>,
    /// The send that opens it, for [`TurnRecord::sends`]: the turn has its id
    /// only once it is seeded.
    pub send: Option<IdemRecord>,
    /// Who starts it, for a chat that waits for its usage limit.
    pub by: crate::limit_wait::Trier,
    /// See [`TurnRecord::asked_now`].
    pub asked_now: bool,
}

impl Opening {
    fn of(session_id: &str, d: &Delivery<'_>, queued: bool) -> Self {
        Self {
            preview: message_preview(d.message),
            written_at: d.written_at,
            // Whoever takes a queued message off the queue notes its key.
            send: d.idem_record(session_id, "").filter(|_| !queued),
            by: Default::default(),
            asked_now: false,
        }
    }
}

/// Seed a fresh turn record and enqueue its first step. Exposed to the turn
/// loop's finalize-drain reseed path (`turn_loop::reseed_after_finalize_drain`)
/// so a notification that parked during a turn's final step gets a turn to
/// react to it, instead of being drained to the transcript and stranded.
/// The contract ledger a new turn starts from: the prior turn's sources
/// carry over, but their re-fetch counts are per turn.
fn carried_contract_ledger(
    prior: Option<&TurnRecord>,
) -> BTreeMap<String, FunctionContractLedgerEntry> {
    let mut ledger = prior
        .map(|record| record.function_contract_ledger.clone())
        .unwrap_or_default();
    for entry in ledger.values_mut() {
        entry.repeats = 0;
    }
    ledger
}

/// The function digests a new turn starts from. They are only comparable
/// under the policy they were taken with: a send that changes
/// `options.functions` starts unstamped (the next step stamps silently)
/// instead of reading the functions the new policy denies as gone. The policy
/// change itself reaches the model as the runtime-context notice.
fn carried_functions_acknowledged(
    prior: Option<&TurnRecord>,
    options: &TurnOptions,
) -> Option<Vec<u32>> {
    prior
        .filter(|record| record.options.functions == options.functions)
        .and_then(|record| record.functions_acknowledged.clone())
}

pub(crate) async fn seed_new(
    deps: &Deps,
    cfg: &WorkerConfig,
    session_id: &str,
    mut options: TurnOptions,
    prior: Option<&TurnRecord>,
    opening: Opening,
    lineage: &TurnLineage,
) -> Result<StartOutcome, HarnessError> {
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    if let Some(prior) = prior {
        check_hold(prior, &options)?;
        keep_place(&mut options, &prior.options);
        // A pinned language outlives every turn of its session, whichever
        // path seeds the next one.
        if options.response_language.is_none() {
            options.response_language = prior.options.response_language.clone();
        }
        // So does a run ledger: a parentless spawn that re-tasks the session
        // names none, and an in-turn one keeps the target's, not its parent's.
        if prior.options.budget_ledger.is_some() {
            options.budget_ledger = prior.options.budget_ledger.clone();
        }
    }
    // Boxed: every way to start a turn wraps this future.
    boxed(|| crate::side_chat::consult::keep_mark(deps, session_id, prior, &mut options)).await?;
    if let Some(hold) = options.hold() {
        say_what_holds(deps, session_id, &hold).await;
    }
    let lineage = lineage.for_seed(prior);
    let turn_id = ids::new_turn_id();
    let now = AgentMessage::now_ms();
    let functions_acknowledged = carried_functions_acknowledged(prior, &options);
    let function_contract_ledger = carried_contract_ledger(prior);
    let skill_ack = prior.and_then(|record| record.skill_ack.clone());
    let skills_started = prior.is_some_and(|record| record.skills_started);
    let sends = opening.send.into_iter().map(|send| IdemRecord {
        turn_id: turn_id.clone(),
        ..send
    });
    let sends = sends.collect();
    // The stop that only ended the compaction after the turn before is not
    // about this one: what came before it counts as written with it.
    let spent = prior.filter(|prior| prior.compaction_stopped);
    let spent = spent.and_then(|prior| prior.written_at);
    let written_at = opening.written_at.map(|at| spent.map_or(at, |s| s.max(at)));
    // A stop that came after the message is about its turn too, also when it
    // came too early to find one: the turn starts stopped.
    let stopped_since = || deps.cancels.stopped_since(session_id, written_at);
    let stopped_at = stopped_since();
    let stopper = || deps.cancels.stopper_since(session_id, written_at);
    let record = TurnRecord {
        turn_id: turn_id.clone(),
        session_id: session_id.to_string(),
        recall_context: None,
        recall_sent: false,
        status: TurnStatus::Running,
        step: 0,
        turn_count: 0,
        depth: lineage.depth,
        message_preview: opening.preview,
        abort: stopped_at.is_some(),
        exchange_finished: false,
        continues: false,
        owes_completion: false,
        reseed_queue_id: prior
            .filter(|r| r.continues)
            .and_then(|r| r.reseed_queue_id.clone()),
        queue_next: false,
        fired_observers: Vec::new(),
        watermark_entry_id: None,
        stream_request_id: None,
        options,
        calls: Default::default(),
        parent: lineage.parent.clone(),
        display_parent_session_id: lineage.display_parent_session_id.clone(),
        functions_acknowledged,
        function_contract_ledger,
        // Per turn: a new message may have changed what failed before.
        failed_calls: Default::default(),
        skill_ack,
        skills_started,
        context_snapshot: None,
        // The hooks are the session's, not the turn's: a new turn's first
        // step reserves what the last one measured instead of the flat 256.
        pre_generate_hook_tokens: prior.and_then(|record| record.pre_generate_hook_tokens),
        result: None,
        result_error: None,
        stop_reason: None,
        failure: None,
        account: None,
        // Resolved at the first step.
        autocompact: None,
        compacting: None,
        compaction_stopped: false,
        stopped_at,
        stopped_by: stopper(),
        written_at,
        opened_at: written_at,
        asked_now: opening.asked_now,
        sends,
        dispatch_only_functions: lineage.dispatch_only_functions.clone(),
        native_names: Default::default(),
        validation_retries: 0,
        transient_resumes: 0,
        transient_resumes_total: 0,
        length_cuts: 0,
        native_json_refused: false,
        ask_step: None,
        ask_seen_step: None,
        kept_reply: None,
        created_at: now,
        updated_at: now,
    };
    if let Some(prior) = prior {
        // Boxed for the same reason.
        let timeout = cfg.session_timeout_ms;
        boxed(|| crate::state::note_sends(&deps.iii, prior.taken(), timeout)).await;
    }
    Box::pin(crate::limit_wait::starting(deps, session_id, opening.by)).await?;
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
    // One that comes just now reads the record after it noted itself, so it
    // finds this turn or is found here.
    if let Some(asked_at) = stopped_since() {
        deps.cancels.stop(&turn_id, asked_at, stopper().as_ref());
    }
    if let Err(error) = turn_loop::enqueue_step(
        &deps.iii,
        session_id,
        &turn_id,
        0,
        record.message_preview.as_deref(),
        lineage.depth,
    )
    .await
    {
        // The record is already `Running`; left as is, no step would ever run
        // it and the session would stay "working" with its messages parked.
        // Finalize it as failed so the error is visible and the session
        // accepts new sends.
        let mut record = record;
        // Whoever sent it hears the error, and sends it again or not.
        record.options.carry_on &= opening.by == crate::limit_wait::Trier::Harness;
        boxed(|| turn_loop::fail_unenqueued_turn(deps, &mut record, &error)).await;
        return Err(error);
    }
    Ok(StartOutcome {
        session_id: session_id.to_string(),
        turn_id,
        merged: false,
        queued: false,
        deduplicated: false,
        reasoning: None,
    })
}

#[cfg(test)]
#[path = "send_delivery_tests.rs"]
mod tests_delivery;

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture is as much a message as a text; a custom row is a note of a
    /// client's own.
    #[test]
    fn a_persons_message_needs_no_text() {
        let send = |message: Value| -> SendRequest {
            let req = serde_json::json!({"session_id": "s", "message": message,
                "idempotency_key": "msg-1"});
            serde_json::from_value(req).unwrap()
        };
        let picture = send(serde_json::json!({"role": "user", "timestamp": 1,
            "content": [{"type": "image", "mime": "image/png", "data": "aGk="}]}));
        assert!(is_person(None, &picture));
        assert_eq!(person_text(true, &picture), None);
        let note = send(
            serde_json::json!({"role": "custom", "custom_type": "notice",
            "timestamp": 1, "content": [{"type": "text", "text": "hi"}]}),
        );
        assert!(!is_person(None, &note));
    }

    fn ctx(
        metadata: Option<Value>,
        activation: bool,
        worker: Option<&str>,
    ) -> iii_sdk::InvocationCtx {
        iii_sdk::InvocationCtx {
            function_id: crate::functions::SEND_ID.into(),
            invocation_id: "inv".into(),
            caller: worker.map(|name| iii_sdk::protocol::Caller {
                worker_name: Some(name.into()),
                ..Default::default()
            }),
            activation: activation.then(|| iii_sdk::protocol::Activation {
                observer_id: "obs".into(),
                activation_id: None,
            }),
            observe_depth: 0,
            metadata,
            traceparent: None,
            baggage: None,
        }
    }

    // Prevents: a send that is no person's message settling the cards of the
    // iii model (only a person's own text answers one).
    #[test]
    fn only_a_persons_text_to_an_existing_session_answers_a_card() {
        let send = |value: Value| -> SendRequest { serde_json::from_value(value).unwrap() };
        let person_text = |ctx: Option<&iii_sdk::InvocationCtx>, req: &SendRequest| {
            person_text(is_person(ctx, req), req)
        };
        let text = send(serde_json::json!({"session_id": "s",
            "message": " Builds: Isolate \n", "idempotency_key": "msg-1"}));
        assert_eq!(person_text(None, &text).as_deref(), Some("Builds: Isolate"));
        let app = ctx(Some(serde_json::json!({"k": 1})), false, Some("iii-app"));
        assert_eq!(
            person_text(Some(&app), &text).as_deref(),
            Some("Builds: Isolate")
        );
        let stamped = ctx(
            Some(crate::clients::engine::session_stamp("agent")),
            false,
            None,
        );
        assert_eq!(person_text(Some(&stamped), &text), None);
        assert_eq!(person_text(Some(&ctx(None, true, None)), &text), None);
        for worker in AUTOMATED_SENDERS {
            let automated = ctx(None, false, Some(worker));
            assert_eq!(person_text(Some(&automated), &text), None, "{worker}");
        }
        let queued = ctx(None, false, Some("queue"));
        assert_eq!(person_text(Some(&queued), &text), None);
        for other in [
            serde_json::json!({"session_id": "s", "message": "Builds: Isolate"}),
            serde_json::json!({"message": "Builds: Isolate", "idempotency_key": "msg-1"}),
            serde_json::json!({"session_id": "s", "message": "/compact", "idempotency_key": "msg-1"}),
            serde_json::json!({"session_id": "s", "message": "/clear", "idempotency_key": "msg-1"}),
            serde_json::json!({"session_id": "s", "message": "Builds: Isolate",
                "idempotency_key": "msg-1", "options": {"voice": {}}}),
            serde_json::json!({"session_id": "s", "message": "   ", "idempotency_key": "msg-1"}),
            serde_json::json!({"session_id": "s", "idempotency_key": "msg-1",
                "message": {"role": "custom", "custom_type": "note",
                "content": [{"type": "text", "text": "x"}], "timestamp": 1}}),
        ] {
            assert_eq!(person_text(None, &send(other.clone())), None, "{other}");
        }
    }

    /// Prevents: a worker that sends with a key of its own, as one that tries
    /// again does, taken for a person, with what it quotes left as it is.
    #[test]
    fn only_what_a_person_writes_with_is_not_cut() {
        let send = |key: Option<&str>| -> SendRequest {
            serde_json::from_value(serde_json::json!({ "session_id": "s",
                "message": "charge 71 failed", "idempotency_key": key }))
            .unwrap()
        };
        let keyed = send(Some("charge-71"));
        for name in [
            "ide-android-ab12-9f3c01aa",
            "ide-apple-ab12-9f3c01aa",
            "iii-desktop-9f3c01aa",
            "harness-tui-9f3c",
            "browser:9f3c",
            "slack",
            "telegram-bot",
            "voice",
            "provider-claude-code",
        ] {
            assert!(typed(Some(&ctx(None, false, Some(name))), &keyed), "{name}");
            // One of an agent, made through it.
            let stamp = crate::clients::engine::session_stamp("agent");
            assert!(
                !typed(Some(&ctx(Some(stamp), false, Some(name))), &keyed),
                "{name}"
            );
        }
        for name in [
            "payments",
            "browser",
            "slack-2",
            "my-iii-desktop-1",
            "queue",
        ] {
            assert!(
                !typed(Some(&ctx(None, false, Some(name))), &keyed),
                "{name}"
            );
        }
        assert!(!typed(Some(&ctx(None, false, None)), &keyed));
        assert!(!typed(None, &keyed));
        assert!(!typed(Some(&ctx(None, false, Some("slack"))), &send(None)));
    }

    fn catalog_model(row: serde_json::Value) -> Model {
        let mut base = serde_json::json!({
            "id": "m", "provider": "p", "context_window": 1000, "max_output_tokens": 100
        });
        base.as_object_mut()
            .unwrap()
            .extend(row.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    /// chat-ux W3.1: the folder preload is sized by the model's row; an id
    /// two providers serve by the smaller window; an unlisted model, or a
    /// lookup that failed, has no row and gets no preload.
    #[test]
    fn the_folder_preload_is_sized_by_the_smallest_serving_window() {
        use crate::clients::router::ModelLookup;
        let kimi = catalog_model(serde_json::json!({
            "id": "kimi-k2.6", "provider": "kimi",
            "context_window": 262_144, "max_output_tokens": 32_768
        }));
        let opencode = catalog_model(serde_json::json!({
            "id": "kimi-k2.6", "provider": "opencode-go",
            "context_window": 262_144, "max_output_tokens": 65_536
        }));
        assert_eq!(
            folder_preload_model("kimi-k2.6", ModelLookup::Found(Box::new(kimi.clone()))),
            Some(kimi.clone())
        );
        assert_eq!(
            folder_preload_model(
                "kimi-k2.6",
                ModelLookup::Shared(vec![kimi.clone(), opencode.clone()])
            ),
            Some(opencode)
        );
        assert_eq!(folder_preload_model("m", ModelLookup::Unlisted), None);
        assert_eq!(
            folder_preload_model("m", ModelLookup::Failed("timed out".into())),
            None
        );
    }

    #[test]
    fn lowest_takes_the_first_native_effort_other_than_none() {
        // Codex: the API rejects `minimal`, so the ladder starts at `low`.
        let codex = catalog_model(serde_json::json!({
            "supports_thinking": true,
            "reasoning_efforts": [{"effort": "low"}, {"effort": "medium"}, {"effort": "max"}]
        }));
        assert_eq!(
            lowest_reasoning(&codex),
            ResolvedReasoning {
                thinking_level: Some(ThinkingLevel::Low),
                reasoning_effort: Some("low".into()),
            }
        );
        let with_none = catalog_model(serde_json::json!({
            "supports_thinking": true,
            "reasoning_efforts": [{"effort": "none"}, {"effort": "minimal"}, {"effort": "low"}]
        }));
        assert_eq!(
            lowest_reasoning(&with_none).reasoning_effort.as_deref(),
            Some("minimal")
        );
    }

    #[test]
    fn lowest_without_a_native_list_is_minimal_and_without_reasoning_is_default() {
        let flag_only = catalog_model(serde_json::json!({ "supports_thinking": true }));
        assert_eq!(
            lowest_reasoning(&flag_only),
            ResolvedReasoning {
                thinking_level: Some(ThinkingLevel::Minimal),
                reasoning_effort: None,
            }
        );
        let fixed = catalog_model(serde_json::json!({ "supports_thinking": false }));
        assert_eq!(lowest_reasoning(&fixed), ResolvedReasoning::default());
        let unknown = catalog_model(serde_json::json!({}));
        assert_eq!(lowest_reasoning(&unknown), ResolvedReasoning::default());
    }

    #[test]
    fn a_resolved_native_effort_rides_under_the_provider() {
        let mut options = bare_options();
        options.thinking_level = Some(ThinkingLevel::High);
        let resolved = ResolvedReasoning {
            thinking_level: Some(ThinkingLevel::Low),
            reasoning_effort: Some("low".into()),
        };
        apply_resolved_reasoning(&mut options, "openai-codex", &resolved);
        assert_eq!(options.thinking_level, Some(ThinkingLevel::Low));
        assert_eq!(
            options.provider_options,
            Some(BTreeMap::from([(
                "openai-codex".to_string(),
                serde_json::json!({ "reasoning_effort": "low" })
            )]))
        );
        apply_resolved_reasoning(&mut options, "openai-codex", &ResolvedReasoning::default());
        assert_eq!(options.thinking_level, None);
        assert_eq!(options.provider_options, None);
    }

    #[test]
    fn a_resolved_effort_keeps_the_speed_sent_with_it() {
        let mut options = bare_options();
        options.provider_options = Some(BTreeMap::from([(
            "anthropic".to_string(),
            serde_json::json!({ "speed": "fast", "reasoning_effort": "high" }),
        )]));
        let resolved = ResolvedReasoning {
            thinking_level: Some(ThinkingLevel::Low),
            reasoning_effort: Some("low".into()),
        };
        apply_resolved_reasoning(&mut options, "anthropic", &resolved);
        assert_eq!(
            options.provider_options,
            Some(BTreeMap::from([(
                "anthropic".to_string(),
                serde_json::json!({ "speed": "fast", "reasoning_effort": "low" })
            )]))
        );
        // An effort-less preset clears only the reasoning keys.
        apply_resolved_reasoning(&mut options, "anthropic", &ResolvedReasoning::default());
        assert_eq!(
            options.provider_options,
            Some(BTreeMap::from([(
                "anthropic".to_string(),
                serde_json::json!({ "speed": "fast" })
            )]))
        );
    }

    #[test]
    fn only_reasoning_keys_count_as_a_native_effort() {
        let speed_only = BTreeMap::from([(
            "anthropic".to_string(),
            serde_json::json!({ "speed": "fast", "prompt_cache_key": "k" }),
        )]);
        assert!(!names_native_reasoning(Some(&speed_only)));
        assert!(!names_native_reasoning(None));
        assert!(!names_native_reasoning(Some(&BTreeMap::new())));
        let effort = BTreeMap::from([(
            "openai".to_string(),
            serde_json::json!({ "reasoning_effort": "high", "speed": "fast" }),
        )]);
        assert!(names_native_reasoning(Some(&effort)));
        let thinking = BTreeMap::from([(
            "custom".to_string(),
            serde_json::json!({ "thinking": "enabled" }),
        )]);
        assert!(names_native_reasoning(Some(&thinking)));
    }

    #[test]
    fn the_reasoning_preset_reads_lowest_on_the_wire() {
        let options: SendOptions =
            serde_json::from_value(serde_json::json!({ "reasoning": "lowest" })).unwrap();
        assert_eq!(options.reasoning, Some(ReasoningPreset::Lowest));
        assert!(reasoning_fields_omitted(Some(&options)));
    }
    use iii_helpers::observability::opentelemetry::Context;
    use iii_helpers::observability::opentelemetry::trace::{
        TraceContextExt, Tracer, TracerProvider,
    };
    use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SimpleSpanProcessor};
    use std::sync::Arc;

    fn language(code: &str, name: &str) -> ResponseLanguage {
        ResponseLanguage {
            code: code.into(),
            name: name.into(),
        }
    }

    #[test]
    fn the_response_language_is_pinned_once_and_then_inherited() {
        let long = normalize_message(MessageInput::Text(
            "Explain this project and help me decide what to work on next.".into(),
        ))
        .unwrap();
        let short = normalize_message(MessageInput::Text("ok".into())).unwrap();
        let english = language("eng", "English");
        let portuguese = language("por", "Portuguese");

        // First message with enough prose: detected.
        assert_eq!(
            resolve_response_language(None, None, &long),
            Some(english.clone())
        );
        // Too short: left unset, to be retried on the next message.
        assert_eq!(resolve_response_language(None, None, &short), None);
        // Pinned on the session: never re-detected from a later message.
        let mut prev = options_with(None);
        prev.response_language = Some(portuguese.clone());
        assert_eq!(
            resolve_response_language(None, Some(&prev), &long),
            Some(portuguese.clone())
        );
        // Session metadata (the durable mirror) wins over the turn record.
        assert_eq!(
            resolve_response_language(Some(english.clone()), Some(&prev), &short),
            Some(english.clone())
        );
        // A prior turn that never pinned one still lets this message pin it.
        assert_eq!(
            resolve_response_language(None, Some(&options_with(None)), &long),
            Some(english)
        );
    }

    #[test]
    fn the_response_language_is_mirrored_into_session_metadata() {
        let english = language("eng", "English");
        assert_eq!(session_metadata_with_language(None, None), None);
        let merged = session_metadata_with_language(
            Some(serde_json::json!({ "parent_session_id": "s_parent" })),
            Some(&english),
        )
        .unwrap();
        assert_eq!(merged["parent_session_id"], "s_parent");
        assert_eq!(
            crate::language::from_metadata(merged.as_object().unwrap()),
            Some(english)
        );
    }

    #[test]
    fn a_new_session_mirrors_its_folder_and_model_into_its_metadata() {
        // A workflow node: the folder on the send, a provider-routed model.
        let mut options = options_with(None);
        options.model = "claude-code/claude-haiku-5-5".into();
        options.provider = Some("claude-code".into());
        options.set_filesystem_root("/home/u/proj");
        let mirror = session_route_mirror(&options, None, Some("/default"), false);
        assert_eq!(
            Value::Object(mirror.clone()),
            serde_json::json!({
                "fs_scope": { "root": "/home/u/proj" },
                "model": "claude-code::claude-code/claude-haiku-5-5",
            })
        );
        let merged = session_metadata_with_mirror(
            Some(serde_json::json!({ "parent_session_id": "s_parent", "model": "kept" })),
            &mirror,
        )
        .unwrap();
        // A key the session already names (a console draft) is kept.
        assert_eq!(merged["parent_session_id"], "s_parent");
        assert_eq!(merged["model"], "kept");
        assert_eq!(merged["fs_scope"]["root"], "/home/u/proj");
        assert_eq!(
            session_metadata_with_mirror(None, &serde_json::Map::new()),
            None
        );
    }

    #[test]
    fn the_mirrored_folder_is_the_one_the_turn_runs_in() {
        // No folder on the send: a brand-new session runs in the stack's
        // default folder, a later send in the prior turn's.
        let mut options = options_with(None);
        options.provider = None;
        let mirror = session_route_mirror(&options, None, Some("/default"), false);
        assert_eq!(mirror["fs_scope"]["root"], "/default");
        assert_eq!(mirror["model"], "m");
        let mut prior = options_with(None);
        prior.set_filesystem_root("/prior");
        let mirror = session_route_mirror(&options, Some(&prior), Some("/default"), false);
        assert_eq!(mirror["fs_scope"]["root"], "/prior");
        // An explicit empty `fs_scope` clears the folder on purpose.
        options.metadata = Some(serde_json::json!({ "fs_scope": {} }));
        let mirror = session_route_mirror(&options, Some(&prior), Some("/default"), false);
        assert!(!mirror.contains_key("fs_scope"));
        // A side chat runs on its conversation's model and names none.
        let mirror = session_route_mirror(&options, None, None, true);
        assert!(mirror.is_empty());
    }

    #[test]
    fn a_queued_steer_reaches_a_running_turn_only_to_pin_a_first_language() {
        let running = options_with(None);
        let mut incoming = options_with(None);
        assert!(!merge_refresh_needed(&running, &incoming));
        incoming.response_language = Some(language("eng", "English"));
        assert!(merge_refresh_needed(&running, &incoming));
        let mut pinned = options_with(None);
        pinned.response_language = Some(language("por", "Portuguese"));
        assert!(!merge_refresh_needed(&pinned, &incoming));
    }

    /// Prevents: a started chat's composer picks read from a stale
    /// `session.metadata` the send carries instead of the stored session.
    #[test]
    fn session_settings_come_from_the_stored_session_first() {
        let stored = serde_json::json!({ "profile_args": { "workflow": { "finish": "pr" } } });
        let stored = stored.as_object().unwrap();
        let init = SessionInit {
            metadata: Some(
                serde_json::json!({ "profile_args": { "workflow": { "finish": "keep" } } }),
            ),
            ..SessionInit::default()
        };
        assert_eq!(send_metadata(Some(stored), Some(&init)), Some(stored));
        let created = send_metadata(None, Some(&init)).unwrap();
        assert_eq!(
            crate::composer_args::from_metadata(created, Some("workflow")).as_deref(),
            Some("finish=keep")
        );
        let not_an_object = SessionInit {
            metadata: Some(serde_json::json!("x")),
            ..SessionInit::default()
        };
        assert_eq!(send_metadata(None, Some(&not_an_object)), None);
        assert_eq!(send_metadata(None, None), None);
    }

    #[test]
    fn composer_args_never_reach_a_running_turn() {
        let mut running = options_with(None);
        running.composer_args = Some("approve=on".into());
        let mut incoming = options_with(None);
        incoming.composer_args = Some("finish=pr".into());
        assert!(!merge_refresh_needed(&running, &incoming));
        incoming.response_language = Some(language("eng", "English"));
        assert!(running.adopt_response_language_from(&incoming));
        assert_eq!(running.composer_args.as_deref(), Some("approve=on"));
    }

    #[tokio::test]
    async fn a_retried_turn_keeps_its_composer_args() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let mut prev = crate::types::turn::tests::record();
        prev.options.composer_args = Some("approve=on".into());
        let options = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            next_turn_options(&deps, &WorkerConfig::default(), &prev, &Default::default()),
        )
        .await
        .expect("no engine call")
        .unwrap();
        assert_eq!(options.composer_args.as_deref(), Some("approve=on"));
    }

    // Prevents: a chat that goes on with the old effort after the person picked another.
    #[tokio::test]
    async fn a_turn_that_goes_on_takes_the_effort_picked_since() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let effort = |level: &str| {
            let options = serde_json::json!({ "openai": { "reasoning_effort": level } });
            serde_json::from_value::<BTreeMap<String, Value>>(options).unwrap()
        };
        let mut prev = crate::types::turn::tests::record();
        prev.options.thinking_level = Some(ThinkingLevel::High);
        prev.options.provider_options = Some(effort("high"));
        let picked = |value: Value| serde_json::from_value(value).unwrap();
        for (picked, level, native) in [
            (
                serde_json::json!({}),
                Some(ThinkingLevel::High),
                Some(effort("high")),
            ),
            (
                serde_json::json!({ "thinking_level": "low" }),
                Some(ThinkingLevel::Low),
                None,
            ),
            (
                serde_json::json!({ "provider_options": effort("max") }),
                None,
                Some(effort("max")),
            ),
        ]
        .map(|(value, level, native)| (picked(value), level, native))
        {
            let cfg = WorkerConfig::default();
            let next = next_turn_options(&deps, &cfg, &prev, &picked);
            let next = tokio::time::timeout(std::time::Duration::from_secs(2), next)
                .await
                .expect("no engine call")
                .unwrap();
            assert_eq!(
                (next.thinking_level, next.provider_options),
                (level, native)
            );
        }
    }

    #[test]
    fn a_reused_session_must_be_writable() {
        let metadata = |value: Value| value.as_object().unwrap().clone();
        assert!(ensure_writable(&metadata(serde_json::json!({})), "s").is_ok());
        assert!(ensure_writable(&metadata(serde_json::json!({"read_only": false})), "s").is_ok());
        let error =
            ensure_writable(&metadata(serde_json::json!({"read_only": true})), "s").unwrap_err();
        assert!(error.to_string().contains("read-only"), "{error}");
    }

    fn failed_send_session_attribute(result: Result<(), HarnessError>) -> Option<String> {
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_span_processor(SimpleSpanProcessor::new(exporter.clone()))
            .build();
        let tracer = provider.tracer("harness-send-test");
        let span = tracer.start("execute harness::send");
        let guard = Context::new().with_span(span).attach();

        let _ = tag_failed_send_with_session("session-filter-test", result);

        drop(guard);
        exporter
            .get_finished_spans()
            .expect("exporter")
            .into_iter()
            .next()
            .and_then(|span| {
                span.attributes
                    .into_iter()
                    .find(|attribute| attribute.key.as_str() == "iii.session.id")
                    .map(|attribute| attribute.value.as_str().to_string())
            })
    }

    fn send_span_message_tag(message: &AgentMessage) -> Option<String> {
        let exporter = InMemorySpanExporter::default();
        let provider = SdkTracerProvider::builder()
            .with_span_processor(SimpleSpanProcessor::new(exporter.clone()))
            .build();
        let tracer = provider.tracer("harness-send-test");
        let span = tracer.start("execute harness::send");
        let guard = Context::new().with_span(span).attach();

        tag_send_span_with_message(message);

        drop(guard);
        exporter
            .get_finished_spans()
            .expect("exporter")
            .into_iter()
            .next()
            .and_then(|span| {
                span.attributes
                    .into_iter()
                    .find(|attribute| attribute.key.as_str() == "iii.tag.message")
                    .map(|attribute| attribute.value.as_str().to_string())
            })
    }

    #[test]
    fn send_root_span_carries_the_message_preview_label() {
        let user = normalize_message(MessageInput::Text(
            "help me implement the traces v2 new tags please".into(),
        ))
        .unwrap();
        assert_eq!(
            send_span_message_tag(&user).as_deref(),
            Some("help me implement the traces v"),
        );

        // Nothing to label: a blank message leaves the span untouched.
        let blank = normalize_message(MessageInput::Text("   ".into())).unwrap();
        assert_eq!(send_span_message_tag(&blank), None);
    }

    #[test]
    fn failed_send_is_attributed_to_its_session_without_tagging_successes() {
        assert_eq!(failed_send_session_attribute(Ok(())), None);
        assert_eq!(
            failed_send_session_attribute(Err(HarnessError::Dependency(
                "enqueue harness::turn failed".into(),
            ))),
            Some("session-filter-test".into()),
        );
    }

    #[tokio::test]
    async fn omitted_delivery_cannot_overwrite_an_explicit_filter_writer() {
        let locks = crate::locks::SessionLocks::new();
        let explicit_guard = delivery_guard(&locks, "s", false)
            .await
            .expect("external delivery acquires the session lock");
        let mut durable = (false, Some(vec!["old".to_string()]));
        let stale_omitted_filter = durable.1.clone();
        let mut omitted_guard = Box::pin(delivery_guard(&locks, "s", false));

        let blocked = tokio::select! {
            biased;
            _ = &mut omitted_guard => false,
            _ = tokio::task::yield_now() => true,
        };
        assert!(blocked, "omitted writer must wait for the explicit writer");

        durable = (true, Some(vec!["requested".to_string()]));
        drop(explicit_guard);
        let _omitted_guard = omitted_guard
            .await
            .expect("omitted delivery uses the same session lock");
        if !durable.0 {
            durable = (true, stale_omitted_filter);
        }

        assert_eq!(durable.1, Some(vec!["requested".to_string()]));
    }

    #[tokio::test]
    async fn delivery_skips_reacquiring_a_session_lock_its_caller_owns() {
        let locks = crate::locks::SessionLocks::new();
        let _held = locks.guard("s").await;

        let guard = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            delivery_guard(&locks, "s", true),
        )
        .await
        .expect("owned-lock delivery must not deadlock");

        assert!(guard.is_none());
    }

    #[tokio::test]
    async fn queued_terminal_recheck_waits_for_the_explicit_filter_writer() {
        let locks = crate::locks::SessionLocks::new();
        let explicit_guard = delivery_guard(&locks, "s", false)
            .await
            .expect("explicit writer acquires the session lock");
        let durable_filter = Arc::new(tokio::sync::Mutex::new(Some(vec!["old".to_string()])));
        let queued_filter = durable_filter.clone();
        let mut queued_recheck = Box::pin(with_delivery_guard(
            &locks,
            "s",
            false,
            move || async move { queued_filter.lock().await.clone() },
        ));

        let blocked = tokio::select! {
            biased;
            _ = &mut queued_recheck => false,
            _ = tokio::task::yield_now() => true,
        };
        assert!(blocked, "queued terminal recheck must wait");

        *durable_filter.lock().await = Some(vec!["requested".to_string()]);
        drop(explicit_guard);

        assert_eq!(queued_recheck.await, Some(vec!["requested".to_string()]));
    }

    #[tokio::test]
    async fn live_queue_root_refresh_cannot_restore_a_stale_skill_filter() {
        let mut stale_recheck = options_with(None);
        stale_recheck.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("frozen".into()),
            baseline_ref: None,
        });
        stale_recheck.set_filesystem_root("/old");
        let mut incoming = stale_recheck.clone();
        incoming.set_filesystem_root("/new");
        assert!(filesystem_root_refresh_needed(&stale_recheck, &incoming));

        let locks = crate::locks::SessionLocks::new();
        let explicit_guard = delivery_guard(&locks, "s", false)
            .await
            .expect("explicit writer acquires the session lock");
        let durable = Arc::new(tokio::sync::Mutex::new(stale_recheck));
        let queued_durable = durable.clone();
        let mut queued_refresh = Box::pin(with_delivery_guard(&locks, "s", false, move || {
            let incoming = incoming.clone();
            async move {
                let mut current = queued_durable.lock().await;
                current.refresh_filesystem_root_from(&incoming);
                current.clone()
            }
        }));

        let blocked = tokio::select! {
            biased;
            _ = &mut queued_refresh => false,
            _ = tokio::task::yield_now() => true,
        };
        assert!(
            blocked,
            "live queue refresh must wait for the explicit writer"
        );
        durable.lock().await.skill_context.as_mut().unwrap().filter =
            Some(vec!["requested".into()]);
        drop(explicit_guard);

        let refreshed = queued_refresh.await;
        assert_eq!(refreshed.filesystem_root(), Some("/new"));
        assert_eq!(
            refreshed.skill_context.unwrap().filter,
            Some(vec!["requested".into()])
        );
    }

    #[tokio::test]
    async fn trusted_same_session_send_inherits_the_callers_lock() {
        let locks = crate::locks::SessionLocks::new();
        let _held = locks.guard("s_caller").await;
        let owns_target = caller_holds_target_session_lock("s_caller", Some("s_caller"), true);
        assert!(owns_target);
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(50),
                delivery_guard(&locks, "s_caller", owns_target),
            )
            .await
            .expect("same-session delivery must not deadlock")
            .is_none()
        );
    }

    #[tokio::test]
    async fn trusted_other_session_send_acquires_the_target_lock() {
        let locks = crate::locks::SessionLocks::new();
        let _held = locks.guard("s_caller").await;
        let owns_target = caller_holds_target_session_lock("s_caller", Some("s_other"), true);
        assert!(!owns_target);
        assert!(
            delivery_guard(&locks, "s_other", owns_target)
                .await
                .is_some()
        );
        assert!(!caller_holds_target_session_lock(
            "s_caller",
            Some("s_caller"),
            false
        ));
    }

    #[test]
    fn string_message_becomes_user_text() {
        let m = normalize_message(MessageInput::Text("hi".into())).unwrap();
        assert!(matches!(m, AgentMessage::User(_)));
    }

    /// MOT-4640: the advertised `message`/`task` schema is a plain string —
    /// none of the transcript types leak into the request schemas — while
    /// the runtime keeps accepting a structured `user` message.
    #[test]
    fn message_input_schema_is_a_string_and_hides_the_transcript_tree() {
        fn root_schema<T: JsonSchema>() -> Value {
            let schema = schemars::r#gen::SchemaSettings::draft07()
                .into_generator()
                .into_root_schema_for::<T>();
            serde_json::to_value(schema).unwrap()
        }
        let send = root_schema::<SendRequest>();
        let spawn = root_schema::<crate::functions::spawn::SpawnRequest>();
        assert_eq!(send["properties"]["message"]["type"], "string");
        assert_eq!(spawn["properties"]["task"]["type"], "string");
        for (label, schema) in [("send", &send), ("spawn", &spawn)] {
            let defs = schema["definitions"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for leaked in [
                "MessageInput",
                "AgentMessage",
                "UserMessage",
                "CustomMessage",
                "AssistantMessage",
                "FunctionResultMessage",
                "ContentBlock",
                "Usage",
                "StopReason",
                "ErrorKind",
            ] {
                assert!(
                    !defs.contains_key(leaked),
                    "{label} schema still defines {leaked}"
                );
            }
        }

        // Every real spawn payload from the MOT-4638 corpus still validates.
        let corpus: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/function_contracts_corpus.json"
        )))
        .unwrap();
        let compiled = jsonschema::JSONSchema::compile(&spawn).unwrap();
        let spawns: Vec<&Value> = corpus["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["function"] == "harness::spawn")
            .map(|c| &c["payload"])
            .collect();
        assert!(spawns.len() >= 20, "corpus lost its spawn payloads");
        // One captured payload names an icon outside `SubagentIcon`; that
        // rejection predates this change, so only `task` verdicts are pinned.
        let mut valid = 0;
        for payload in spawns {
            match compiled.validate(payload) {
                Ok(()) => valid += 1,
                Err(errors) => {
                    for error in errors {
                        let path = error.instance_path.to_string();
                        assert!(
                            !path.starts_with("/task"),
                            "task rejected: {error} in {payload}"
                        );
                    }
                }
            }
        }
        assert!(valid >= 20, "only {valid} corpus spawns validate");

        // Compatibility path: a structured user message (what the console
        // sends for `#file(...)` attachments) still deserializes and normalizes.
        let structured: MessageInput = serde_json::from_value(serde_json::json!({
            "role": "user",
            "content": [{"type": "text", "text": "hi"}],
            "timestamp": 1
        }))
        .unwrap();
        assert!(matches!(structured, MessageInput::Message(_)));
        assert!(matches!(
            normalize_message(structured).unwrap(),
            AgentMessage::User(_)
        ));
    }

    #[test]
    fn a_picture_with_no_words_is_stored_without_a_blank_text_block() {
        let message = |content: serde_json::Value| {
            let input = serde_json::from_value(serde_json::json!({
                "role": "user", "content": content, "timestamp": 1
            }));
            let stored = normalize_message(input.unwrap()).unwrap();
            serde_json::to_value(stored).unwrap()["content"].clone()
        };
        let blank = serde_json::json!({"type": "text", "text": ""});
        let words = serde_json::json!({"type": "text", "text": "what is this?"});
        let image = serde_json::json!({"type": "image", "mime": "image/png", "data": "QUJD"});
        assert_eq!(
            message(serde_json::json!([blank, image])),
            serde_json::json!([image])
        );
        assert_eq!(
            message(serde_json::json!([words, image])),
            serde_json::json!([words, image])
        );
        // Never left with no content.
        assert_eq!(
            message(serde_json::json!([blank])),
            serde_json::json!([blank])
        );
    }

    #[test]
    fn assistant_message_is_rejected() {
        let assistant = AgentMessage::Assistant(crate::types::message::empty_assistant("p", "m"));
        let err = normalize_message(MessageInput::Message(Box::new(assistant))).unwrap_err();
        assert_eq!(err.code(), "harness/invalid_message_role");
    }

    #[test]
    fn message_preview_takes_first_30_chars_single_line() {
        let m = normalize_message(MessageInput::Text(
            "help me implement the traces v2 new tags please".into(),
        ))
        .unwrap();
        assert_eq!(
            message_preview(&m).as_deref(),
            Some("help me implement the traces v"),
        );

        let multiline =
            normalize_message(MessageInput::Text("fix\nthe   login\n\nbug".into())).unwrap();
        assert_eq!(
            message_preview(&multiline).as_deref(),
            Some("fix the login bug")
        );

        // Char-boundary safe on multi-byte text.
        let emoji = normalize_message(MessageInput::Text("🦀".repeat(40))).unwrap();
        assert_eq!(message_preview(&emoji).unwrap().chars().count(), 30);

        let empty = normalize_message(MessageInput::Text("   ".into())).unwrap();
        assert_eq!(message_preview(&empty), None);
    }

    #[test]
    fn a_file_goes_by_its_name_in_the_preview_and_the_persons_words() {
        let input: MessageInput = serde_json::from_value(serde_json::json!({ "role": "user", "timestamp": 1, "content": [
                { "type": "text", "text": "read @attachment(id=\"a_1\") first" },
                { "type": "file", "attachment_id": "a_1", "name": "plan.md", "mime": "text/markdown", "size": 1 }
            ] }))
        .unwrap();
        assert_eq!(message_text(&input), "read plan.md first");
        let message = normalize_message(input).unwrap();
        assert_eq!(
            message_preview(&message).as_deref(),
            Some("read plan.md first")
        );
    }

    #[test]
    fn unqueue_matches_the_client_visible_entry_id_not_the_row_id() {
        // The subtlety `unqueue` encodes: the queue is keyed by an internal
        // `q_*` row id, but clients only see `entry_id` (via harness::status).
        // Removal must match on entry_id and resolve to the row id to delete.
        fn row(id: &str, entry: &str) -> crate::state::QueuedMessage {
            crate::state::QueuedMessage {
                alone: None,
                after_turn: false,
                model_follows: false,
                picks: None,
                id: id.into(),
                session_id: "s_1".into(),
                message: AgentMessage::user_text("hi"),
                entry_id: entry.into(),
                origin: None,
                sender: None,
                channel: None,
                written_at: None,
                turn_opts: None,
                voice: None,
                carry_on: false,
                carry_on_at: None,
                queued_at: 0,
                hold_on_restart: false,
                held: false,
                held_for: None,
                editors: Vec::new(),
            }
        }
        let rows = [row("q_aaa", "e_idem_msg-1"), row("q_bbb", "e_idem_msg-2")];
        let hit = rows.iter().find(|r| r.entry_id == "e_idem_msg-2");
        assert_eq!(hit.map(|r| r.id.as_str()), Some("q_bbb"));
        assert!(rows.iter().all(|r| r.entry_id != "e_idem_msg-3"));
    }

    #[test]
    fn move_queued_reorders_by_handing_out_the_existing_stamps() {
        fn row(entry: &str, at: i64) -> crate::state::QueuedMessage {
            crate::state::QueuedMessage {
                alone: None,
                after_turn: false,
                model_follows: false,
                picks: None,
                id: format!("q_{entry}"),
                session_id: "s_1".into(),
                message: AgentMessage::user_text(entry),
                entry_id: entry.into(),
                origin: None,
                sender: None,
                channel: None,
                written_at: None,
                turn_opts: None,
                voice: None,
                carry_on: false,
                carry_on_at: None,
                queued_at: at,
                hold_on_restart: false,
                held: false,
                held_for: None,
                editors: Vec::new(),
            }
        }
        let order = |rows: &[crate::state::QueuedMessage]| {
            let mut sorted = rows.to_vec();
            sorted.sort_by(|a, b| (a.queued_at, &a.id).cmp(&(b.queued_at, &b.id)));
            sorted.into_iter().map(|r| r.entry_id).collect::<Vec<_>>()
        };
        let rows = vec![row("a", 10), row("b", 20), row("c", 30)];
        // Send next: c before a.
        let next = reorder_queued(rows.clone(), "c", Some("a")).unwrap();
        assert_eq!(order(&next), ["c", "a", "b"]);
        assert_eq!(
            next.iter().map(|r| r.queued_at).collect::<Vec<_>>(),
            [10, 20, 30]
        );
        // To the end.
        let next = reorder_queued(rows.clone(), "a", None).unwrap();
        assert_eq!(order(&next), ["b", "c", "a"]);
        // Tied stamps still come out strictly in the new order.
        let tied = vec![row("a", 5), row("b", 5), row("c", 5)];
        let next = reorder_queued(tied, "c", Some("a")).unwrap();
        assert_eq!(order(&next), ["c", "a", "b"]);
        // A row that is gone moves nothing.
        assert!(reorder_queued(rows.clone(), "z", None).is_none());
        assert!(reorder_queued(rows, "a", Some("z")).is_none());
    }

    #[test]
    fn edit_queued_preserves_position_fields_and_only_swaps_message() {
        // Editing in place keeps id / entry_id / queued_at / origin (position
        // is `(queued_at, id)`) and replaces only the message — so re-writing
        // the same `session_id:id` state key leaves it where it was in order.
        let mut row = crate::state::QueuedMessage {
            alone: None,
            after_turn: false,
            model_follows: false,
            picks: None,
            id: "q_x".into(),
            session_id: "s_1".into(),
            message: AgentMessage::user_text("old text"),
            entry_id: "e_idem_msg-1".into(),
            origin: Some(serde_json::json!({ "reaction": true })),
            sender: None,
            channel: Some(DeliveryChannel::Direct),
            written_at: None,
            turn_opts: None,
            voice: None,
            carry_on: false,
            carry_on_at: None,
            queued_at: 4242,
            hold_on_restart: false,
            held: false,
            held_for: None,
            editors: Vec::new(),
        };
        let before = (
            row.id.clone(),
            row.entry_id.clone(),
            row.queued_at,
            row.origin.clone(),
        );
        row.message = normalize_message(MessageInput::Text("new text".into())).unwrap();
        assert_eq!(
            (row.id, row.entry_id, row.queued_at, row.origin),
            before,
            "only the message changes"
        );
    }

    #[test]
    fn build_options_applies_embedded_prompt_when_system_prompt_omitted() {
        let cfg = WorkerConfig::default();
        let req = SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: Some("claude-sonnet-4".into()),
            provider: Some("anthropic".into()),
            idempotency_key: None,
            session: None,
            options: Some(SendOptions::default()),
            harness: None,
        };
        let opts = build_options(
            &cfg,
            &req,
            "claude-sonnet-4".into(),
            req.provider.clone(),
            None,
            crate::prompt::DEFAULT,
        );
        let prompt = opts.system_prompt.expect("built-in prompt");
        assert_eq!(prompt, crate::prompt::DEFAULT);
        assert!(prompt.contains("# System rules"));
    }

    #[test]
    fn build_options_honors_non_empty_system_prompt_override() {
        let cfg = WorkerConfig::default();
        let req = SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: Some("m".into()),
            provider: Some("anthropic".into()),
            idempotency_key: None,
            session: None,
            options: Some(SendOptions {
                system_prompt: Some("custom".into()),
                system_prompt_strategy: Some(SystemPromptStrategy::Override),
                ..Default::default()
            }),
            harness: None,
        };
        let opts = build_options(
            &cfg,
            &req,
            "claude-sonnet-4".into(),
            req.provider.clone(),
            None,
            crate::prompt::DEFAULT,
        );
        assert_eq!(opts.system_prompt.as_deref(), Some("custom"));
    }

    fn options_with(functions: Option<FunctionPolicy>) -> TurnOptions {
        TurnOptions {
            model: "m".into(),
            provider: None,
            system_prompt: None,
            skills_prompt: None,
            skill_context: None,
            max_turns: 16,
            max_output_tokens: None,
            max_total_tokens: None,
            max_cost_usd: None,
            budget_root_session_id: None,
            budget_ledger: None,
            thinking_level: None,
            provider_options: None,
            output: OutputContract::Text,
            functions,
            metadata: None,
            agent: None,
            max_validation_retries: 2,
            max_transient_resumes: 1,
            preloaded_contracts: None,
            seeded_contracts: None,
            agent_extensions: Vec::new(),
            system_prompt_ref: None,
            response_language: None,
            composer_args: None,
            carry_on: false,
            news: false,
            carry_on_at: None,
        }
    }

    fn terminal_record_with_skill_state(generation: u64, started: bool) -> TurnRecord {
        TurnRecord {
            turn_id: "t_1".into(),
            session_id: "s_1".into(),
            recall_context: None,
            recall_sent: false,
            status: TurnStatus::Completed,
            step: 1,
            turn_count: 1,
            depth: 0,
            message_preview: None,
            abort: false,
            exchange_finished: false,
            continues: false,
            owes_completion: false,
            reseed_queue_id: None,
            queue_next: false,
            fired_observers: Vec::new(),
            watermark_entry_id: None,
            stream_request_id: None,
            options: options_with(None),
            calls: Default::default(),
            parent: None,
            display_parent_session_id: None,
            functions_acknowledged: Some(vec![generation as u32]),
            function_contract_ledger: Default::default(),
            failed_calls: Default::default(),
            skill_ack: Some(crate::types::turn::SkillAck {
                generation,
                fingerprint: Some(format!("sha256:{generation}")),
                ids: None,
            }),
            skills_started: started,
            context_snapshot: None,
            pre_generate_hook_tokens: None,
            result: None,
            result_error: None,
            stop_reason: None,
            failure: None,
            account: None,
            autocompact: None,
            compacting: None,
            compaction_stopped: false,
            stopped_at: None,
            stopped_by: None,
            written_at: None,
            opened_at: None,
            asked_now: false,
            sends: Vec::new(),
            dispatch_only_functions: Vec::new(),
            native_names: Default::default(),
            validation_retries: 0,
            transient_resumes: 0,
            transient_resumes_total: 0,
            length_cuts: 0,
            native_json_refused: false,
            ask_step: None,
            ask_seen_step: None,
            kept_reply: None,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn continuing_lineage_keeps_dispatch_only_grants_hidden() {
        let mut record = terminal_record_with_skill_state(1, true);
        record.depth = 2;
        record.parent = Some(ParentLink {
            session_id: "s_parent".into(),
            turn_id: "t_parent".into(),
            function_call_id: "fc_1".into(),
        });
        record.display_parent_session_id = Some("s_display".into());
        record.dispatch_only_functions = vec!["directory::skills::get".into()];

        let lineage = TurnLineage::continuing(&record);
        assert_eq!(lineage.depth, 2);
        assert_eq!(lineage.parent, record.parent);
        assert_eq!(
            lineage.display_parent_session_id,
            record.display_parent_session_id
        );
        assert_eq!(
            lineage.dispatch_only_functions, record.dispatch_only_functions,
            "a reseeded child must not expose its injected grants as native tools"
        );
    }

    #[test]
    fn a_new_turn_keeps_contract_sources_but_resets_their_repeat_counts() {
        let mut prior = terminal_record_with_skill_state(1, true);
        let source = FunctionContractLedgerEntry {
            contract_digest: "digest".into(),
            source_function_call_id: "call_1".into(),
            source_content_digest: "content".into(),
            eligible: true,
            repeats: 3,
        };
        prior
            .function_contract_ledger
            .insert("worker::function".into(), source.clone());

        let carried = carried_contract_ledger(Some(&prior));
        assert_eq!(
            carried["worker::function"],
            FunctionContractLedgerEntry {
                repeats: 0,
                ..source
            }
        );
        assert!(carried_contract_ledger(None).is_empty());
    }

    #[test]
    fn a_notified_child_keeps_its_leaf_boundary_and_depth() {
        let policy = policy::CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["harness::observe".into(), "state::*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        }));
        for display_only in [false, true] {
            let mut prior = terminal_record_with_skill_state(1, true);
            prior.depth = 2;
            prior.dispatch_only_functions = vec!["directory::skills::get".into()];
            if display_only {
                prior.display_parent_session_id = Some("s_parent".into());
            } else {
                prior.parent = Some(ParentLink {
                    session_id: "s_parent".into(),
                    turn_id: "t_parent".into(),
                    function_call_id: "fc_spawn".into(),
                });
            }

            // A notification carries no new lineage. Seeding its next turn
            // must not promote the child to a root or expose injected tools.
            let lineage = TurnLineage::default().for_seed(Some(&prior));
            assert!(policy::is_leaf(
                &policy,
                lineage.parent.is_some() || lineage.display_parent_session_id.is_some(),
            ));
            assert_eq!(lineage.depth, 2);
            assert_eq!(lineage.dispatch_only_functions, ["directory::skills::get"]);
            assert_eq!(lineage.parent, prior.parent);
            assert_eq!(
                lineage.display_parent_session_id,
                prior.display_parent_session_id
            );
        }
    }

    #[test]
    fn a_notified_root_stays_a_root_and_explicit_spawn_lineage_wins() {
        let root = terminal_record_with_skill_state(1, true);
        for prior in [None, Some(&root)] {
            let lineage = TurnLineage::default().for_seed(prior);
            assert!(lineage.parent.is_none());
            assert!(lineage.display_parent_session_id.is_none());
            assert_eq!(lineage.depth, 0);
        }

        let mut previous_child = root;
        previous_child.depth = 2;
        previous_child.display_parent_session_id = Some("s_previous_parent".into());
        let spawned = TurnLineage {
            depth: 1,
            display_parent_session_id: Some("s_new_parent".into()),
            ..Default::default()
        }
        .for_seed(Some(&previous_child));
        assert_eq!(spawned.depth, 1);
        assert_eq!(
            spawned.display_parent_session_id.as_deref(),
            Some("s_new_parent")
        );
    }

    #[test]
    fn function_acknowledgements_carry_only_under_the_same_policy() {
        let prior = terminal_record_with_skill_state(2, true);
        let same = prior.options.clone();
        assert_eq!(
            super::carried_functions_acknowledged(Some(&prior), &same),
            Some(vec![2])
        );
        let narrowed = options_with(Some(FunctionPolicy {
            allow: vec!["state::get".into()],
            ..Default::default()
        }));
        assert_ne!(narrowed.functions, prior.options.functions);
        assert_eq!(
            super::carried_functions_acknowledged(Some(&prior), &narrowed),
            None
        );
        assert_eq!(super::carried_functions_acknowledged(None, &same), None);
    }

    #[test]
    fn terminal_recheck_is_the_seed_source_after_an_active_turn_finishes() {
        let stale = terminal_record_with_skill_state(1, false);
        let final_record = terminal_record_with_skill_state(2, true);

        let selected = latest_seed_record(&stale, Some(&final_record));

        assert_eq!(selected.functions_acknowledged, Some(vec![2]));
        assert_eq!(selected.skill_ack.as_ref().unwrap().generation, 2);
        assert!(selected.skills_started);
        assert!(std::ptr::eq(selected, &final_record));
    }

    #[test]
    fn omitted_skills_rebase_from_terminal_recheck_before_seeding() {
        let mut initial = terminal_record_with_skill_state(1, false);
        initial.status = TurnStatus::Running;
        initial.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("old baseline".into()),
            baseline_ref: None,
        });
        let mut terminal = terminal_record_with_skill_state(2, true);
        terminal.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["new".into()]),
            baseline: Some("new baseline".into()),
            baseline_ref: None,
        });
        let mut prepared = initial.options.clone();

        let authoritative = latest_seed_record(&initial, Some(&terminal));
        rebase_terminal_skill_options(&mut prepared, Some(authoritative), false).unwrap();

        assert_eq!(prepared.skill_context, terminal.options.skill_context);
        assert_eq!(prepared.skills_prompt, terminal.options.skills_prompt);
    }

    #[test]
    fn omitted_skills_rebase_from_initial_terminal_record_before_seeding() {
        let mut terminal = terminal_record_with_skill_state(2, true);
        terminal.options.skill_context = None;
        terminal.options.skills_prompt = Some("authoritative legacy body".into());
        let mut prepared = options_with(None);
        prepared.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["stale".into()]),
            baseline: Some("stale baseline".into()),
            baseline_ref: None,
        });
        prepared.skills_prompt = Some("stale legacy body".into());

        rebase_terminal_skill_options(&mut prepared, Some(&terminal), false).unwrap();

        assert_eq!(prepared.skill_context, None);
        assert_eq!(
            prepared.skills_prompt.as_deref(),
            Some("authoritative legacy body")
        );
    }

    #[test]
    fn explicit_reset_rebases_the_authoritative_baseline_without_losing_its_filter() {
        let mut initial = terminal_record_with_skill_state(1, false);
        initial.status = TurnStatus::Running;
        initial.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["prior".into()]),
            baseline: None,
            baseline_ref: None,
        });
        let mut terminal = terminal_record_with_skill_state(2, true);
        terminal.options.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["prior".into()]),
            baseline: Some("baseline frozen by the completed turn".into()),
            baseline_ref: None,
        });
        let mut prepared = initial.options.clone();
        prepared.skill_context.as_mut().unwrap().filter = None;

        let authoritative = latest_seed_record(&initial, Some(&terminal));
        rebase_terminal_skill_options(&mut prepared, Some(authoritative), true).unwrap();

        assert_eq!(
            prepared.skill_context,
            Some(crate::types::turn::SkillContext {
                filter: None,
                baseline: Some("baseline frozen by the completed turn".into()),
                baseline_ref: None,
            })
        );
        assert_eq!(prepared.skills_prompt, terminal.options.skills_prompt);
        assert_eq!(authoritative.skill_ack, terminal.skill_ack);
        assert!(authoritative.skills_started);
    }

    #[test]
    fn fresh_skill_options_keep_the_prepared_context() {
        let mut prepared = options_with(None);
        prepared.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["fresh".into()]),
            baseline: Some("fresh baseline".into()),
            baseline_ref: None,
        });
        let expected = prepared.clone();

        rebase_terminal_skill_options(&mut prepared, None, true).unwrap();
        assert_eq!(prepared.skill_context, expected.skill_context);
        assert_eq!(prepared.skills_prompt, expected.skills_prompt);
    }

    #[test]
    fn terminal_rebase_rejects_an_explicit_change_to_authoritative_legacy_context() {
        let mut terminal = terminal_record_with_skill_state(2, true);
        terminal.options.skill_context = None;
        terminal.options.skills_prompt = Some("legacy body".into());
        let mut prepared = options_with(None);
        prepared.skill_context = Some(crate::types::turn::SkillContext {
            filter: None,
            baseline: None,
            baseline_ref: None,
        });

        let error = rebase_terminal_skill_options(&mut prepared, Some(&terminal), true)
            .expect_err("the latest terminal format controls legacy rejection");

        assert_eq!(error.code(), "harness/invalid_request");
        assert!(error.to_string().contains("legacy session"));
    }

    #[tokio::test]
    async fn authoritative_legacy_rejection_does_not_append_input() {
        let mut terminal = terminal_record_with_skill_state(2, true);
        terminal.options.skill_context = None;
        terminal.options.skills_prompt = Some("legacy body".into());
        let mut prepared = options_with(None);
        prepared.skill_context = Some(crate::types::turn::SkillContext {
            filter: None,
            baseline: None,
            baseline_ref: None,
        });
        let appended = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let append_observer = appended.clone();
        let locks = crate::locks::SessionLocks::new();

        let error = with_delivery_guard(&locks, "s_1", false, || async {
            append_explicit_after_terminal_rebase(&mut prepared, Some(&terminal), || async move {
                append_observer.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok("e_user".to_string())
            })
            .await
        })
        .await
        .expect_err("legacy validation must reject before append");

        assert_eq!(error.code(), "harness/invalid_request");
        assert!(!appended.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn steer_inherits_the_prior_policy_whole() {
        let broad = FunctionPolicy {
            allow: vec!["*".into()],
            deny: vec![],
            expose: Default::default(),
            ..Default::default()
        };

        let cfg = WorkerConfig::default();
        // A steer with no policy of its own keeps the run equipped exactly as
        // the prior turn left it.
        let steer = agent_send_request(SendOptions::default());
        let compiled = policy::CompiledPolicy::from(send_functions(&cfg, &steer, Some(&broad)));
        assert!(compiled.allows("state::get"));
        assert!(compiled.allows("state::set"));

        // An explicit policy on the send still beats inheritance.
        let strip = agent_send_request(SendOptions {
            functions: Some(FunctionPolicy::default()),
            ..Default::default()
        });
        assert!(
            !policy::CompiledPolicy::from(send_functions(&cfg, &strip, Some(&broad)))
                .allows("state::get")
        );

        // A plain new send with no policy stays fail-closed, default or not.
        assert!(send_functions(&cfg, &steer, None).is_none());
    }

    #[test]
    fn side_chat_ceiling_keeps_namespace_qualifiers_denies_and_fail_closed_policies() {
        let ceiling = WorkerConfig::default().side_chat_functions;
        let mut functions = Some(FunctionPolicy {
            allow: vec!["laptop/session::*".into()],
            deny: vec!["session::messages-tail".into()],
            expose: Default::default(),
            ..Default::default()
        });
        assert!(cap_side_chat_functions(&mut functions, &ceiling));
        let policy = policy::CompiledPolicy::from(functions.as_ref());
        assert!(policy.allows_in("laptop", "session::get"));
        assert!(!policy.allows_in("other", "session::get"));
        assert!(!policy.allows_in("laptop", "session::messages-tail"));
        assert!(!cap_side_chat_functions(&mut functions, &ceiling));

        functions.as_mut().unwrap().allow = vec!["[".into(), "*".into()];
        cap_side_chat_functions(&mut functions, &ceiling);
        assert!(functions.unwrap().allow.is_empty());
        assert!(!cap_side_chat_functions(&mut None, &ceiling));
    }

    #[test]
    fn send_without_prompt_fields_inherits_prior_resolved_prompt() {
        // Omitting both prompt fields is the inherit condition…
        assert!(prompt_fields_omitted(None));
        assert!(prompt_fields_omitted(Some(&SendOptions::default())));

        // …and inheritance copies the prior turn's RESOLVED prompt verbatim,
        // replacing the built-in prompt build_options resolved.
        let mut options = bare_options();
        let mut prev = options_with(None);
        prev.system_prompt = Some("frozen custom prompt".into());
        prev.skills_prompt = Some("frozen skill prompt".into());
        prev.preloaded_contracts = Some(std::collections::BTreeMap::from([(
            "state::get".to_string(),
            Some("sha256:frozen".to_string()),
        )]));
        prev.seeded_contracts = Some("<preloaded_functions>…</preloaded_functions>".into());
        prev.agent_extensions = vec!["workflow-run".into()];
        inherit_prior_system_prompt(&mut options, &prev);
        assert_eq!(
            options.system_prompt.as_deref(),
            Some("frozen custom prompt")
        );
        assert_eq!(
            options.skills_prompt.as_deref(),
            Some("frozen skill prompt")
        );
        // The frozen contract digests travel with the identity, and so does a
        // spawned child's seeded contract block.
        assert_eq!(options.preloaded_contracts, prev.preloaded_contracts);
        assert_eq!(options.seeded_contracts, prev.seeded_contracts);
        assert_eq!(options.agent_extensions, ["workflow-run"]);

        // A prior `disabled` turn's None inherits too — disabled stays disabled.
        let mut options = bare_options();
        assert!(options.system_prompt.is_some());
        inherit_prior_system_prompt(&mut options, &options_with(None));
        assert_eq!(options.system_prompt, None);
    }

    #[test]
    fn explicit_prompt_fields_block_inheritance() {
        // A named prompt on a later send wins over the prior turn's.
        let with_prompt = SendOptions {
            system_prompt: Some("p".into()),
            ..Default::default()
        };
        assert!(!prompt_fields_omitted(Some(&with_prompt)));

        // A bare strategy is the reset-to-default escape hatch: it blocks
        // inheritance, so build_options' fresh resolve (built-in prompt for
        // `enrich`, none for `disabled`) stands.
        let bare_strategy = SendOptions {
            system_prompt_strategy: Some(SystemPromptStrategy::Enrich),
            ..Default::default()
        };
        assert!(!prompt_fields_omitted(Some(&bare_strategy)));
    }

    fn codex_effort(effort: &str) -> BTreeMap<String, Value> {
        BTreeMap::from([(
            "openai-codex".to_string(),
            serde_json::json!({ "reasoning_effort": effort }),
        )])
    }

    #[test]
    fn a_send_naming_no_reasoning_field_inherits_the_prior_reasoning_whole() {
        assert!(reasoning_fields_omitted(None));
        assert!(reasoning_fields_omitted(Some(&SendOptions::default())));

        let mut prev = bare_options();
        prev.thinking_level = Some(ThinkingLevel::Xhigh);
        prev.provider_options = Some(codex_effort("xhigh"));
        let mut next = bare_options();
        inherit_prior_reasoning(&mut next, &prev);
        assert_eq!(next.thinking_level, Some(ThinkingLevel::Xhigh));
        assert_eq!(next.provider_options, prev.provider_options);
    }

    #[test]
    fn naming_either_reasoning_field_blocks_inheritance() {
        // A new level alone must not pick up the prior native effort, which
        // would override it at the provider.
        let level_only = SendOptions {
            thinking_level: Some(ThinkingLevel::Low),
            ..Default::default()
        };
        assert!(!reasoning_fields_omitted(Some(&level_only)));
        let native_only = SendOptions {
            provider_options: Some(codex_effort("high")),
            ..Default::default()
        };
        assert!(!reasoning_fields_omitted(Some(&native_only)));

        // `provider_options: {}` is the reset hatch: it names the field, and
        // the turn reaches the router with no reasoning options at all.
        let reset = SendOptions {
            provider_options: Some(BTreeMap::new()),
            ..Default::default()
        };
        assert!(!reasoning_fields_omitted(Some(&reset)));
        let opts = build_options(
            &WorkerConfig::default(),
            &agent_send_request(reset),
            "m".into(),
            None,
            None,
            crate::prompt::DEFAULT,
        );
        assert_eq!(opts.thinking_level, None);
        assert_eq!(opts.provider_options, None);
    }

    #[test]
    fn skill_context_is_new_for_fresh_sessions_inherited_when_omitted_and_rejects_legacy_changes() {
        let view = crate::skills::EffectiveView::Removed { generation: 1 };
        let fresh = select_skill_context(None, None, &view, true)
            .unwrap()
            .unwrap();
        assert_eq!(fresh.filter, None);

        let mut previous = options_with(None);
        previous.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["one".into()]),
            baseline: Some("frozen".into()),
            baseline_ref: None,
        });
        assert_eq!(
            select_skill_context(Some(&previous), None, &view, true).unwrap(),
            previous.skill_context
        );
        assert_eq!(
            select_skill_context(Some(&previous), Some(&[]), &view, true)
                .unwrap()
                .unwrap()
                .filter,
            None
        );

        previous.skill_context = None;
        previous.skills_prompt = Some("legacy body attribution".into());
        assert_eq!(
            select_skill_context(Some(&previous), None, &view, true).unwrap(),
            None
        );
        let error =
            select_skill_context(Some(&previous), Some(&["one".into()]), &view, true).unwrap_err();
        assert_eq!(error.code(), "harness/invalid_request");
        assert!(error.to_string().contains("start a new session"));
    }

    /// `skills_index: false` on the session's profile: a new session gets no
    /// skill context (so no index), even with an explicit `options.skills`;
    /// a reused session keeps the context it already has.
    #[test]
    fn skills_index_off_seeds_no_skill_context() {
        let view = crate::skills::EffectiveView::Removed { generation: 1 };
        assert_eq!(
            select_skill_context(None, None, &view, false).unwrap(),
            None
        );
        assert_eq!(
            select_skill_context(None, Some(&["x".into()]), &view, false).unwrap(),
            None
        );
        let mut previous = options_with(None);
        previous.skill_context = Some(crate::types::turn::SkillContext {
            filter: None,
            baseline: Some("frozen".into()),
            baseline_ref: None,
        });
        assert_eq!(
            select_skill_context(Some(&previous), None, &view, false).unwrap(),
            previous.skill_context,
            "a reused session keeps its own context"
        );
    }

    #[test]
    fn send_skills_option_is_ids_only_on_the_wire() {
        let value = serde_json::to_value(SendOptions {
            skills: Some(vec!["review".into(), "release".into()]),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(value["skills"], serde_json::json!(["review", "release"]));
    }

    #[test]
    fn active_sessions_reject_any_explicit_skill_request_but_allow_omission() {
        let error = validate_active_skill_request(true, true).unwrap_err();
        assert_eq!(error.code(), "harness/invalid_request");
        assert!(error.to_string().contains("turn is active"));

        assert!(validate_active_skill_request(true, false).is_ok());
        assert!(validate_active_skill_request(false, true).is_ok());
    }

    #[test]
    fn lost_response_retry_returns_its_idempotent_outcome_while_the_turn_is_active() {
        let existing = IdemRecord {
            session_id: "s_original".into(),
            turn_id: "t_original".into(),
            entry_id: "e_original".into(),
            ts: 1,
            person: false,
        };

        let outcome = resolve_send_gate(Some(existing), Some("s_original"), true, true)
            .unwrap()
            .expect("idempotency mapping resolves before active validation");

        assert_eq!(outcome.session_id, "s_original");
        assert_eq!(outcome.turn_id, "t_original");
        assert!(outcome.deduplicated);
        assert!(!outcome.merged);
        assert!(!outcome.queued);
    }

    #[test]
    fn post_append_race_merges_only_the_explicit_filter_into_the_active_context() {
        let mut active = options_with(None);
        active.skill_context = Some(crate::types::turn::SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("active frozen baseline".into()),
            baseline_ref: None,
        });
        let mut requested = options_with(None);
        requested.skill_context = Some(crate::types::turn::SkillContext {
            filter: None,
            baseline: Some("stale request baseline".into()),
            baseline_ref: None,
        });

        assert!(merge_explicit_skill_filter(&mut active, &requested, true).unwrap());
        assert_eq!(
            active.skill_context,
            Some(crate::types::turn::SkillContext {
                filter: None,
                baseline: Some("active frozen baseline".into()),
                baseline_ref: None,
            })
        );
    }

    #[test]
    fn build_options_passes_functions_through_unclamped() {
        let cfg = WorkerConfig::default();
        let req = SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: Some("m".into()),
            provider: None,
            idempotency_key: None,
            session: None,
            options: Some(SendOptions {
                functions: Some(FunctionPolicy {
                    allow: vec!["*".into()],
                    deny: vec![],
                    expose: Default::default(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            harness: None,
        };
        let opts = build_options(&cfg, &req, "m".into(), None, None, crate::prompt::DEFAULT);
        let compiled = policy::CompiledPolicy::from(opts.functions.as_ref());
        assert!(compiled.allows("state::get"));
        assert!(compiled.allows("state::set"));
        assert!(compiled.allows("harness::spawn"));
        assert!(compiled.allows("shell::run"));
    }

    #[test]
    fn build_options_drops_a_clients_claude_code_account() {
        let cfg = WorkerConfig::default();
        let request = |provider_options: serde_json::Value| SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: Some("claude-code/claude-opus-4-8".into()),
            provider: Some("claude-code".into()),
            idempotency_key: None,
            session: None,
            options: Some(SendOptions {
                provider_options: Some(serde_json::from_value(provider_options).unwrap()),
                ..Default::default()
            }),
            harness: None,
        };
        let build = |req: &SendRequest| {
            build_options(
                &cfg,
                req,
                "claude-code/claude-opus-4-8".into(),
                Some("claude-code".into()),
                None,
                crate::prompt::DEFAULT,
            )
        };
        let opts = build(&request(serde_json::json!({
            "claude-code": { "account": "personal", "effort": "high" },
            "acme": { "account": "kept" }
        })));
        let provider_options = opts.provider_options.unwrap();
        assert_eq!(
            provider_options["claude-code"],
            serde_json::json!({ "effort": "high" })
        );
        assert_eq!(
            provider_options["acme"],
            serde_json::json!({ "account": "kept" })
        );
        // Naming only an account names no options: the turn inherits as usual.
        let opts = build(&request(serde_json::json!({
            "claude-code": { "account": "personal" }
        })));
        assert_eq!(opts.provider_options, None);
    }

    #[test]
    fn build_options_enrich_appends_to_builtin_prompt() {
        let cfg = WorkerConfig::default();
        let req = SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: Some("m".into()),
            provider: Some("anthropic".into()),
            idempotency_key: None,
            session: None,
            options: Some(SendOptions {
                system_prompt: Some("Speak only in haiku.".into()),
                system_prompt_strategy: Some(SystemPromptStrategy::Enrich),
                ..Default::default()
            }),
            harness: None,
        };
        let opts = build_options(
            &cfg,
            &req,
            "claude-sonnet-4".into(),
            req.provider.clone(),
            None,
            crate::prompt::DEFAULT,
        );
        let prompt = opts.system_prompt.expect("enriched prompt");
        assert!(prompt.starts_with(crate::prompt::DEFAULT));
        assert!(prompt.ends_with("Speak only in haiku."));
    }

    fn bare_options() -> TurnOptions {
        build_options(
            &WorkerConfig::default(),
            &SendRequest {
                session_id: None,
                message: MessageInput::Text("hi".into()),
                model: Some("m".into()),
                provider: None,
                idempotency_key: None,
                session: None,
                options: None,
                harness: None,
            },
            "m".into(),
            None,
            None,
            crate::prompt::DEFAULT,
        )
    }

    #[test]
    fn default_root_applies_only_to_new_sessions() {
        let mut opts = bare_options();
        apply_default_filesystem_root(&mut opts, true, Some("/work/project"));
        assert_eq!(opts.filesystem_root(), Some("/work/project"));

        // An existing session's scope-less turn stays unscoped.
        let mut opts = bare_options();
        apply_default_filesystem_root(&mut opts, false, Some("/work/project"));
        assert_eq!(opts.filesystem_root(), None);
    }

    #[test]
    fn explicit_root_wins_over_default() {
        let mut opts = bare_options();
        opts.metadata = Some(serde_json::json!({ "fs_scope": { "root": "/picked" } }));
        apply_default_filesystem_root(&mut opts, true, Some("/work/project"));
        assert_eq!(opts.filesystem_root(), Some("/picked"));
    }

    #[test]
    fn default_root_merges_into_existing_metadata() {
        let mut opts = bare_options();
        opts.metadata = Some(serde_json::json!({ "session_id": "s_1" }));
        apply_default_filesystem_root(&mut opts, true, Some("/work/project"));
        assert_eq!(opts.filesystem_root(), Some("/work/project"));
        assert_eq!(
            opts.metadata.as_ref().unwrap().get("session_id"),
            Some(&serde_json::json!("s_1"))
        );
    }

    #[test]
    fn no_default_leaves_options_untouched() {
        let mut opts = bare_options();
        apply_default_filesystem_root(&mut opts, true, None);
        assert_eq!(opts.filesystem_root(), None);
        assert!(opts.metadata.is_none());
    }

    #[test]
    fn omitted_fs_scope_inherits_prior_root() {
        let mut prev = bare_options();
        prev.set_filesystem_root("/work/project");

        let mut opts = bare_options();
        inherit_prior_filesystem_root(&mut opts, &prev);
        assert_eq!(opts.filesystem_root(), Some("/work/project"));
    }

    #[test]
    fn inheritance_preserves_unrelated_metadata_keys() {
        let mut prev = bare_options();
        prev.set_filesystem_root("/work/project");

        let mut opts = bare_options();
        opts.metadata = Some(serde_json::json!({ "session_id": "s_1" }));
        inherit_prior_filesystem_root(&mut opts, &prev);
        assert_eq!(opts.filesystem_root(), Some("/work/project"));
        assert_eq!(
            opts.metadata.as_ref().unwrap().get("session_id"),
            Some(&serde_json::json!("s_1"))
        );
    }

    #[test]
    fn explicit_empty_fs_scope_clears_instead_of_inheriting() {
        let mut prev = bare_options();
        prev.set_filesystem_root("/work/project");

        let mut opts = bare_options();
        opts.metadata = Some(serde_json::json!({ "fs_scope": {} }));
        inherit_prior_filesystem_root(&mut opts, &prev);
        assert_eq!(opts.filesystem_root(), None);
    }

    #[test]
    fn explicit_root_wins_over_inheritance() {
        let mut prev = bare_options();
        prev.set_filesystem_root("/work/project");

        let mut opts = bare_options();
        opts.metadata = Some(serde_json::json!({ "fs_scope": { "root": "/picked" } }));
        inherit_prior_filesystem_root(&mut opts, &prev);
        assert_eq!(opts.filesystem_root(), Some("/picked"));
    }

    #[test]
    fn resolved_default_filesystem_root_states() {
        // Absent → the project directory: the boot cwd outside Compose.
        let cfg = WorkerConfig::default();
        let cwd = std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        assert_eq!(
            cfg.resolved_default_filesystem_root(),
            Some(cwd.to_string_lossy().into_owned())
        );
        // "off" → disabled.
        let cfg = WorkerConfig {
            default_filesystem_root: Some("off".into()),
            ..Default::default()
        };
        assert_eq!(cfg.resolved_default_filesystem_root(), None);
        // Explicit path → that path.
        let cfg = WorkerConfig {
            default_filesystem_root: Some("/srv/projects".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.resolved_default_filesystem_root(),
            Some("/srv/projects".to_string())
        );
    }

    fn resolved_agent(model: Option<&str>) -> crate::agents::ResolvedAgent {
        crate::agents::ResolvedAgent {
            iiis_words: false,
            identity: crate::types::turn::AgentIdentity {
                id: "tech-leader".into(),
                name: Some("Tech Leader".into()),
                icon: None,
                color: None,
                functions_policy: None,
            },
            prompt: "You are Tech Leader.\n\nDelegate everything.".into(),
            skills: vec!["review".into()],
            functions: Vec::new(),
            model: model.map(str::to_string),
            contract_digests: Default::default(),
            contracts_unread: Vec::new(),
            reasoning_effort: None,
            skills_index: true,
            name: "Tech Leader".into(),
            icon: None,
            color: None,
        }
    }

    /// chat-ux W1.4: `options.force` belongs to `/compact`; on a prompt it
    /// starts an ordinary turn and is frozen nowhere.
    #[test]
    fn force_ignored_on_a_prompt() {
        let req: SendRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s_1", "message": "Explain the retry policy.",
            "options": { "force": true }
        }))
        .unwrap();
        assert_eq!(req.options.as_ref().and_then(|o| o.force), Some(true));
        assert!(
            compact_command(&req.message).is_none(),
            "a prompt, not the command"
        );
        let options = build_options(
            &WorkerConfig::default(),
            &req,
            "claude-haiku-5-5".into(),
            Some("anthropic".into()),
            None,
            crate::prompt::DEFAULT,
        );
        let frozen = serde_json::to_value(&options).unwrap();
        assert!(frozen.get("force").is_none(), "{frozen}");
        // The command itself takes it.
        let command: SendRequest = serde_json::from_value(serde_json::json!({
            "session_id": "s_1", "message": "/compact", "options": { "force": true }
        }))
        .unwrap();
        assert!(compact_command(&command.message).is_some());
    }

    /// Not an agent, nor what comes without saying whose it is: a script's
    /// call, or what a queue held. A person's clients, their bots and a
    /// schedule compact as before.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn only_a_person_compacts_by_command() {
        use crate::side_chat::tests::{Fake, MAIN, code};
        let fake = Fake::with_conversation().await;
        let request = |message: &str| {
            let request = json!({ "session_id": MAIN, "message": message });
            serde_json::from_value::<SendRequest>(request).unwrap()
        };
        let sent = |ctx, message| iii_sdk::scope(ctx, handle(&fake.deps, request(message)));
        let send = |ctx| sent(ctx, "/compact");
        let agents = Some(crate::clients::engine::session_stamp("agent"));
        for not_a_persons in [
            ctx(agents, false, Some("harness")),
            ctx(None, true, None),
            ctx(None, false, Some("code-runner")),
            // A script's call too, with `action: { type: "enqueue" }`.
            ctx(None, false, Some("queue")),
        ] {
            // As the chat of another harness would read it, too.
            for message in ["/compact", "/claude-compact", "\u{200b}/compact"] {
                let error = sent(Some(not_a_persons.clone()), message).await;
                let error = error.expect_err("refused");
                assert_eq!(code(&error).as_deref(), Some("compact_not_yours"));
            }
        }
        let sent = handle_from_invoke(&fake.deps, request("/compact"), MAIN, true, None).await;
        let error = sent.expect_err("refused");
        assert_eq!(code(&error).as_deref(), Some("compact_not_yours"));
        assert!(fake.calls_to("session::append").is_empty());

        for worker in ["slack", "telegram-bot", "harness-tui", "ade", "cron"] {
            let sent = send(Some(ctx(None, false, Some(worker)))).await.unwrap();
            assert!(sent.compaction.is_some(), "{worker}");
        }
        assert!(send(None).await.unwrap().compaction.is_some());
    }

    /// Words said aloud never compact a conversation, whatever they are.
    #[test]
    fn a_command_said_aloud_is_plain_words() {
        let send = |options: Value| -> SendRequest {
            serde_json::from_value(json!({
                "session_id": "s_1", "message": "/compact keep the ids", "options": options,
                "idempotency_key": "msg-1"
            }))
            .unwrap()
        };
        assert!(command_of(&send(json!({}))).is_some());
        assert!(command_of(&send(json!({ "voice": {} }))).is_none());
        assert!(command_of(&send(json!({ "voice": { "heard": "" } }))).is_none());
        // A person's words all the same, but no answer to a card.
        let spoken = send(json!({ "voice": {} }));
        assert!(is_person(None, &spoken) && !is_person(None, &send(json!({}))));
        assert_eq!(person_text(true, &spoken), None);
    }

    /// chat-ux W3.5: `/compact` is a command, not a turn, so a `parallel`
    /// beside it reaches nothing; on a prompt it marks the turn.
    #[test]
    fn parallel_ignored_for_compact() {
        let compact: SendRequest = serde_json::from_value(json!({
            "session_id": "s_1", "message": "/compact", "options": { "parallel": true }
        }))
        .unwrap();
        assert!(compact_command(&compact.message).is_some());
        let prompt: SendRequest = serde_json::from_value(json!({
            "session_id": "s_1", "message": "Review send.ts, list the TODOs and check Node 26",
            "options": { "parallel": true }
        }))
        .unwrap();
        assert!(compact_command(&prompt.message).is_none());
        assert_eq!(prompt.options.as_ref().unwrap().parallel, Some(true));
        let cfg = WorkerConfig::default();
        let options = build_options(
            &cfg,
            &prompt,
            "m".into(),
            None,
            None,
            crate::prompt::DEFAULT,
        );
        assert_eq!(
            options.metadata, None,
            "build_options leaves it to the send, which marks only a prompt's turn"
        );
        let schema = serde_json::to_value(schemars::schema_for!(SendOptions)).unwrap();
        assert!(schema["properties"]["parallel"].is_object(), "the probe");
    }

    fn agent_send_request(options: SendOptions) -> SendRequest {
        SendRequest {
            session_id: None,
            message: MessageInput::Text("hi".into()),
            model: None,
            provider: None,
            idempotency_key: None,
            session: None,
            options: Some(options),
            harness: None,
        }
    }

    #[test]
    fn agent_send_id_refusal_matrix() {
        let named = |options: &SendOptions| {
            agent_send_id(Some(options), false).map(|id| id.map(String::from))
        };
        // Plain agent send resolves.
        assert_eq!(
            named(&SendOptions {
                agent: Some("tech-leader".into()),
                ..Default::default()
            })
            .unwrap(),
            Some("tech-leader".to_string())
        );
        // No agent named → no resolution, whatever else is set.
        assert_eq!(agent_send_id(None, true).unwrap(), None);
        // Existing session → refused.
        let err = agent_send_id(
            Some(&SendOptions {
                agent: Some("tech-leader".into()),
                ..Default::default()
            }),
            true,
        )
        .unwrap_err();
        assert_eq!(err.code(), "harness/invalid_request");
        assert!(err.to_string().contains("starting a session"));
        // Combined with either explicit prompt field → refused.
        for options in [
            SendOptions {
                agent: Some("tech-leader".into()),
                system_prompt: Some("be terse".into()),
                ..Default::default()
            },
            SendOptions {
                agent: Some("tech-leader".into()),
                system_prompt_strategy: Some(SystemPromptStrategy::Enrich),
                ..Default::default()
            },
        ] {
            let err = named(&options).unwrap_err();
            assert!(err.to_string().contains("drop `system_prompt`"), "{err}");
        }
    }

    /// The profile prompt IS the identity: no built-in prompt underneath and
    /// nothing added in front.
    #[test]
    fn build_options_applies_agent_prompt_as_the_identity() {
        let cfg = WorkerConfig::default();
        let agent = resolved_agent(None);

        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            ..Default::default()
        });
        let opts = build_options(
            &cfg,
            &req,
            "m".into(),
            None,
            Some(&agent),
            crate::prompt::DEFAULT,
        );
        assert_eq!(
            opts.system_prompt.as_deref(),
            Some(agent.prompt.as_str()),
            "override, not enrich"
        );
        assert_eq!(opts.agent, Some(agent.identity.clone()));
        assert!(
            !opts
                .system_prompt
                .as_deref()
                .unwrap_or_default()
                .contains("# System rules"),
            "the built-in identity never rides under a profile"
        );
    }

    fn provider_only_request(session_id: Option<&str>) -> SendRequest {
        SendRequest {
            session_id: session_id.map(String::from),
            message: MessageInput::Text("hi".into()),
            model: None,
            provider: Some("anthropic".into()),
            idempotency_key: None,
            session: None,
            options: None,
            harness: None,
        }
    }

    #[test]
    fn a_provider_only_send_starts_on_the_providers_default_model() {
        let req = provider_only_request(None);
        let route = resolve_model_route(None, &req, None, Some("claude-sonnet-5-5".into()))
            .expect("default model fills the gap");
        assert_eq!(
            route,
            ("claude-sonnet-5-5".into(), Some("anthropic".into())),
            "the default rides with the provider that declared it"
        );
        // A session with no prior turn is as new as a session-less send.
        let req = provider_only_request(Some("s-1"));
        let route = resolve_model_route(None, &req, None, Some("claude-sonnet-5-5".into()))
            .expect("default model fills the gap");
        assert_eq!(route.0, "claude-sonnet-5-5");
    }

    #[test]
    fn explicit_and_profile_models_outrank_the_provider_default() {
        let mut req = provider_only_request(None);
        req.model = Some("claude-opus-5-5".into());
        let route =
            resolve_model_route(None, &req, None, Some("claude-sonnet-5-5".into())).unwrap();
        assert_eq!(route.0, "claude-opus-5-5");
        let profile = Some((
            "codex/gpt-6.1-sol".to_string(),
            Some("openai-codex".to_string()),
        ));
        let route =
            resolve_model_route(profile, &req, None, Some("claude-sonnet-5-5".into())).unwrap();
        assert_eq!(
            route,
            ("codex/gpt-6.1-sol".into(), Some("openai-codex".into())),
            "a profile's provider wins over the request's"
        );
    }

    #[test]
    fn a_plain_profile_model_takes_the_request_provider_only_with_its_own_model() {
        let profile = || Some(("claude-code/claude-haiku-5-5".to_string(), None));
        // The client names the profile's model with its catalog provider.
        let mut req = provider_only_request(None);
        req.provider = Some("claude-code".into());
        req.model = Some("claude-code/claude-haiku-5-5".into());
        let route = resolve_model_route(profile(), &req, None, None).unwrap();
        assert_eq!(route.1.as_deref(), Some("claude-code"));
        // A provider sent with another model (a stale pick) would pin the
        // profile's model to a provider that may not serve it: the router
        // routes it instead.
        req.model = Some("claude-sonnet-5-5".into());
        req.provider = Some("anthropic".into());
        let route = resolve_model_route(profile(), &req, None, None).unwrap();
        assert_eq!(
            route,
            ("claude-code/claude-haiku-5-5".into(), None),
            "a provider never rides with a model it was not sent for"
        );
        req.model = None;
        let route = resolve_model_route(profile(), &req, None, None).unwrap();
        assert_eq!(route.1, None);
    }

    #[test]
    fn without_a_provider_default_the_old_errors_stand() {
        let err = resolve_model_route(None, &provider_only_request(None), None, None).unwrap_err();
        assert!(
            matches!(&err, HarnessError::InvalidRequest(m) if m.contains("NEW session requires `model`")),
            "{err:?}"
        );
        let err =
            resolve_model_route(None, &provider_only_request(Some("s-1")), None, None).unwrap_err();
        assert!(
            matches!(&err, HarnessError::InvalidRequest(m) if m.contains("this session has none")),
            "{err:?}"
        );
    }

    /// `build_options` for a send on a profile whose effort is `effort`, routed
    /// to openai-codex.
    fn profile_send_reasoning(
        effort: &str,
        options: SendOptions,
    ) -> (Option<ThinkingLevel>, Option<BTreeMap<String, Value>>) {
        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            ..options
        });
        let mut agent = resolved_agent(Some("openai-codex::codex/gpt-5.6-sol"));
        agent.reasoning_effort = Some(effort.into());
        let opts = build_options(
            &WorkerConfig::default(),
            &req,
            "codex/gpt-5.6-sol".into(),
            Some("openai-codex".into()),
            Some(&agent),
            crate::prompt::DEFAULT,
        );
        (opts.thinking_level, opts.provider_options)
    }

    #[test]
    fn a_send_without_a_level_runs_at_the_profiles_effort_exactly() {
        let (level, options) = profile_send_reasoning("high", SendOptions::default());
        assert_eq!(level, Some(ThinkingLevel::High));
        assert_eq!(
            serde_json::to_value(options).unwrap(),
            serde_json::json!({ "openai-codex": { "reasoning_effort": "high" } })
        );

        let (level, options) = profile_send_reasoning("ultra", SendOptions::default());
        assert_eq!(level, None, "native-only effort has no enum fallback");
        assert_eq!(
            serde_json::to_value(options).unwrap(),
            serde_json::json!({ "openai-codex": { "reasoning_effort": "ultra" } })
        );
    }

    #[test]
    fn an_explicit_send_level_beats_the_profiles_effort() {
        let (level, options) = profile_send_reasoning(
            "high",
            SendOptions {
                thinking_level: Some(ThinkingLevel::Low),
                ..Default::default()
            },
        );
        assert_eq!(level, Some(ThinkingLevel::Low));
        assert_eq!(options, None, "the profile's native effort is not added");

        for native in [
            serde_json::json!({ "reasoning_effort": "xhigh" }),
            serde_json::json!({ "thinking": "disabled" }),
        ] {
            let sent = BTreeMap::from([("openai-codex".to_string(), native)]);
            let (level, options) = profile_send_reasoning(
                "high",
                SendOptions {
                    provider_options: Some(sent.clone()),
                    ..Default::default()
                },
            );
            assert_eq!(level, None);
            assert_eq!(options, Some(sent), "a native effort is kept as sent");
        }
    }

    #[test]
    fn provider_options_that_name_no_level_keep_the_profiles_effort() {
        for (sent, expected) in [
            (
                serde_json::json!({ "anthropic": { "reasoning_effort": "low" } }),
                serde_json::json!({
                    "anthropic": { "reasoning_effort": "low" },
                    "openai-codex": { "reasoning_effort": "high" },
                }),
            ),
            (
                serde_json::json!({ "openai-codex": { "prompt_cache_key": "k" } }),
                serde_json::json!({
                    "openai-codex": { "prompt_cache_key": "k", "reasoning_effort": "high" },
                }),
            ),
            (
                serde_json::json!({ "claude-code": { "account": "work" } }),
                serde_json::json!({ "openai-codex": { "reasoning_effort": "high" } }),
            ),
            (
                serde_json::json!({ "openai-codex": { "reasoning_effort": null, "thinking": null } }),
                serde_json::json!({
                    "openai-codex": { "reasoning_effort": "high", "thinking": null },
                }),
            ),
        ] {
            let (level, options) = profile_send_reasoning(
                "high",
                SendOptions {
                    provider_options: Some(serde_json::from_value(sent.clone()).unwrap()),
                    ..Default::default()
                },
            );
            assert_eq!(level, Some(ThinkingLevel::High), "{sent}");
            assert_eq!(serde_json::to_value(options).unwrap(), expected, "{sent}");
        }
    }

    /// `start` order: `build_options` applies the profile (the preset names no
    /// field), then the resolved preset replaces both fields wholesale.
    #[test]
    fn the_reasoning_preset_beats_the_profiles_effort() {
        let (thinking_level, provider_options) = profile_send_reasoning(
            "high",
            SendOptions {
                reasoning: Some(ReasoningPreset::Lowest),
                ..Default::default()
            },
        );
        let mut options = bare_options();
        options.thinking_level = thinking_level;
        options.provider_options = provider_options;
        let lowest = ResolvedReasoning {
            thinking_level: Some(ThinkingLevel::Low),
            reasoning_effort: Some("low".into()),
        };
        apply_resolved_reasoning(&mut options, "openai-codex", &lowest);
        assert_eq!(options.thinking_level, Some(ThinkingLevel::Low));
        assert_eq!(
            serde_json::to_value(options.provider_options).unwrap(),
            serde_json::json!({ "openai-codex": { "reasoning_effort": "low" } })
        );
    }

    #[test]
    fn an_unrouted_send_names_a_level_under_any_provider() {
        let native = BTreeMap::from([(
            "openai-codex".to_string(),
            serde_json::json!({ "reasoning_effort": "xhigh" }),
        )]);
        assert!(names_reasoning_level(None, Some(&native), None));
        assert!(!names_reasoning_level(
            None,
            Some(&native),
            Some("anthropic")
        ));
        assert!(!names_reasoning_level(None, None, None));
    }

    #[test]
    fn agent_session_metadata_preserves_existing_keys() {
        let mut agent = resolved_agent(Some("openai-codex::codex/gpt-5.6-sol"));
        agent.reasoning_effort = Some("high".into());
        let metadata = session_metadata_with_agent(
            Some(serde_json::json!({
                "surface": "console",
                "fs_scope": { "root": "/workspace" },
            })),
            Some(&agent),
        )
        .unwrap();

        assert_eq!(metadata["surface"], "console");
        assert_eq!(metadata["fs_scope"]["root"], "/workspace");
        assert_eq!(metadata["agent_profile"]["id"], "tech-leader");
        assert_eq!(
            metadata["agent_profile"]["model"],
            "openai-codex::codex/gpt-5.6-sol"
        );
        assert_eq!(metadata["agent_profile"]["reasoning_effort"], "high");
    }

    #[test]
    fn agent_send_defaults_functions_to_the_configured_baseline() {
        let cfg = WorkerConfig::default();
        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            ..Default::default()
        });
        // Absent policy + agent → the configured default applies.
        let compiled = policy::CompiledPolicy::from(send_functions(&cfg, &req, None));
        assert!(compiled.allows("harness::spawn"));
        assert!(compiled.allows("state::set"));
        // Explicit policy wins over the agent default.
        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            functions: Some(FunctionPolicy {
                allow: vec!["state::get".into()],
                deny: vec![],
                expose: Default::default(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let compiled = policy::CompiledPolicy::from(send_functions(&cfg, &req, None));
        assert!(compiled.allows("state::get"));
        assert!(!compiled.allows("harness::spawn"));
    }

    #[test]
    fn agent_identity_inherits_with_the_prompt_and_sheds_with_it() {
        let cfg = WorkerConfig::default();
        let mut agent = resolved_agent(Some("openai-codex::codex/gpt-5.6-sol"));
        agent.reasoning_effort = Some("high".into());
        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            ..Default::default()
        });
        let prev = build_options(
            &cfg,
            &req,
            "codex/gpt-5.6-sol".into(),
            Some("openai-codex".into()),
            Some(&agent),
            crate::prompt::DEFAULT,
        );

        // A bare steer inherits prompt AND identity, and the profile's
        // reasoning effort stays authoritative past turn 1.
        let mut next = bare_options();
        inherit_prior_system_prompt(&mut next, &prev);
        inherit_prior_reasoning(&mut next, &prev);
        assert_eq!(next.system_prompt, prev.system_prompt);
        assert_eq!(next.agent, prev.agent);
        assert_eq!(next.thinking_level, Some(ThinkingLevel::High));
        assert_eq!(next.provider_options, Some(codex_effort("high")));

        // An explicit prompt field resolves fresh — no inherit call — and the
        // freshly built options carry no identity.
        let explicit = build_options(
            &cfg,
            &agent_send_request(SendOptions {
                system_prompt: Some("be terse".into()),
                ..Default::default()
            }),
            "m".into(),
            None,
            None,
            crate::prompt::DEFAULT,
        );
        assert_eq!(explicit.agent, None);
    }

    /// A profile added with `harness::agent::extend` is part of the frozen
    /// identity: a bare later send inherits the extended prompt, its digests
    /// and the list; a send naming a prompt field sheds all of them.
    #[test]
    fn an_extension_inherits_with_the_identity_and_sheds_with_it() {
        let cfg = WorkerConfig::default();
        let req = agent_send_request(SendOptions {
            agent: Some("tech-leader".into()),
            ..Default::default()
        });
        let mut prev = build_options(
            &cfg,
            &req,
            "m".into(),
            None,
            Some(&resolved_agent(None)),
            crate::prompt::DEFAULT,
        );
        assert!(prev.agent_extensions.is_empty());
        let mut run = resolved_agent(None);
        run.identity.id = "workflow-run".into();
        run.prompt = "# Workflow run protocol".into();
        run.contract_digests =
            BTreeMap::from([("workflow::start".into(), Some("sha256:w".into()))]);
        crate::agent_extend::apply(&mut prev, &run);

        let mut next = bare_options();
        inherit_prior_system_prompt(&mut next, &prev);
        assert_eq!(
            next.system_prompt.as_deref(),
            Some("You are Tech Leader.\n\nDelegate everything.\n\n# Workflow run protocol")
        );
        assert_eq!(next.agent_extensions, ["workflow-run"]);
        assert_eq!(next.preloaded_contracts, prev.preloaded_contracts);

        let explicit = build_options(
            &cfg,
            &agent_send_request(SendOptions {
                system_prompt: Some("be terse".into()),
                ..Default::default()
            }),
            "m".into(),
            None,
            None,
            crate::prompt::DEFAULT,
        );
        assert!(explicit.agent_extensions.is_empty());
        assert_eq!(explicit.preloaded_contracts, None);
        assert!(
            !explicit
                .system_prompt
                .unwrap_or_default()
                .contains("Workflow run protocol")
        );
    }

    #[test]
    fn a_later_send_stays_inside_the_frozen_profile_policy() {
        let mut prev = terminal_record_with_skill_state(1, true);
        prev.options.agent = Some(crate::types::turn::AgentIdentity {
            id: "ro-check".into(),
            name: None,
            icon: None,
            color: None,
            functions_policy: Some(FunctionPolicy {
                allow: vec!["state::get".into()],
                deny: vec!["shell::*".into()],
                expose: Default::default(),
                ..Default::default()
            }),
        });
        let wide = || {
            Some(FunctionPolicy {
                allow: vec!["*".into()],
                deny: Vec::new(),
                expose: Default::default(),
                ..Default::default()
            })
        };
        let clamped = |options: SendOptions, prev: Option<&TurnRecord>| {
            let mut functions = wide();
            clamp_to_inherited_profile(&mut functions, &agent_send_request(options), prev);
            functions
        };

        let kept = clamped(
            SendOptions {
                functions: wide(),
                ..Default::default()
            },
            Some(&prev),
        )
        .unwrap();
        assert_eq!(kept.allow, vec!["state::get"]);
        assert_eq!(kept.deny, vec!["shell::*"]);
        // A prompt field sheds the identity, and its ceiling with it.
        let shed = SendOptions {
            functions: wide(),
            system_prompt: Some("be terse".into()),
            ..Default::default()
        };
        assert_eq!(clamped(shed, Some(&prev)), wide());
        // No prior turn, or one without a profile policy: unchanged.
        assert_eq!(clamped(SendOptions::default(), None), wide());
        prev.options.agent.as_mut().unwrap().functions_policy = None;
        assert_eq!(clamped(SendOptions::default(), Some(&prev)), wide());
    }

    #[tokio::test]
    async fn agent_send_validation_runs_before_profile_rpc() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let cfg = WorkerConfig::default();
        let invalid = agent_send_request(SendOptions {
            agent: Some("fixture".into()),
            system_prompt: Some("conflicting prompt".into()),
            ..Default::default()
        });
        let error = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            resolve_send_agent(&deps, &cfg, &invalid, None, &mut None),
        )
        .await
        .expect("validation must run before profile RPC")
        .unwrap_err();
        assert_eq!(error.code(), "harness/invalid_request");
    }
}

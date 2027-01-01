//! The orchestration events the harness emits, each a private function whose
//! handler returns the event it is called with: `harness::on-ready` after
//! boot, `harness::on-turn-started` / `harness::on-turn-completed` at turn
//! boundaries, `harness::on-message-queued` when a message parks in the
//! mid-turn queue, `harness::on-observers-changed` when a session's observer
//! set or fire count changes, and `harness::on-compaction` when a
//! compaction starts and finishes (`/compact`, autocompact at the end of a
//! turn, and a compaction inside a turn, which emits only its completion)
//! (harness.md § Events emitted). Consumers
//! observe them to react without polling.
//!
//! The harness emits an event by calling its function with `CallAction::Void`,
//! after one `is_observed` check; iii delivers it to every observer whose
//! filters match. An observer of `harness::on-ready` added after boot gets
//! the current ready event as a call of the function for that observer alone
//! (metadata `{ for_observer: <observer id> }`), delivered the same way. None
//! of these functions takes args: consumers select a
//! session with filters on `input.session_id`, and a sub-agent's parent with
//! `input.parent.session_id` or `input.parent_session_id`.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iii_sdk::errors::Error;
use iii_sdk::{
    Call, CallAction, CallRequest, IIIClient, Match, ObserveRejection, Observer, RegisterFunction,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::surface::schema_value;
use crate::types::turn::ParentLink;

pub const ON_ASK_FN: &str = "harness::on-ask";
pub const ON_ASK_SETTLED_FN: &str = "harness::on-ask-settled";
pub const ON_ASK_RELAY_FN: &str = "harness::on-ask-relay";
pub const ON_NEEDS_YOU_FN: &str = "harness::on-needs-you";

/// `harness::on-ask` and `harness::on-ask-settled`: the whole entry, and
/// the root of its conversation tree.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskEvent {
    #[serde(flatten)]
    pub entry: crate::ask_store::Entry,
    /// The root session of the asking session's tree (itself for a root
    /// session), for an observer's `input.root_session_id` filter. Absent
    /// when the harness could not resolve the tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session_id: Option<String>,
}

/// `harness::on-ask-relay`: the worker an answered card's answer went to
/// reported how it is reaching its agent (`harness::ask::relay`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskRelayEvent {
    pub session_id: String,
    pub question_id: String,
    pub relay: crate::ask_store::Relay,
    /// As on [`AskEvent`]: absent when the tree could not be resolved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session_id: Option<String>,
}

/// Whether a Needs-you item appeared or changed (`set`), or went (`clear`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NeedsYouOp {
    Set,
    Clear,
}

/// `harness::on-needs-you`: ids and the index revision only; consumers read
/// `harness::needs-you::list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NeedsYouEvent {
    pub item_id: String,
    pub root_session_id: String,
    pub op: NeedsYouOp,
    pub revision: u64,
}

pub const ON_TURN_STARTED_FN: &str = "harness::on-turn-started";
pub const ON_TURN_COMPLETED_FN: &str = "harness::on-turn-completed";
pub const ON_MESSAGE_QUEUED_FN: &str = "harness::on-message-queued";
pub const ON_MESSAGE_RETURNED_FN: &str = "harness::on-message-returned";
pub const ON_OBSERVERS_CHANGED_FN: &str = "harness::on-observers-changed";
pub const ON_WAITING_CHANGED_FN: &str = "harness::on-waiting-changed";
/// For reading whose sub-agent a session is.
const PARENT_TIMEOUT_MS: u64 = 5_000;
pub const ON_READY_FN: &str = "harness::on-ready";
pub const ON_COMPACTION_FN: &str = "harness::on-compaction";

/// `harness::on-ready`: the harness completed boot and accepts turns.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReadyEvent {
    /// Always `ready`.
    pub status: String,
    pub timestamp: i64,
}

/// `harness::on-turn-started`: a turn began executing (first loop step).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartedEvent {
    pub session_id: String,
    pub turn_id: String,
    pub timestamp: i64,
    /// 0 for a top-level turn.
    pub depth: u32,
    /// The first characters of the message that started the turn (a
    /// sub-agent's task text for a child).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_preview: Option<String>,
    /// That message's entry, when another harness runs the turn: one message
    /// starts each of its turns, also one that waited behind another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// The spawning call, for a sub-agent turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentLink>,
    /// The session this one is displayed under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The Claude Code account the turn runs on and why (`claude-code`
    /// turns, chat-projects phase 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::accounts::AccountRef>,
}

/// `harness::on-turn-completed`: a turn reached a terminal status. A turn that ended
/// while its session was observing and was then stopped completes twice:
/// `terminal: false`, then `terminal: true` when its last observer is gone.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TurnCompletedEvent {
    #[serde(default)]
    pub open_asks: usize,
    pub session_id: String,
    pub turn_id: String,
    /// `completed`, `cancelled` or `failed`.
    pub status: String,
    /// `false` while the session is still observing (an active observer, fired or not), or
    /// when this turn drained a queued message and reseeds the session: the
    /// run continues and a later turn carries the real outcome.
    pub terminal: bool,
    pub timestamp: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The chat whose agent stopped the turn (`cancelled`). Absent when a
    /// person did, and when nobody knows who.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<crate::calling_chat::Sender>,
    /// The latest generation's context accounting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::context_snapshot::ContextSnapshotV1>,
    /// The Claude Code account the turn ran on and why (`claude-code`
    /// turns, chat-projects phase 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::accounts::AccountRef>,
}

/// `harness::on-message-queued`: a pointer to a message parked in the
/// session's queue; consumers refetch `harness::status` → `queued`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MessageQueuedEvent {
    pub session_id: String,
    pub entry_id: String,
    pub queued_at: i64,
    pub timestamp: i64,
}

/// `harness::on-message-returned`: words said aloud left the queue unread:
/// something began to wait for the person's tap before the agent got to them.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MessageReturnedEvent {
    pub session_id: String,
    /// The transcript entry the message would have become.
    pub entry_id: String,
    pub timestamp: i64,
}

/// `harness::on-observers-changed`: a doorbell; consumers refetch
/// `harness::observers::list`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ObserversChangedEvent {
    pub session_id: String,
    pub timestamp: i64,
}

/// `harness::on-waiting-changed`: a doorbell; consumers refetch
/// `harness::waiting::list`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WaitingChangedEvent {
    /// This ring's.
    pub event_id: String,
    pub session_id: String,
    pub timestamp: i64,
}

/// `harness::on-compaction`: a compaction's progress (chat-projects
/// contract C).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CompactionEvent {
    pub session_id: String,
    pub compaction_id: String,
    /// `started` or `completed`. A compaction inside a turn (`inline`,
    /// `limit`) emits only `completed`.
    pub phase: String,
    pub timestamp: i64,
    /// What started it: `command`, `auto`, `inline` or `limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<crate::compaction::Trigger>,
    /// `command`, `auto`, `auto_inline` or `limit`, for older readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// `auto` and `inline`: the threshold crossed (`effective_tokens`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_tokens: Option<u64>,
    /// `auto` and `inline`: the rule that set the threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<crate::autocompact::Rule>,
    /// `completed` only: `ok`, `busy`, `empty`, `failed` or `cancelled` (a
    /// Stop abandoned an automatic compaction).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// `completed` only: the user-facing message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_after: Option<u64>,
    /// `completed` only: the whole context's tokens before and after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_after: Option<u64>,
    /// `completed` with `failed` only: why the summariser failed, as
    /// context-manager said (1.3.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<crate::clients::context::CompactFailure>,
}

/// Registers one event function: private, and its handler returns the event.
fn register_event(iii: &IIIClient, id: &str, description: &str, format: Value) {
    iii.register_function(id, event_registration(description, format));
}

pub(crate) fn event_registration(description: &str, format: Value) -> RegisterFunction {
    RegisterFunction::new(|event: Value| Ok::<Value, Error>(event))
        .description(description)
        .request_format(format.clone())
        .response_format(format)
        .private()
}

/// Capture mode only (`III_HARNESS_SYNTHETIC_GENERATION_CAPTURE=1` at boot):
/// the generation witnesses and the synthetic Memory receipt. Private
/// authenticates writers, NOT readers: only the operator's isolated synthetic
/// stack boundary permits this unsafe mode. Their observers take no args.
fn register_capture_events(iii: &IIIClient) {
    use crate::clients::router::generation_capture::{
        GenerationEvent, MEMORY_RECEIPT, MemoryReceipt, REQUEST, RESPONSE,
    };
    let no_args = serde_json::json!({
        "type": "object", "additionalProperties": false, "maxProperties": 0
    });
    let witness = "Private Harness-owned final SDK dispatch byte witness v2. Default off; only operator process-start III_HARNESS_SYNTHETIC_GENERATION_CAPTURE=1 permits a separate isolated synthetic stack (unsafe otherwise; operator must isolate readers and exclude real data). Malformed values denied. No observation args; correlate request/success/current update and source receipts per generation, not an all-global-sequence fence. Request carries bounded normalized whole-line SHA-256, role and numeric location; response carries success/error/cancelled without raw text. Both complete events and matching internal assistant_entry_id plus independently authenticated Harness assistant update are required (origin.generation_id is a hint, not authority); missing/gaps/truncation are unavailable. No replay. Not provider receipt or Memory provenance. Digests allow finite-source dictionary attacks: restrict observers using engine policy; private authenticates source, not readers.";
    let receipt = "Synthetic-only private producer attestation of the actual Memory observer call. Join independently authenticated Memory output digest and normalized append ordinal/body to v2 SourceSlot; collector activation is not original activation. Missing/evicted receipts unavailable; deduplicate receipt IDs and bind session/turn/step. Digests are dictionary-risk, not anonymous; private authenticates emitter, not reader.";
    for (id, description, format) in [
        (REQUEST, witness, schema_value::<GenerationEvent>()),
        (RESPONSE, witness, schema_value::<GenerationEvent>()),
        (MEMORY_RECEIPT, receipt, schema_value::<MemoryReceipt>()),
    ] {
        iii.on_observer_added_for(id, |observer: Observer| async move {
            if !observer.args_value().is_null() && observer.args_value() != &serde_json::json!({}) {
                return Err(ObserveRejection::new(
                    "FORBIDDEN",
                    "Capture events accept no observation args.",
                ));
            }
            refuse_spawn_target(observer).await
        });
        iii.register_function(
            id,
            event_registration(description, format).args_format_value(no_args.clone()),
        );
    }
}

/// An observer of a turn event never targets `harness::spawn`: delivery
/// never creates an agent, so the observer is refused when it is added
/// rather than no-op (or worse) on every turn.
pub(crate) async fn refuse_spawn_target(obs: Observer) -> Result<(), ObserveRejection> {
    if obs.target() == crate::functions::SPAWN_ID {
        return Err(ObserveRejection::new(
            "FORBIDDEN",
            "harness::spawn is not an observer target: delivery never creates an agent. Spawn \
             children directly and watch what they write.",
        ));
    }
    Ok(())
}

/// The harness's event emitter. Cloned into [`crate::deps::Deps`].
#[derive(Clone)]
pub struct TurnEvents {
    iii: Arc<IIIClient>,
    ready: Arc<AtomicBool>,
    /// Who hears inside the harness that what a session waits for may have changed.
    waiting: Arc<std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedSender<String>>>>,
}

impl TurnEvents {
    /// Set the event functions' hooks, then register them, and return the
    /// emitter.
    pub fn register(iii: &Arc<IIIClient>) -> Self {
        Self::register_with_capture_mode(
            iii,
            crate::clients::router::generation_capture::capture_mode_at_boot(),
        )
    }

    pub(crate) fn register_with_capture_mode(
        iii: &Arc<IIIClient>,
        capture_mode: crate::clients::router::generation_capture::CaptureMode,
    ) -> Self {
        let ready = Arc::new(AtomicBool::new(false));

        // An observer added after boot receives the current ready state once
        // it is active: a call of `harness::on-ready` with metadata
        // `{ for_observer: <its id> }`, which the match hook gives to that
        // observer alone, so iii delivers it with the observer's `capture`,
        // filters and policy, in the shape of every ready event. Readiness is
        // read after the observer is active: a ready call made before that
        // missed it, and one made after reaches it (a second ready event is
        // harmless).
        iii.on_observation_match_for(ON_READY_FN, Match::predicate(for_observer_or_every));
        iii.on_observer_added_for(ON_READY_FN, {
            let iii = iii.clone();
            let ready = ready.clone();
            move |obs: Observer| {
                let iii = iii.clone();
                let ready = ready.clone();
                async move {
                    tokio::spawn(send_ready(iii, ready, obs));
                    Ok::<(), ObserveRejection>(())
                }
            }
        });
        iii.on_observer_added_for(ON_TURN_STARTED_FN, refuse_spawn_target);
        iii.on_observer_added_for(ON_TURN_COMPLETED_FN, refuse_spawn_target);

        register_event(
            iii,
            ON_READY_FN,
            "The harness completed boot and can accept turns. An observer added later receives \
             the current ready event once it is active, delivered like every call of this \
             function (a call with metadata { for_observer: <observer id> }).",
            schema_value::<ReadyEvent>(),
        );
        register_event(
            iii,
            ON_TURN_STARTED_FN,
            "A harness turn began executing (first loop step). For UIs and infrastructure only: \
             agents cannot observe it. A sub-agent's end reaches its spawning session \
             as a `[notification] child …` notification, except a cancelled child, and a \
             successful one when the spawn result says only failures report.",
            schema_value::<TurnStartedEvent>(),
        );
        register_event(
            iii,
            ON_TURN_COMPLETED_FN,
            "A harness turn reached a terminal status (completed/cancelled/failed). For UIs and \
             infrastructure only: agents cannot observe it. A sub-agent's end reaches its spawning \
             session as a `[notification] child …` notification, except a cancelled child, and \
             a successful one when the spawn result says only failures report.",
            schema_value::<TurnCompletedEvent>(),
        );
        for id in [ON_ASK_FN, ON_ASK_SETTLED_FN] {
            iii.on_observer_added_for(id, refuse_spawn_target);
            register_event(
                iii,
                id,
                "A durable ask was accepted or changed state. Carries the whole entry, and root_session_id when the session tree resolved. For UIs and infrastructure only (filter on input.root_session_id or input.session_id): agents cannot observe it.",
                schema_value::<AskEvent>(),
            );
        }
        iii.on_observer_added_for(ON_ASK_RELAY_FN, refuse_spawn_target);
        register_event(
            iii,
            ON_ASK_RELAY_FN,
            "The worker an answered card's answer went to reported how it is reaching its agent: \
             relay.state applying, applied or failed (with attach, the command that opens the \
             agent's terminal). Not a second settle: harness::on-ask-settled stays once per card. \
             For UIs and infrastructure only (filter on input.root_session_id or input.session_id): \
             agents cannot observe it.",
            schema_value::<AskRelayEvent>(),
        );
        iii.on_observer_added_for(ON_NEEDS_YOU_FN, refuse_spawn_target);
        register_event(
            iii,
            ON_NEEDS_YOU_FN,
            "An item of the Needs-you index appeared or changed (op set) or went (op clear): a \
             card, a failed answer relay or a held approval that waits on a person. Ids and the \
             index revision only: read harness::needs-you::list (filter on input.root_session_id). \
             For UIs and infrastructure only: agents cannot observe it.",
            schema_value::<NeedsYouEvent>(),
        );
        register_event(
            iii,
            ON_MESSAGE_QUEUED_FN,
            "A message parked in a session's server-side queue while its turn streams. For UIs \
             and infrastructure only (filter on input.session_id): agents cannot observe it.",
            schema_value::<MessageQueuedEvent>(),
        );
        let returned = event_registration(
            "Words said aloud (harness::send with options.voice.returnable) left a session's \
             queue unread, because something began to wait for the person's tap before the agent \
             got to them. The agent never sees them. For UIs and infrastructure only (filter on \
             input.session_id): agents cannot observe it.",
            schema_value::<MessageReturnedEvent>(),
        );
        let title = serde_json::json!({ "title": "Words said aloud were given back" });
        iii.register_function(ON_MESSAGE_RETURNED_FN, returned.metadata(title));
        register_event(
            iii,
            ON_OBSERVERS_CHANGED_FN,
            "A session's observer set or fire count changed: refetch harness::observers::list. \
             For UIs and infrastructure only (filter on input.session_id): agents cannot observe it.",
            schema_value::<ObserversChangedEvent>(),
        );
        register_event(
            iii,
            ON_WAITING_CHANGED_FN,
            "What a session waits for may have changed: refetch harness::waiting::list. For UIs \
             and infrastructure only (filter on input.session_id): agents cannot observe it.",
            schema_value::<WaitingChangedEvent>(),
        );
        if capture_mode
            == crate::clients::router::generation_capture::CaptureMode::SyntheticIsolation
        {
            register_capture_events(iii);
        }
        crate::deletion_events::register(iii);
        register_event(
            iii,
            ON_COMPACTION_FN,
            "A compaction of a session started (`phase: started`) or finished \
             (`phase: completed`, with `status` ok/busy/empty/failed/cancelled and the \
             user-facing `message`). `trigger` says what started it: command (/compact), auto \
             (the end of a turn past the autocompact threshold), inline (a turn's assembly at \
             the autocompact budget) or limit (at the model's limit); inline and limit emit only \
             `completed`. For UIs and infrastructure only (filter on input.session_id or \
             input.compaction_id): agents cannot observe it.",
            schema_value::<CompactionEvent>(),
        );
        register_event(
            iii,
            crate::functions::projects::ON_CHANGED_FN,
            crate::functions::projects::ON_CHANGED_DESC,
            schema_value::<crate::functions::projects::ProjectsChangedEvent>(),
        );
        register_event(
            iii,
            crate::functions::chat_settings::ON_CHANGED_FN,
            crate::functions::chat_settings::ON_CHANGED_DESC,
            schema_value::<crate::functions::chat_settings::ChatSettingsChangedEvent>(),
        );
        register_event(
            iii,
            crate::functions::harnesses::ON_MODELS_CHANGED_FN,
            crate::functions::harnesses::ON_MODELS_CHANGED_DESC,
            schema_value::<crate::functions::harnesses::ModelsChangedEvent>(),
        );
        // Listed as internal: the apps look for it there, and an agent
        // neither calls nor observes it.
        iii.register_function(
            crate::background::ON_CHANGED_ID,
            event_registration(
                crate::background::ON_CHANGED_DESC,
                schema_value::<crate::background::Notice>(),
            )
            .metadata(serde_json::json!({ "internal": true })),
        );
        tracing::info!(
            "registered harness::on-ready / on-turn-started / on-turn-completed / \
             on-ask / on-ask-settled / on-ask-relay / on-needs-you / on-message-queued / on-message-returned / on-observers-changed / on-waiting-changed / on-session-tree-deletion / on-compaction / \
             projects::on-changed / chat-settings::on-changed / harnesses::on-models-changed"
        );

        Self {
            iii: iii.clone(),
            ready,
            waiting: Arc::default(),
        }
    }

    /// The sessions [`Self::emit_waiting_changed`] names from now on, whether or not
    /// anybody observes the event.
    pub(crate) fn follow_waiting(&self) -> tokio::sync::mpsc::UnboundedReceiver<String> {
        let (tell, told) = tokio::sync::mpsc::unbounded_channel();
        *self.waiting.lock().unwrap_or_else(|p| p.into_inner()) = Some(tell);
        told
    }

    /// Tell who follows the waiting inside the harness, and nobody else.
    pub(crate) fn tell_waiting<'a>(&self, session_ids: impl IntoIterator<Item = &'a str>) {
        if let Some(tell) = &*self.waiting.lock().unwrap_or_else(|p| p.into_inner()) {
            for session_id in session_ids {
                let _ = tell.send(session_id.to_string());
            }
        }
    }

    /// Announce readiness after all turn dependencies and lifecycle observers
    /// are in place. Observers added later receive it from the added hook.
    pub async fn emit_ready(&self) {
        self.ready.store(true, Ordering::SeqCst);
        self.emit(ON_READY_FN, ready_payload()).await;
    }

    /// A message parked in the session's `harness_queue` (send's queue path).
    /// The payload is a pointer, not the message — consumers refetch
    /// `harness::status` → `queued` (idempotent under at-least-once delivery).
    pub async fn emit_queued(&self, session_id: &str, entry_id: &str, queued_at: i64) {
        tracing::info!(session_id, entry_id, "message queued");
        if !self.iii.is_observed(ON_MESSAGE_QUEUED_FN) {
            return;
        }
        let payload = serde_json::json!({
            "session_id": session_id,
            "entry_id": entry_id,
            "queued_at": queued_at,
            "timestamp": now_ms(),
        });
        self.emit(ON_MESSAGE_QUEUED_FN, payload).await;
    }

    pub async fn emit_returned(&self, session_id: &str, entry_id: &str) {
        tracing::info!(session_id, entry_id, "words given back");
        if !self.iii.is_observed(ON_MESSAGE_RETURNED_FN) {
            return;
        }
        let payload = serde_json::json!({
            "session_id": session_id,
            "entry_id": entry_id,
            "timestamp": now_ms(),
        });
        self.emit(ON_MESSAGE_RETURNED_FN, payload).await;
    }

    /// Doorbell only — a session's observer set or fires count changed;
    /// consumers refetch `harness::observers::list`. No per-event logging:
    /// a single fire rings twice (claim + retirement).
    pub async fn emit_observers_changed(&self, session_id: &str) {
        let payload = serde_json::json!({
            "session_id": session_id,
            "timestamp": now_ms(),
        });
        self.emit(ON_OBSERVERS_CHANGED_FN, payload).await;
        self.emit_waiting_changed([session_id]).await;
        self.ring_the_parent(session_id);
    }

    /// A sub-agent that ended its turn is in its parent's list for as long as it observes
    /// something, and no turn of it says so there.
    fn ring_the_parent(&self, session_id: &str) {
        if !self.iii.is_observed(ON_WAITING_CHANGED_FN) {
            return;
        }
        let (events, session_id) = (self.clone(), session_id.to_string());
        tokio::spawn(async move {
            let session =
                crate::clients::session::SessionClient::new(events.iii.clone(), PARENT_TIMEOUT_MS);
            let metadata = match session.metadata_of(&session_id).await {
                Ok(metadata) => metadata.unwrap_or_default(),
                Err(error) => {
                    tracing::warn!(%session_id, %error, "could not read whose sub-agent observes something else now");
                    return;
                }
            };
            let parent = metadata.get("parent_session_id").and_then(Value::as_str);
            events.emit_waiting_changed(parent).await;
        });
    }

    /// Doorbell only: what these sessions wait for may have changed; consumers refetch
    /// `harness::waiting::list`. A turn rings for the session above it too.
    pub async fn emit_waiting_changed<'a>(&self, session_ids: impl IntoIterator<Item = &'a str>) {
        // Once each: a card's session is often its own root.
        let session_ids = session_ids.into_iter().collect::<BTreeSet<_>>();
        self.tell_waiting(session_ids.iter().copied());
        if !self.iii.is_observed(ON_WAITING_CHANGED_FN) {
            return;
        }
        for session_id in session_ids {
            let payload = serde_json::json!({
                "event_id": crate::ids::new_event_id(),
                "session_id": session_id,
                "timestamp": now_ms(),
            });
            self.emit(ON_WAITING_CHANGED_FN, payload).await;
        }
    }

    /// An explicit compaction's progress (`crate::compaction::event_payload`).
    /// Every client also gets it durably: the start notice and the outcome
    /// row land in the transcript; this is the live signal for consumers that
    /// track the operation itself.
    pub async fn emit_compaction(&self, _session_id: &str, payload: Value) {
        self.emit(ON_COMPACTION_FN, payload).await;
    }

    /// A chat project was created, updated or deleted
    /// (`harness::projects::on-changed`).
    pub async fn emit_projects_changed(&self, payload: Value) {
        self.emit(crate::functions::projects::ON_CHANGED_FN, payload)
            .await;
    }

    /// `message_preview` is the first characters of the user message that
    /// started the turn (a sub-agent's task text for a child), so a consumer
    /// can name the turn without reading the transcript; `depth` is 0 for a
    /// top-level turn.
    #[allow(clippy::too_many_arguments)]
    pub async fn emit_started(
        &self,
        session_id: &str,
        turn_id: &str,
        parent: Option<&ParentLink>,
        display_parent: Option<&str>,
        message_preview: Option<&str>,
        entry_id: Option<&str>,
        depth: u32,
        account: Option<&crate::accounts::TurnAccount>,
    ) {
        tracing::info!(session_id, turn_id, "turn started");
        self.emit_waiting_changed(with_parents(session_id, parent, display_parent))
            .await;
        if !self.iii.is_observed(ON_TURN_STARTED_FN) {
            return;
        }
        let mut payload = serde_json::json!({
            "session_id": session_id,
            "turn_id": turn_id,
            "timestamp": now_ms(),
            "depth": depth,
        });
        if let Some(preview) = message_preview.filter(|p| !p.trim().is_empty()) {
            payload["message_preview"] = Value::String(preview.to_string());
        }
        if let Some(entry_id) = entry_id {
            payload["entry_id"] = Value::String(entry_id.to_string());
        }
        put_parent(&mut payload, parent, display_parent);
        put_account(&mut payload, account);
        self.emit(ON_TURN_STARTED_FN, payload).await;
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn emit_completed(
        &self,
        session_id: &str,
        turn_id: &str,
        status: &str,
        result: Option<&Value>,
        result_error: Option<&str>,
        reason: Option<&str>,
        parent: Option<&ParentLink>,
        display_parent: Option<&str>,
        terminal: bool,
        context: Option<&crate::context_snapshot::ContextSnapshotV1>,
        open_asks: usize,
        account: Option<&crate::accounts::TurnAccount>,
        stopped_by: Option<&crate::calling_chat::Sender>,
    ) {
        tracing::info!(
            session_id,
            turn_id,
            status,
            result_error,
            terminal,
            "turn completed"
        );
        self.emit_waiting_changed(with_parents(session_id, parent, display_parent))
            .await;
        if !self.iii.is_observed(ON_TURN_COMPLETED_FN) {
            return;
        }
        // `terminal: false` marks a turn whose session is still observing (an
        // active one-shot observer that notifies it) — the run continues and a later turn in the
        // same session carries the real outcome. Consumers should treat
        // non-terminal completions as progress and finalize only on
        // `terminal: true`.
        let mut payload = serde_json::json!({
            "session_id": session_id,
            "turn_id": turn_id,
            "status": status,
            "terminal": terminal,
            "open_asks": open_asks,
            "timestamp": now_ms(),
        });
        if let Some(r) = result {
            payload["result"] = r.clone();
        }
        if let Some(e) = result_error {
            payload["result_error"] = Value::String(e.to_string());
        }
        if let Some(r) = reason {
            payload["reason"] = Value::String(r.to_string());
        }
        put_parent(&mut payload, parent, display_parent);
        // The latest generation's context accounting (categories, budget,
        // usage) so live consumers never re-walk the transcript for it.
        if let Some(snapshot) = context {
            payload["context"] = serde_json::to_value(snapshot).unwrap_or(Value::Null);
        }
        put_account(&mut payload, account);
        if let Some(stopped_by) = stopped_by {
            payload["stopped_by"] = serde_json::json!(stopped_by);
        }
        self.emit(ON_TURN_COMPLETED_FN, payload).await;
    }

    /// Whether something observes `function_id`: an event's payload is
    /// worth building.
    pub fn observed(&self, function_id: &str) -> bool {
        self.iii.is_observed(function_id)
    }

    pub async fn emit_ask(
        &self,
        function_id: &str,
        entry: &crate::ask_store::Entry,
        root_session_id: Option<String>,
    ) {
        let event = AskEvent {
            entry: entry.clone(),
            root_session_id,
        };
        self.emit(
            function_id,
            serde_json::to_value(event).expect("ask entry serializes"),
        )
        .await;
    }

    /// `harness::on-ask-relay` for an entry that just took a relay state.
    pub async fn emit_ask_relay(
        &self,
        entry: &crate::ask_store::Entry,
        root_session_id: Option<String>,
    ) {
        let Some(relay) = entry.relay.clone() else {
            return;
        };
        let event = AskRelayEvent {
            session_id: entry.session_id.clone(),
            question_id: entry.question_id.clone(),
            relay,
            root_session_id,
        };
        self.emit(
            ON_ASK_RELAY_FN,
            serde_json::to_value(event).expect("relay event serializes"),
        )
        .await;
    }

    pub async fn emit_needs_you(&self, event: &NeedsYouEvent) {
        self.emit(
            ON_NEEDS_YOU_FN,
            serde_json::to_value(event).expect("needs-you event serializes"),
        )
        .await;
    }

    /// Call the event function, fire-and-forget: iii delivers the call to
    /// each observer whose filters match it. Nothing is built or sent when
    /// nobody observes the function.
    async fn emit(&self, function_id: &str, payload: Value) {
        if !self.iii.is_observed(function_id) {
            return;
        }
        let request = CallRequest {
            function_id: function_id.to_string(),
            payload,
            action: Some(CallAction::Void),
            timeout_ms: None,
        };
        if let Err(error) = self.iii.call(request).await {
            tracing::warn!(function_id, %error, "harness event call failed");
        }
    }
}

/// A turn's session, and the ones that list it as their sub-agent.
fn with_parents<'a>(
    session_id: &'a str,
    parent: Option<&'a ParentLink>,
    display_parent: Option<&'a str>,
) -> impl Iterator<Item = &'a str> {
    let parent = parent.map(|parent| parent.session_id.as_str());
    [session_id].into_iter().chain(parent).chain(display_parent)
}

/// Call an event function fire-and-forget, when something observes it.
pub async fn emit_void(iii: &IIIClient, function_id: &str, payload: Value) {
    if !iii.is_observed(function_id) {
        return;
    }
    let request = CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: Some(CallAction::Void),
        timeout_ms: None,
    };
    if let Err(error) = iii.call(request).await {
        tracing::warn!(function_id, %error, "harness event call failed");
    }
}

/// `account {id, source}` on a turn event, for a turn that has one.
fn put_account(payload: &mut Value, account: Option<&crate::accounts::TurnAccount>) {
    if let Some(account) = account {
        payload["account"] = serde_json::to_value(account.public()).unwrap_or(Value::Null);
    }
}

fn ready_payload() -> Value {
    serde_json::json!({
        "status": "ready",
        "timestamp": now_ms(),
    })
}

/// The match hook of a function that sends one observer a call of its own:
/// a call whose metadata names an observer (`for_observer`) goes to that
/// observer alone, every other call to every observer.
fn for_observer_or_every(obs: &Observer, call: &Call) -> bool {
    call.metadata
        .as_ref()
        .and_then(|metadata| metadata.get("for_observer"))
        .and_then(Value::as_str)
        .is_none_or(|id| id == obs.id())
}

/// Send `obs` the ready event once the observer is active, when the harness
/// is ready by then: a call of `harness::on-ready` for that observer alone.
/// A rejected observer gets nothing.
async fn send_ready(iii: Arc<IIIClient>, ready: Arc<AtomicBool>, obs: Observer) {
    if obs.accepted().await.is_err() || !ready.load(Ordering::SeqCst) {
        return;
    }
    let request = CallRequest::new(ON_READY_FN, ready_payload())
        .metadata(serde_json::json!({ "for_observer": obs.id() }))
        .action(CallAction::Void);
    if let Err(error) = iii.call(request).await {
        tracing::warn!(
            function_id = ON_READY_FN,
            observer = %obs.id(),
            %error,
            "ready event for a new observer failed"
        );
    }
}

/// A turn's parent on an event or a hook input: `parent` is a sub-agent's
/// live link, `parent_session_id` the session it is displayed under.
pub(crate) fn put_parent(
    payload: &mut Value,
    parent: Option<&ParentLink>,
    display_parent: Option<&str>,
) {
    if let Some(p) = parent {
        payload["parent"] = serde_json::to_value(p).unwrap_or(Value::Null);
    }
    if let Some(dp) = display_parent {
        payload["parent_session_id"] = Value::String(dp.to_string());
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The published formats describe exactly what the emitters send, so a
    /// consumer's filters on `input.<field>` resolve against a real schema.
    #[test]
    fn event_formats_round_trip_the_emitted_payloads() {
        let started: TurnStartedEvent = serde_json::from_value(json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "timestamp": 1,
            "depth": 1,
            "message_preview": "go",
            "parent": { "session_id": "p_1", "turn_id": "t", "function_call_id": "fc" },
            "parent_session_id": "root_1",
        }))
        .unwrap();
        assert_eq!(started.parent.unwrap().session_id, "p_1");

        let completed: TurnCompletedEvent = serde_json::from_value(json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "status": "completed",
            "terminal": false,
            "timestamp": 2,
        }))
        .unwrap();
        assert!(!completed.terminal);

        let compaction: CompactionEvent = serde_json::from_value(json!({
            "session_id": "s_1",
            "compaction_id": "c_1",
            "phase": "completed",
            "timestamp": 3,
            "status": "ok",
            "message": "compacted",
            "entry_ids": ["e_1"],
        }))
        .unwrap();
        assert_eq!(compaction.status.as_deref(), Some("ok"));
    }

    /// The turn events and the pre_generate hook input share these fields,
    /// so a consumer reads one shape on both.
    #[test]
    fn put_parent_writes_what_the_turn_events_publish() {
        let link = ParentLink {
            session_id: "p_1".into(),
            turn_id: "t_p".into(),
            function_call_id: "fc".into(),
        };

        let mut completed = json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "status": "completed",
            "terminal": true,
            "timestamp": 2,
        });
        put_parent(&mut completed, Some(&link), Some("root_1"));
        assert_eq!(completed["parent"], serde_json::to_value(&link).unwrap());
        assert_eq!(completed["parent_session_id"], json!("root_1"));
        let event: TurnCompletedEvent = serde_json::from_value(completed).unwrap();
        assert_eq!(event.parent, Some(link.clone()));
        assert_eq!(event.parent_session_id.as_deref(), Some("root_1"));

        let mut started = json!({
            "session_id": "s_1",
            "turn_id": "t_1",
            "timestamp": 1,
            "depth": 1,
        });
        put_parent(&mut started, Some(&link), Some("root_1"));
        let event: TurnStartedEvent = serde_json::from_value(started).unwrap();
        assert_eq!(event.parent, Some(link));
        assert_eq!(event.parent_session_id.as_deref(), Some("root_1"));

        let mut top = json!({ "session_id": "s_1", "turn_id": "t_1" });
        let before = top.clone();
        put_parent(&mut top, None, None);
        assert_eq!(top, before);
    }

    /// `account {id, source}` (chat-projects contract D), never the
    /// project the ledger counts the turn under.
    #[test]
    fn put_account_writes_what_the_turn_events_publish() {
        let account = crate::accounts::TurnAccount {
            id: "work".into(),
            source: crate::accounts::AccountSource::Project,
            project_id: Some("prj_1".into()),
            family: None,
            name: None,
            why: None,
        };
        let mut started = json!({ "session_id": "s_1", "turn_id": "t_1", "timestamp": 1,
            "depth": 0 });
        put_account(&mut started, Some(&account));
        assert_eq!(
            started["account"],
            json!({ "id": "work", "source": "project" })
        );
        let event: TurnStartedEvent = serde_json::from_value(started).unwrap();
        assert_eq!(event.account, Some(account.public()));

        let mut completed = json!({ "session_id": "s_1", "turn_id": "t_1",
            "status": "failed", "terminal": true, "timestamp": 2 });
        put_account(&mut completed, Some(&account));
        let event: TurnCompletedEvent = serde_json::from_value(completed).unwrap();
        assert_eq!(event.account, Some(account.public()));

        let mut other = json!({ "session_id": "s_1" });
        put_account(&mut other, None);
        assert_eq!(other, json!({ "session_id": "s_1" }));
    }

    #[test]
    fn every_event_function_follows_the_on_naming() {
        for id in [
            ON_READY_FN,
            ON_TURN_STARTED_FN,
            ON_TURN_COMPLETED_FN,
            ON_MESSAGE_QUEUED_FN,
            ON_MESSAGE_RETURNED_FN,
            ON_OBSERVERS_CHANGED_FN,
            ON_WAITING_CHANGED_FN,
            ON_COMPACTION_FN,
        ] {
            assert!(id.starts_with("harness::on-"), "{id}");
        }
    }

    // Prevents: a parent's list that misses its sub-agent's start or end.
    #[test]
    fn a_turn_rings_for_the_sessions_above_it() {
        let parent = ParentLink {
            session_id: "above".into(),
            turn_id: "t".into(),
            function_call_id: "c".into(),
        };
        let rung = |parent, display| with_parents("s", parent, display).collect::<Vec<_>>();
        assert_eq!(rung(Some(&parent), None), ["s", "above"]);
        assert_eq!(rung(None, Some("beside")), ["s", "beside"]);
        assert_eq!(rung(None, None), ["s"]);
    }

    #[test]
    fn ready_payload_says_ready() {
        assert_eq!(ready_payload()["status"], json!("ready"));
    }
}

//! The durable turn loop (harness.md § The loop). One `harness::turn` step
//! assembles context, generates one assistant message, dispatches any function
//! calls, then either re-enqueues (model reacts to results / steering) or
//! finalises the turn. Steps are at-least-once: the stale-step guard,
//! deterministic entry ids, and per-call checkpoints make redelivery safe.

use async_trait::async_trait;
use futures_util::future::BoxFuture;
use iii_helpers::observability::opentelemetry::trace::{Status, TraceContextExt as _};
use iii_helpers::observability::opentelemetry::{Context, KeyValue};
use iii_sdk::protocol::CallRequest;
use iii_sdk::{CallAction, IIIClient};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::call;
use crate::clients::router::{ChatError, ChatParams, StreamSink};
use crate::clients::{LoadedEntry, SessionClient};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::ids;
use crate::policy::{self, CallKind, CompiledPolicy};
pub use crate::queue::TURN_QUEUE;
use crate::stack::boxed;
use crate::types::content::ContentBlock;
use crate::types::event::ErrorKind;
use crate::types::message::{AgentMessage, AssistantMessage, ErrorDetails, empty_assistant};
use crate::types::model::AgentFunction;
use crate::types::turn::{
    CallCheckpoint, CallState, ExposeMode, FunctionPolicy, IdemRecord, ResponseLanguage,
    TurnFailure, TurnFailureDetails, TurnRecord, TurnStatus,
};

#[derive(Clone, Copy)]
struct FailureInfo<'a> {
    code: &'a str,
    phase: &'static str,
    retryable: bool,
    kind: Option<ErrorKind>,
    detail: Option<&'a str>,
    provider: Option<&'a str>,
    model: Option<&'a str>,
    /// The usage limit a `rate_limited` generation hit (D147).
    limit: Option<&'a ErrorDetails>,
}

impl FailureInfo<'_> {
    /// What the turn record keeps, for `harness::status`.
    fn stored(&self) -> TurnFailure {
        let mut details = self.limit.map(|limit| TurnFailureDetails {
            usage_limit: limit.usage_limit,
            window: limit.window.clone(),
            resets_at_ms: limit.resets_at_ms,
            ..Default::default()
        });
        let signed_out = self.kind == Some(ErrorKind::AuthExpired);
        // The harness's own codes say it already.
        if signed_out && !crate::limit_wait::is_sign_in(self.code) {
            details.get_or_insert_with(Default::default).signed_out = true;
        }
        TurnFailure {
            code: self.code.to_string(),
            retryable: self.retryable,
            details,
        }
    }
}

/// tmux, or the projects a pin may come from, could not be read when the
/// turn started, and the transient resumes ran out. Retryable.
const ACCOUNTS_UNAVAILABLE_FAILURE: FailureInfo<'static> = FailureInfo {
    code: crate::accounts::ACCOUNTS_UNAVAILABLE_CODE,
    phase: "pre_turn",
    retryable: true,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

/// A chat's own try at its usage limit would have run on another account than
/// the one it waited with.
const ACCOUNT_CHANGED_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.account_changed",
    phase: "pre_turn",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};
const ACCOUNT_CHANGED_MESSAGE: &str = "The account was changed just as this conversation was to carry on after its usage limit. Nothing was sent. Send a message, or try again, to go on with the new account.";

/// A turn pinned (by its conversation, project or side chat lock) to a
/// Claude Code account that tmux no longer has.
const UNKNOWN_ACCOUNT_FAILURE: FailureInfo<'static> = FailureInfo {
    code: crate::accounts::UNKNOWN_ACCOUNT_CODE,
    phase: "pre_turn",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

/// Pause before the first step runs again after tmux (or the projects)
/// could not be read, per attempt.
const ACCOUNT_RETRY_BACKOFF_MS: u64 = 500;

const INTERNAL_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.turn_internal",
    phase: "execution",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

const CONTEXT_OVERFLOW_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.context_overflow",
    phase: "context_assembly",
    retryable: false,
    kind: Some(ErrorKind::ContextOverflow),
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

/// An assembly overflow on a model the router catalog does not list: the
/// context manager fell back to conservative limits, so the overflow says
/// nothing about the conversation.
const UNKNOWN_MODEL_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.unknown_model",
    phase: "context_assembly",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

const BUDGET_EXCEEDED_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.budget_exceeded",
    phase: "budget_preflight",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

const BUDGET_UNAVAILABLE_FAILURE: FailureInfo<'static> = FailureInfo {
    code: "harness.budget_unavailable",
    phase: "budget_preflight",
    retryable: false,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

/// Provider adapters add framing outside the fields visible to the harness.
/// Keep a small fixed reserve in addition to the deterministic JSON estimate.
const PROVIDER_FRAMING_ALLOWANCE_TOKENS: u64 = 64;

/// Assembly headroom reserved when dynamic pre-generate hooks are bound and
/// the turn has not measured their text yet: hook appends land AFTER
/// assembly fits the context, so without a reservation any append overflows
/// an exactly-full context and fails the turn.
const PRE_GENERATE_HOOK_ALLOWANCE_TOKENS: u64 = 256;

/// Extra margin folded into the one-shot re-assembly after a post-assembly
/// overflow, covering hook-output variance on the retry.
const REASSEMBLY_HEADROOM_MARGIN_TOKENS: u64 = 256;

fn estimate_request_overhead_tokens(
    response_format: Option<&Value>,
    provider_options: Option<&Value>,
) -> u64 {
    let mut fields = serde_json::Map::new();
    if let Some(response_format) = response_format {
        fields.insert("response_format".to_string(), response_format.clone());
    }
    if let Some(provider_options) = provider_options {
        fields.insert("provider_options".to_string(), provider_options.clone());
    }
    let serialized_chars = Value::Object(fields).to_string().chars().count() as u64;
    let serialized_tokens = serialized_chars.saturating_add(3) / 4;
    PROVIDER_FRAMING_ALLOWANCE_TOKENS.saturating_add(serialized_tokens)
}
/// The enqueued `harness::turn` step payload.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TurnStepPayload {
    pub session_id: String,
    pub turn_id: String,
    pub step: u64,
    /// Preview carried from the turn record so the step can stamp the
    /// `iii.tag.message` baggage before any state read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_preview: Option<String>,
    /// Sub-agent depth carried from the turn record (0 = top-level).
    // Lets the step stamp the `iii.tag.kind` baggage (`harness.turn` /
    // `harness.subagent`) before any state read. Defaults to 0 so stale
    // in-flight payloads from before this field existed still classify as
    // top-level turns.
    #[serde(default)]
    pub depth: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TurnStepResult {
    pub session_id: String,
    pub status: TurnStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_step: Option<u64>,
    /// True when a redelivered/stale step was acked and dropped.
    #[serde(default)]
    pub skipped: bool,
}

/// Bounded in-place retry for the enqueue that follows a persisted step
/// advance: `queue::enqueue` can be briefly unregistered while the queue
/// worker replays its registrations against a restarted engine, and failing
/// the turn in that window (or worse, wedging it Running with the step
/// persisted but never enqueued) turns a recoverable restart into a dead
/// session (iii-hq/workers#507).
const ENQUEUE_ATTEMPTS: u32 = 5;
const ENQUEUE_RETRY_BACKOFF_MS: u64 = 500;

/// Enqueue the next durable loop step onto the dedicated `harness-turn` queue.
pub async fn enqueue_step(
    iii: &IIIClient,
    session_id: &str,
    turn_id: &str,
    step: u64,
    message_preview: Option<&str>,
    depth: u32,
) -> Result<(), HarnessError> {
    let mut payload =
        json!({ "session_id": session_id, "turn_id": turn_id, "step": step, "depth": depth });
    if let Some(preview) = message_preview {
        payload["message_preview"] = json!(preview);
    }
    let mut last_error = String::new();
    for attempt in 1..=ENQUEUE_ATTEMPTS {
        match iii
            .call(CallRequest {
                function_id: "harness::turn".to_string(),
                payload: payload.clone(),
                action: Some(CallAction::Enqueue {
                    queue: TURN_QUEUE.to_string(),
                }),
                timeout_ms: None,
            })
            .await
        {
            Ok(_) => return Ok(()),
            Err(e) => {
                last_error = e.to_string();
                if attempt < ENQUEUE_ATTEMPTS {
                    tracing::warn!(
                        session_id = %session_id,
                        turn_id = %turn_id,
                        step,
                        attempt,
                        error = %last_error,
                        "enqueue harness::turn failed; retrying"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(ENQUEUE_RETRY_BACKOFF_MS))
                        .await;
                }
            }
        }
    }
    // The record may already say `Running` at this step: follow up once its
    // window passes, or nothing would ever run it (inflight.rs).
    crate::inflight::suspect_unenqueued(session_id, turn_id, step);
    Err(HarnessError::Dependency(format!(
        "enqueue harness::turn: {last_error}"
    )))
}

fn origin(turn_id: &str) -> Value {
    json!({ "turn_id": turn_id })
}

/// `{ turn_id }` with hook annotations merged in (audit trail — harness.md §
/// Cautions: mutations are silent; annotations record what ran).
/// The `description` the model gave an `agent_call` call (dropped by
/// `plan_calls`): the call's stated purpose, used as reconciliation intent.
pub(crate) fn call_description<'a>(content: &'a [ContentBlock], call_id: &str) -> Option<&'a str> {
    content.iter().find_map(|block| match block {
        // Only the wrapper's field: in native exposure `description` would
        // be one of the target's own parameters.
        ContentBlock::FunctionCall {
            id,
            function_id,
            arguments,
        } if id == call_id && policy::is_agent_call_name(function_id) => {
            arguments.get("description").and_then(Value::as_str)
        }
        _ => None,
    })
}

/// Make `proposed`, the working directory a post_call hook moved the session
/// to (the ide after a `git worktree add`), the record's root. Returns the root
/// it replaced. A failed call, a relative path or an unscoped session never
/// moves.
pub(crate) fn adopt_moved_root(
    record: &mut TurnRecord,
    data: &mut call::ResultData,
    proposed: Option<String>,
) -> Option<String> {
    let root = proposed?;
    let previous = record.options.filesystem_root()?.to_string();
    if data.is_error || !std::path::Path::new(&root).is_absolute() || root == previous {
        return None;
    }
    // A held call's release is stamped with the record's root: its approver
    // would have reviewed the old one.
    let held = record
        .calls
        .values()
        .any(|c| c.state == CallState::Pending && c.held_by.is_some());
    if held {
        data.content.push(ContentBlock::text(format!(
            "The session's working directory did not move to {root}: another call of this \
             turn is awaiting approval. Use absolute paths or `cwd` to work there."
        )));
        return None;
    }
    record.options.set_filesystem_root(&root);
    // The breaker keys on the model's arguments, not the root: a failure under
    // the old root says nothing about the same relative call under the new one.
    record.failed_calls.clear();
    Some(previous)
}

/// Mirror a moved root into the session's metadata with the root it left
/// (`moved_from`), the guard a client compares with the folder it shows
/// before following. The turn record stays the source of truth.
///
/// Boxed here, not at the call: built inside `finish_step`'s frame, its state
/// pushes that debug-build poll frame past a 2 MiB test thread.
pub(crate) fn mirror_moved_root<'a>(
    session: &'a SessionClient,
    record: &'a TurnRecord,
    moved_from: &'a str,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
    boxed(|| mirror_moved_root_inner(session, record, moved_from))
}

async fn mirror_moved_root_inner(session: &SessionClient, record: &TurnRecord, moved_from: &str) {
    let Some(root) = record.options.filesystem_root() else {
        return;
    };
    // shortcut: best-effort read-merge-write on a whole-object store. A failed
    // write, a crash after the call's checkpoint (it is already Done, so
    // nothing retries) or a concurrent client write drops this mirror, and a
    // client that resends its old root then moves the session back; upgrade
    // when session::set-meta has a revision check and the turn record can
    // carry a pending mirror.
    let mirrored = async {
        let mut metadata = session
            .metadata_of(&record.session_id)
            .await?
            .unwrap_or_default();
        metadata.insert(
            crate::types::turn::FS_SCOPE_KEY.into(),
            json!({ "root": root, "moved_from": moved_from }),
        );
        session.set_metadata(&record.session_id, metadata).await
    };
    if let Err(error) = mirrored.await {
        tracing::warn!(
            session_id = %record.session_id,
            %error,
            "could not mirror the moved working directory into session metadata"
        );
    }
}

fn origin_with(turn_id: &str, annotations: &serde_json::Map<String, Value>) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("turn_id".to_string(), json!(turn_id));
    for (k, v) in annotations {
        obj.insert(k.clone(), v.clone());
    }
    Value::Object(obj)
}

/// `origin_with` for the assistant entry of a generate step, also naming the
/// Harness build that ran it (`build`, see build.rs) and fingerprinting the
/// request it sent (`req`): sha256 hex of the compact JSON (object keys sorted)
/// of the system prompt, the tools and the messages exactly as handed to the
/// router, plus the message count (not `thinking_level`, `response_format`,
/// `max_output_tokens` or `provider_options`). Stamped after the hook
/// annotations so a hook cannot overwrite them. Written when the step opens
/// its entry: `session::update-message` never rewrites a stored `origin`, so a
/// step redelivered after a restart keeps the stamp of the attempt that
/// opened it.
fn generate_origin(
    turn_id: &str,
    annotations: &serde_json::Map<String, Value>,
    system_prompt: Option<&str>,
    tools: &[AgentFunction],
    messages: &[Value],
) -> Value {
    let mut origin = origin_with(turn_id, annotations);
    origin["build"] = json!(env!("GIT_SHA"));
    origin["req"] = json!({
        "system_sha": json_sha(&system_prompt),
        "tools_sha": json_sha(&serde_json::to_value(tools).unwrap_or(Value::Null)),
        "messages_sha": json_sha(messages),
        "n": messages.len(),
    });
    origin
}

fn json_sha<T: Serialize + ?Sized>(value: &T) -> String {
    let mut hasher = Sha256::new();
    // Streams the JSON into the hasher (no copy of a multi-MB transcript).
    // Infallible here: only strings and `Value`s, and a hasher never errors.
    let _ = serde_json::to_writer(&mut hasher, value);
    format!("{:x}", hasher.finalize())
}

/// Whether the running step must finalise as cancelled after generation.
///
/// Three independent signals mean "cancel": the loop's own in-memory abort flag
/// (a stop observed between steps), a `durable_abort` that a concurrent
/// `harness::stop` wrote to state during generation while the in-memory copy
/// stayed stale, or a stream that itself ended `Aborted`. The middle term is the
/// fix for the post-generation race: a stop landing after a normal `Done` frame
/// carries neither a stale-true local flag nor an `Aborted` stop_reason, so
/// without re-reading durable state it would leak a step of tool execution.
fn cancel_requested(
    local_abort: bool,
    durable_abort: bool,
    stop_reason: crate::types::event::StopReason,
) -> bool {
    local_abort || durable_abort || stop_reason == crate::types::event::StopReason::Aborted
}

#[async_trait]
trait SkillCorrectionStore {
    async fn append_correction(
        &self,
        session_id: &str,
        entry_id: &str,
        message: &str,
    ) -> Result<(), HarnessError>;

    async fn replace_correction(
        &self,
        session_id: &str,
        entry_id: &str,
        message: &str,
    ) -> Result<(), HarnessError>;
}

#[async_trait]
impl SkillCorrectionStore for SessionClient {
    async fn append_correction(
        &self,
        session_id: &str,
        entry_id: &str,
        message: &str,
    ) -> Result<(), HarnessError> {
        self.append(
            session_id,
            &AgentMessage::user_text(message),
            Some(entry_id),
            None,
            Some(&json!({ "skill_update": true })),
        )
        .await
        .map(|_| ())
    }

    async fn replace_correction(
        &self,
        session_id: &str,
        entry_id: &str,
        message: &str,
    ) -> Result<(), HarnessError> {
        let AgentMessage::User(update) = AgentMessage::user_text(message) else {
            unreachable!("user_text always creates a user message")
        };
        self.update_message(
            session_id,
            entry_id,
            &update.content,
            None,
            None,
            false,
            None,
            Some(&json!({ "skill_update": true })),
            None,
        )
        .await
        .map(|_| ())
    }
}

async fn persist_skill_correction(
    store: &impl SkillCorrectionStore,
    session_id: &str,
    entry_id: &str,
    message: &str,
    ack_slot: &mut Option<crate::types::turn::SkillAck>,
    ack: crate::types::turn::SkillAck,
) -> Result<(), HarnessError> {
    store
        .append_correction(session_id, entry_id, message)
        .await?;
    store
        .replace_correction(session_id, entry_id, message)
        .await?;
    *ack_slot = Some(ack);
    Ok(())
}

async fn sync_skills(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    policy: &CompiledPolicy,
    functions: &[crate::clients::FunctionDescriptor],
) -> Result<(), HarnessError> {
    let Some(context) = record.options.skill_context.as_ref() else {
        return Ok(());
    };
    let catalog = deps.skills().await;
    let view =
        crate::skills::effective_view(&catalog, context.filter.as_deref(), policy, functions);
    if record.skill_ack.is_none()
        && let Some(baseline) = context.baseline.as_deref()
    {
        let generation = match &view {
            crate::skills::EffectiveView::Available(view) => view.generation,
            crate::skills::EffectiveView::Removed { generation } => *generation,
            crate::skills::EffectiveView::Unavailable => catalog.generation,
        };
        record.skill_ack = Some(crate::types::turn::SkillAck {
            generation,
            fingerprint: Some(crate::skills::fingerprint(baseline)),
            ids: crate::skills::listed_ids(baseline),
        });
    }

    match crate::skills::plan_sync(record.skill_ack.as_ref(), record.skills_started, &view) {
        crate::skills::SyncPlan::None => {}
        crate::skills::SyncPlan::Acknowledge(ack) => record.skill_ack = Some(ack),
        crate::skills::SyncPlan::FreezeBaseline { body, ack } => {
            if let Some(context) = record.options.skill_context.as_mut() {
                context.baseline = Some(body);
            }
            record.skill_ack = Some(ack);
        }
        crate::skills::SyncPlan::Append { message, ack } => {
            persist_skill_correction(
                session,
                &record.session_id,
                &ids::skill_update_entry_id(&record.turn_id, record.turn_count),
                &message,
                &mut record.skill_ack,
                ack,
            )
            .await?;
        }
    }
    Ok(())
}

/// Run one durable loop step.
enum PreparedStep {
    Finished(TurnStepResult),
    Generated(Box<GeneratedStep>),
}

struct GeneratedStep {
    payload: TurnStepPayload,
    cfg: std::sync::Arc<crate::config::WorkerConfig>,
    session: SessionClient,
    record: TurnRecord,
    strategy: crate::contract::OutputStrategy,
    outcome: crate::clients::router::ChatOutcome,
    durable_abort: bool,
    guard: crate::locks::LockGuard,
    /// The stored reply of a redelivered step, not a new generation: it was
    /// counted when it generated, or by [`restore_checkpoints`].
    replayed: bool,
}

pub async fn run_step(
    deps: &Deps,
    payload: TurnStepPayload,
) -> Result<TurnStepResult, HarnessError> {
    // Keep each phase future behind a pointer. Inlining either future into
    // this dispatcher would merge their async states back into one large
    // executor stack frame.
    let generated = match boxed(|| generate_step(deps, payload)).await? {
        PreparedStep::Finished(result) => return Ok(result),
        PreparedStep::Generated(generated) => generated,
    };
    boxed(|| finish_step(deps, generated)).await
}

/// A finished turn that promises a reseed, or still owes its completion: a stopped one at
/// its end, or any whose step is redelivered. Only that redelivery can still seed the turn,
/// so a failed store read fails it for the queue to retry; only a prompt gone for good
/// settles the exchange instead.
async fn redeliver_finished(
    deps: &Deps,
    mut record: TurnRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    let reseeded = if !record.continues {
        // Only the completion is left of a settle or a stop that did not finish.
        if record.abort {
            boxed(|| end_stopped_exchange(deps, &mut record))
                .await
                .map(|_| ())
        } else {
            boxed(|| settle_unreseeded(deps, &mut record, timeout_ms)).await
        }
    } else {
        match crate::state::hydrate(&deps.iii, &mut record, timeout_ms).await {
            // The harness died before the message was written that the turn was promised
            // for: that waits in the queue, for the person.
            Ok(()) if !record.queue_next && !waits_for_a_reply(deps, &record.session_id).await => {
                boxed(|| settle_unreseeded(deps, &mut record, timeout_ms)).await
            }
            Ok(()) => boxed(|| reseed_after_finalize_drain(deps, &mut record)).await,
            Err(error) if crate::state::is_lost_prompt_body(&error) => {
                tracing::warn!(session_id = %record.session_id, %error, "could not reload a finished turn to seed the one it promised");
                boxed(|| settle_unreseeded(deps, &mut record, timeout_ms)).await
            }
            Err(error) => Err(error),
        }
    };
    if let Err(error) = reseeded {
        // The queue's retries can run out: the orphan redrive follows up.
        crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
        return Err(error);
    }
    Ok(())
}

/// Whether the transcript ends on something a turn can reply to, not on the agent's own
/// reply. An unreadable or empty one counts as yes: the turn looks for itself.
async fn waits_for_a_reply(deps: &Deps, session_id: &str) -> bool {
    let session = deps.session().await;
    let Ok(entries) = session.messages_without_images(session_id).await else {
        return true;
    };
    let mut messages = entries.iter().rev().filter_map(|e| e.message.as_ref());
    let last = messages.find(|message| !matches!(message, AgentMessage::Custom(_)));
    !matches!(last, Some(AgentMessage::Assistant(_)))
}

async fn generate_step(
    deps: &Deps,
    mut payload: TurnStepPayload,
) -> Result<PreparedStep, HarnessError> {
    // Serialize against off-queue resolves/sweeps on the same session.
    let _guard = deps.locks.guard(&payload.session_id).await;
    let cfg = deps.cfg().await;
    let session = deps.session().await;

    // Unhydrated until the step generates: a stale, finished or stopped step
    // needs no prompt text, so a lost prompt body cannot keep it from ending.
    let mut record = match crate::state::get_turn_unhydrated(
        &deps.iii,
        &payload.session_id,
        cfg.session_timeout_ms,
    )
    .await?
    {
        Some(r) => r,
        // The turn record is the authoritative recovery snapshot. A
        // transcript alone cannot recover budgets, parent linkage, output
        // contracts, or dispatch policy safely, so an absent record stays
        // a stale delivery and is acknowledged without fabricating state.
        None => return Ok(PreparedStep::Finished(skipped(&payload.session_id))),
    };

    // Enqueued only after its advancing write was acked: ahead means the state worker lost it.
    if payload.turn_id == record.turn_id && payload.step > record.step {
        payload.step = record.step;
    }
    // Stale guards: a wrong turn or an older step is acked and dropped.
    if !turn_step_matches(&record.turn_id, record.step, &payload.turn_id, payload.step) {
        return Ok(PreparedStep::Finished(skipped(&payload.session_id)));
    }
    if record.status.is_terminal() {
        // The process died between the finalize write and its reseed: only
        // this redelivery can still seed the turn that write promised, so a
        // failed store read fails it for the queue to retry. Only a prompt
        // that is gone for good settles the exchange instead.
        if record.continues || record.owes_completion {
            // Boxed out of line: inline, these finalize paths grow this frame past a default
            // thread stack in debug builds.
            boxed(|| redeliver_finished(deps, record, cfg.session_timeout_ms)).await?;
        }
        return Ok(PreparedStep::Finished(skipped(&payload.session_id)));
    }

    // Cooperative cancellation observed between steps.
    if record.abort
        || crate::functions::delete_session_tree::guard_owner(deps, &record.session_id)
            .await?
            .is_some()
    {
        return finalize_cancelled(deps, &session, &mut record, "cancelled")
            .await
            .map(PreparedStep::Finished);
    }
    crate::state::hydrate(&deps.iii, &mut record, cfg.session_timeout_ms).await?;

    // A redelivered step whose reply already dispatched a call that never
    // returned finishes with that reply instead of regenerating: a new
    // generation names its calls anew, so the `Dispatched` checkpoint would
    // never match and the target would run again, and the step would be billed
    // twice. The call closes with `interrupted_result` (at most once).
    if let Some(message) = dispatched_reply(&session, &mut record, payload.step).await? {
        return Ok(
            boxed(|| replay_step(deps, payload, cfg, session, record, message, _guard)).await,
        );
    }

    // Deliver messages queued while the previous step streamed: append them in
    // arrival order before the context load, so this generation sees them all
    // at once (harness.md § Concurrency & steering).
    let mut drained = Vec::new();
    let rows = boxed(|| readable_queue(deps, &record.session_id)).await?;
    // The step at the cap answers nothing: the end of the turn takes them, for a turn of
    // their own.
    let rows = if record.turn_count >= record.options.max_turns {
        Vec::new()
    } else {
        boxed(|| rows_for_step(&session, &record, payload.step, rows)).await?
    };
    let drain = boxed(|| {
        drain_these(
            deps,
            &session,
            &record.session_id,
            &record.turn_id,
            None,
            rows,
            &mut drained,
        )
    })
    .await;
    // Stored now, even when the drain failed part-way: a step that fails next
    // is finalized from the stored record. A re-drain may append one of these
    // rows again (its delete failed); the append and the notes are idempotent.
    let noted = note_delivered(&mut record, &drained);
    // First, or a write that fails leaves them without a mark: they are out of the queue.
    crate::steered::read_by_turn(deps, &record, &drained).await;
    if noted {
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
    }
    drain?;
    // A user message this step reads is this step's to answer: the kept
    // reply is no longer the turn's answer.
    if record.kept_reply.is_some() && has_user_after_watermark(&session, &record).await? {
        record.kept_reply = None;
    }

    // First-step bookkeeping: mark working + emit turn-started + pre_turn hook.
    // The reason is the live phase detail UIs render while the shimmer shows;
    // it advances to "waiting for <model>" right before the generation RPC.
    let _ = session
        .set_status(&record.session_id, "working", Some("preparing context"))
        .await;
    if payload.step == 0 && record.turn_count == 0 {
        // The Claude Code account, resolved once and frozen on the turn
        // (chat-projects D139): its first step is where every way a turn
        // starts (a send, a reseed, an observer's notification, `harness::retry`) meets.
        let given = crate::accounts_facade::conversations::giving(&deps.iii);
        let mut resolution =
            boxed(|| crate::accounts::resolve_turn(deps, &session, &mut record)).await?;
        if matches!(
            resolution,
            crate::accounts::TurnResolution::Changed | crate::accounts::TurnResolution::Unknown
        ) {
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
        }
        if let Some(gone) = crate::accounts::leave_removed(&given, &mut record, &resolution) {
            resolution = gone;
        }
        if let crate::accounts::TurnResolution::Unavailable(detail) = &resolution
            && transient_resume_allowed(
                true,
                record.transient_resumes,
                record.options.max_transient_resumes,
                record.turn_count,
                record.options.max_turns,
            )
        {
            return boxed(|| retry_account_resolution(deps, &session, &mut record, detail))
                .await
                .map(PreparedStep::Finished);
        }
        let try_account = boxed(|| crate::limit_wait::try_account(deps, &record)).await?;
        deps.events
            .emit_started(
                &record.session_id,
                &record.turn_id,
                record.parent.as_ref(),
                record.display_parent_session_id.as_deref(),
                record.message_preview.as_deref(),
                None,
                record.depth,
                record.account.as_ref(),
            )
            .await;
        match &resolution {
            crate::accounts::TurnResolution::Unknown => {
                let id = record
                    .account
                    .as_ref()
                    .map(|account| account.id.clone())
                    .unwrap_or_default();
                return Box::pin(finalize_failed(
                    deps,
                    &session,
                    &mut record,
                    &crate::accounts::unknown_account_message(&id),
                    UNKNOWN_ACCOUNT_FAILURE,
                ))
                .await
                .map(PreparedStep::Finished);
            }
            // The resumes ran out: a retryable failure `harness::retry` can rerun.
            crate::accounts::TurnResolution::Unavailable(detail) => {
                return Box::pin(finalize_failed(
                    deps,
                    &session,
                    &mut record,
                    crate::accounts::ACCOUNTS_UNAVAILABLE_MESSAGE,
                    FailureInfo {
                        detail: Some(detail),
                        ..ACCOUNTS_UNAVAILABLE_FAILURE
                    },
                ))
                .await
                .map(PreparedStep::Finished);
            }
            _ => {}
        }
        let refused = match try_account {
            crate::limit_wait::TryAccount::Same => None,
            crate::limit_wait::TryAccount::Gone => Some((
                crate::accounts::ACCOUNTS_UNAVAILABLE_MESSAGE,
                FailureInfo {
                    detail: Some(crate::limit_wait::GONE),
                    ..ACCOUNTS_UNAVAILABLE_FAILURE
                },
            )),
            crate::limit_wait::TryAccount::Another => {
                Some((ACCOUNT_CHANGED_MESSAGE, ACCOUNT_CHANGED_FAILURE))
            }
        };
        let known_limit = match &refused {
            None => boxed(|| known_limit(deps, &record)).await,
            Some(_) => None,
        };
        let at_limit = known_limit.as_ref().map(|limit| {
            let failure = FailureInfo {
                code: crate::accounts::USAGE_LIMIT_CODE,
                phase: "pre_turn",
                retryable: false,
                kind: Some(ErrorKind::RateLimited),
                detail: None,
                provider: None,
                model: None,
                limit: Some(limit),
            };
            (crate::accounts::KNOWN_LIMIT_MESSAGE, failure)
        });
        if let Some((message, failure)) = refused.or(at_limit) {
            return finalize_failed(deps, &session, &mut record, message, failure)
                .await
                .map(PreparedStep::Finished);
        }
        let (session_id, account) = (&record.session_id, record.account.as_ref());
        boxed(|| crate::limit_wait::tell_moved(deps, session_id, account, &record.turn_id)).await;
        if let Err(reason) = boxed(|| deps.hooks.run_pre_turn(deps, &record, payload.step)).await {
            return finalize_failed(
                deps,
                &session,
                &mut record,
                &format!("pre_turn hook denied: {reason}"),
                FailureInfo {
                    code: "harness.pre_turn_denied",
                    phase: "pre_turn",
                    retryable: false,
                    kind: None,
                    detail: None,
                    provider: None,
                    model: None,
                    limit: None,
                },
            )
            .await
            .map(PreparedStep::Finished);
        }
    }

    // Autocompact (chat-projects phase 3), resolved once per turn next to
    // its account and kept on the record: the budget every assembly of the
    // turn sends and the threshold its snapshots mark. A record from before
    // 1.13 resolves at its next step.
    if record.autocompact.is_none() {
        record.autocompact =
            Some(boxed(|| crate::autocompact::for_turn(deps, &session, &record)).await);
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
    }

    // max_turns guard: cap runaway loops with a synthetic notice.
    if record.turn_count >= record.options.max_turns {
        // At the cap too, a reply whose calls already ran replays: a replay is no new generation.
        let entries = session.messages(&record.session_id, false).await?;
        if crate::window::dispatched(
            &entries,
            &ids::assistant_entry_id(&record.turn_id, payload.step),
        ) && let Some(message) = restore_checkpoints(&mut record, &entries)
        {
            return Ok(
                boxed(|| replay_step(deps, payload, cfg, session, record, message, _guard)).await,
            );
        }
        let notice = format!(
            "max_turns ({}) reached; ending the turn.",
            record.options.max_turns
        );
        let _ = session
            .append_custom(
                &record.session_id,
                "notice",
                json!({ "reason": "max_turns", "message": notice }),
                &format!("e_{}_max_turns", record.turn_id),
                Some(&origin(&record.turn_id)),
            )
            .await;
        // A reply kept from the last step is the answer the turn reached.
        let text = json!(record.kept_reply.take().unwrap_or(notice));
        // Readable from the lean `harness::status`: `completed` with no error
        // and an unmet goal looked exactly like success to a live
        // orchestrator polling its children (MOT-4718).
        record.stop_reason = Some("max_turns".to_string());
        // The cap ends the turn but must not BYPASS the post-turn gate: with
        // no steps left to correct anything, a validator that rejects this
        // residue FAILS the turn — a runaway must never complete as if
        // validated (live-caught by the validation_chain e2e: a turn that
        // burned its steps mid-loop finalized "completed" with the goal
        // unmet).
        return (match boxed(|| deps.hooks.run_post_turn(deps, &record, record.step, &text)).await {
            Ok(()) => finalize_completed(deps, &session, &mut record, Some(text)).await,
            Err(deny) => {
                record.result = Some(text);
                finalize_failed(
                    deps,
                    &session,
                    &mut record,
                    &format!(
                        "max_turns reached with the post-turn gate unsatisfied: {}",
                        deny.reason
                    ),
                    FailureInfo {
                        code: "harness.output_contract_invalid",
                        phase: "output_validation",
                        retryable: false,
                        kind: None,
                        detail: None,
                        provider: None,
                        model: None,
                        limit: None,
                    },
                )
                .await
            }
        })
        .map(PreparedStep::Finished);
    }

    let functions = deps.functions().await;
    let policy = CompiledPolicy::from(record.options.functions.as_ref());
    boxed(|| sync_skills(deps, &session, &mut record, &policy, &functions.functions)).await?;

    // Only Memory's pre_generate hook reads recall provenance: a step that does
    // not call it reads no ledger.
    let pre_generate = deps.hooks.bindings(crate::hooks::HookPoint::PreGenerate);
    let calls_memory = crate::hooks::pre_generate_calls_memory(&pre_generate, &record.session_id);
    // Load the active path (custom entries carry the compaction record):
    // from the latest compaction record when the step needs nothing before
    // it (crate::context_path). Memory's recall reads history of any age.
    let context = if calls_memory {
        crate::context_path::ContextPath {
            entries: session.messages(&record.session_id, true).await?,
            partial: false,
        }
    } else {
        let own_reply = ids::assistant_entry_id(&record.turn_id, payload.step);
        let first_notice = ids::notice_entry_id(&record.turn_id, payload.step, 0);
        crate::context_path::read(
            &session,
            &record.session_id,
            &crate::context_path::StepView {
                prev_watermark: record.watermark_entry_id.as_deref(),
                own_entries: &[own_reply.as_str(), first_notice.as_str()],
            },
        )
        .await?
    };
    let partial_path = context.partial;
    let entries = context.entries;
    // A reply whose calls already ran replays: regenerating would orphan their logged results.
    if crate::window::dispatched(
        &entries,
        &ids::assistant_entry_id(&record.turn_id, payload.step),
    ) && let Some(message) = restore_checkpoints(&mut record, &entries)
    {
        return Ok(
            boxed(|| replay_step(deps, payload, cfg, session, record, message, _guard)).await,
        );
    }
    if answered_before_the_last_message(
        &entries,
        &ids::assistant_entry_id(&record.turn_id, payload.step),
    ) {
        return boxed(|| advance(deps, &mut record))
            .await
            .map(PreparedStep::Finished);
    }
    record.recall_context = if calls_memory {
        boxed(|| crate::hooks::recall::resolve(deps, &record, &entries)).await
    } else {
        None
    };
    record.recall_sent |= record.recall_context.is_some();
    // The previous step's watermark marks which entries arrived while that
    // step was generating (the window moves them past the reply they
    // interrupted — see crate::window::build). The new watermark is
    // assigned only AFTER the generate is consumed: the pre-generate put_turn
    // must persist the OLD one, or a redelivered step loses the rotation
    // window and re-issues the prefill-rejected trailing-assistant shape on
    // every retry.
    let prev_watermark = record.watermark_entry_id.clone();
    let watermark = entries.last().map(|e| e.entry_id.clone());
    // The model-facing window from the compaction anchor (crate::window::build).
    // Step notices are deduplicated against it, so one a compaction summarized
    // away is told again.
    // ponytail: judged before this step's own compaction; a notice it summarizes away is re-told next step
    let anchor = compaction_anchor(&record.session_id, &entries);
    let mut window = crate::window::build(
        &record.session_id,
        &entries,
        anchor.window_start,
        &anchor.files,
        prev_watermark.as_deref(),
        Some(&ids::assistant_entry_id(&record.turn_id, payload.step)),
    );
    if crate::window::strips_thinking_at_compaction(&record.options.model) {
        crate::window::strip_thinking_logged_before(&mut window, &entries[..anchor.record_index]);
    }

    // Build every deterministic model-facing input before context assembly.
    // Everything the model is shown is append-only: the system prompt is the
    // provider's first input item, and an edit there (or to any earlier
    // message) invalidates the prompt-cache prefix and — on models that bind
    // thinking to the prefix — every thinking block after it. So step notices
    // are persisted as `model_notice` entries where they were sent and
    // replayed there on every later step (crate::window).
    let current_generation = functions.generation;
    // The runtime context (session id, working directory, response language,
    // composer args, dispatch policy) is frozen into the system prompt at the
    // session's first step; a later change reaches the model as a notice. The
    // seeded `<preloaded_functions>` block sits before it, in a cache section
    // of its own (chat-ux W3.7), except in a session whose frozen context
    // already closes with it (written before 1.15), which keeps it there.
    let frozen_aid = crate::window::frozen_runtime_context(&entries);
    let seeded = record.options.seeded_contracts.clone();
    let seeded_in_aid = seeded_rides_in_aid(frozen_aid.as_deref(), seeded.as_deref());
    let seeded_section = seeded
        .as_deref()
        .filter(|_| !seeded_in_aid)
        .map(str::to_string);
    let current_aid = runtime_context_aid(
        &record.session_id,
        record.options.filesystem_root(),
        deps.filesystem_boundary("shell::exec", Some(&record.options))
            .await,
        record.options.response_language.as_ref(),
        record.options.composer_args.as_deref(),
        record.options.functions.as_ref(),
        cfg.co_author.then_some(record.options.model.as_str()),
        seeded.as_deref().filter(|_| seeded_in_aid),
    );
    let (runtime_aid, runtime_changed) = match frozen_aid {
        Some(frozen) => {
            let notice = runtime_change_notice(
                &frozen,
                &current_aid,
                crate::window::latest_notice_text(&entries, &window, RUNTIME_CONTEXT_NOTICE_KIND),
            );
            (frozen, notice)
        }
        None => {
            session
                .append_custom(
                    &record.session_id,
                    crate::window::RUNTIME_CONTEXT,
                    json!({ "aid": current_aid }),
                    &ids::runtime_context_entry_id(&record.turn_id, payload.step),
                    Some(&origin(&record.turn_id)),
                )
                .await?;
            (current_aid, None)
        }
    };
    // Static hook injections join before assembly, so the budget, the
    // compaction gate and the request count the same prompt (MOT-5569). The
    // pre_generate chain never calls an observer with a static contribution;
    // the injections are the ones whose `sessions` globs and filters select
    // this turn. They join the stable prefix, ahead of the per-session aid.
    let static_injections = deps
        .hooks
        .static_injections(&deps.hooks.static_injection_input(&record, payload.step));
    let (stable_prompt, assembly_system_prompt) = with_runtime_context(
        record.options.system_prompt.clone(),
        &record,
        &static_injections,
        seeded_section.as_deref(),
        &runtime_aid,
    );
    // Registry-change notice: if a function this session may call changed or
    // left since it last acknowledged them, tell the model its cached
    // contracts may be stale. First sighting stamps silently, and so does a
    // function that only joined (no contract the session holds changed; the
    // session's own function registering as its first step stamps hit that).
    // ponytail: a broad policy (`*`) still hears every change to any function;
    // judging only the contracts the session fetched (function_contract_ledger) is the upgrade.
    let current_surface = functions.permitted_digests(&policy);
    let registry_changed = registry_notice(
        record.functions_acknowledged.as_deref(),
        &current_surface,
        &policy,
        &functions,
    );
    // The snapshot can lag a fresh stack and miss internal ids, so an id it
    // does not list is no proof of removal: ask `engine::functions::info`
    // through agents::preload_contracts, the fallback the freeze used
    // (MOT-4868, MOT-4929).
    let unlisted = unlisted_preloaded(
        record.options.preloaded_contracts.as_ref(),
        &functions,
        &policy,
    );
    // A failed lookup proves nothing either: those ids stay unjudged.
    let (_, _, mut live, failed) =
        boxed(|| crate::agents::lookup_contracts(deps, &unlisted, &policy)).await;
    live.retain(|id, _| !failed.contains(id));
    // Preloaded contracts that drifted from the live registry: named per id
    // (the frozen block is never rewritten). The same drift is told once
    // while that notice is still in the window.
    let preloaded_stale = preloaded_stale_notice(
        record.options.preloaded_contracts.as_ref(),
        &functions,
        &policy,
        &live,
    )
    .filter(|text| {
        crate::window::latest_notice_text(&entries, &window, PRELOADED_STALE_NOTICE_KIND)
            != Some(text.as_str())
    });
    // The read ledger (chat-ux W2.2): a turn's first step checks the files
    // the session read; a change found then, or before an edit, is told here.
    let file_changed =
        boxed(|| crate::file_ledger::step_notice(deps, &session, &record, payload.step)).await;
    // A send with `options.parallel` (chat-ux W3.5): the first step asks for
    // one sub-agent per part, when this session may start them.
    let parallel_request = parallel_request_notice(
        &record,
        payload.step,
        deps.cfg().await.max_depth,
        &policy,
        &entries,
    );
    // A side chat of another harness's conversation: the conversation as it
    // is now. A step that cannot read it must not answer from memory.
    let consult = boxed(|| crate::side_chat::consult::of_turn(deps, &record)).await?;
    let (source_outline, source_added) = match &consult {
        Some(consult) => {
            let source = boxed(|| crate::side_chat::consult::read(deps, consult)).await?;
            crate::side_chat::consult::notices(&source, &entries, &window)
        }
        None => (None, None),
    };
    // A side chat spoken aloud, and one asked for its conclusions.
    let voice_notice = crate::side_chat::voice::notice(&record, &entries, &window);
    let voice_cut = crate::side_chat::voice::cut_notice(&record, payload.step, &entries);
    let summary_notice = crate::side_chat::summary::notice(&record, payload.step, &entries);
    // A compaction that summarized the todo call away: tell the open list once.
    // A path read from the compaction record may hold the todo result
    // before it: the list is read, and the log checked only when it would
    // be told back.
    let todo_in_slice = crate::window::log_holds_successful_result(&entries, crate::todo::TODO_ID);
    let todo_notice = if todo_notice_wanted(&anchor, &entries, &window)
        || (partial_path && todo_notice_open(&anchor, &entries, &window))
    {
        match boxed(|| {
            crate::todo::get(&deps.iii, &record.session_id, cfg.session_timeout_ms)
        })
        .await
        {
            Ok(list) => match list.as_ref().and_then(crate::todo::notice_text) {
                Some(text) if !todo_in_slice => session
                    .path_holds_successful_result(
                        &record.session_id,
                        crate::todo::TODO_ID,
                        entries.last().map(|e| e.entry_id.as_str()),
                    )
                    .await
                    .unwrap_or_else(|e| {
                        tracing::warn!(session_id = %record.session_id, error = %e, "todo result lookup failed; no list notice this step");
                        false
                    })
                    .then_some(text),
                text => text,
            },
            Err(e) => {
                tracing::warn!(session_id = %record.session_id, error = %e, "todo list read failed; no list notice this step");
                None
            }
        }
    } else {
        None
    };
    let step_notices: Vec<(&'static str, Value)> = [
        (REGISTRY_CHANGED_NOTICE_KIND, registry_changed),
        (PRELOADED_STALE_NOTICE_KIND, preloaded_stale),
        (RUNTIME_CONTEXT_NOTICE_KIND, runtime_changed),
        (crate::file_ledger::FILE_CHANGED, file_changed.clone()),
        (PARALLEL_REQUEST_NOTICE_KIND, parallel_request),
        (
            crate::side_chat::consult::source::OUTLINE_KIND,
            source_outline,
        ),
        (crate::side_chat::consult::source::ADDED_KIND, source_added),
        (crate::side_chat::voice::VOICE_NOTICE_KIND, voice_notice),
        (crate::side_chat::voice::VOICE_CUT_NOTICE_KIND, voice_cut),
        (
            crate::side_chat::summary::SUMMARY_NOTICE_KIND,
            summary_notice,
        ),
        (crate::todo::NOTICE_KIND, todo_notice),
    ]
    .into_iter()
    .filter_map(|(kind, notice)| Some((kind, notice_message(notice?))))
    .collect();
    let notice_prefix = ids::notice_entry_prefix(&record.turn_id, payload.step);
    record.functions_acknowledged = Some(current_surface);

    // Resolve the output-contract strategy and build the invocation surface:
    // the exposure-mode tools plus the synthetic submit_result schema when the
    // contract uses the fallback.
    let strategy = crate::contract::OutputStrategy::resolve(deps, &record).await;
    let expose = record
        .options
        .functions
        .as_ref()
        .map(|f| f.expose)
        .unwrap_or(ExposeMode::AgentCall);
    // Stored by the pre-generate turn write below, so a replayed reply resolves the same.
    let (mut decision_tools, native_names) = concrete_allowed_tools(
        &policy,
        &functions.functions,
        &record.dispatch_only_functions,
        expose,
    );
    record.native_names = native_names;
    // `harness::set-description` and `harness::todo` are offered in every
    // exposure mode, with their own descriptions, in place of any registry
    // copy: set-description while the policy allows it and the Chat setting
    // `descriptions.agent_writes` is on (chat-projects §1.2.3), the todo tool
    // to every turn that may call something and does not deny it.
    let set_description = description_tool(&policy, cfg.descriptions.agent_writes);
    let todo = todo_tool(&policy);
    decision_tools.retain(|tool| {
        tool.name != crate::description::SET_DESCRIPTION_ID && tool.name != crate::todo::TODO_ID
    });
    if let (Some(tool), ExposeMode::Native) = (&set_description, expose) {
        decision_tools.push(tool.clone());
        decision_tools.sort_by(|a, b| a.name.cmp(&b.name));
    }
    if expose == ExposeMode::Native && decision_tools.is_empty() {
        tracing::warn!(
            session_id = %record.session_id,
            "native exposure matched no registry functions; only harness-owned tools are offered this turn"
        );
    }
    if let (Some(tool), ExposeMode::Native) = (&todo, expose) {
        decision_tools.push(tool.clone());
        decision_tools.sort_by(|a, b| a.name.cmp(&b.name));
    }
    let mut tools = provider_tools(
        expose,
        &decision_tools,
        record.options.response_language.as_ref(),
    );
    if let (Some(tool), ExposeMode::AgentCall) = (set_description, expose) {
        tools.push(tool);
    }
    if let (Some(tool), ExposeMode::AgentCall) = (todo, expose) {
        tools.push(tool);
    }
    // Under any policy: they read the one conversation this side chat is of.
    if consult.is_some() {
        tools.extend(crate::side_chat::consult::source::tools());
    }
    if let Some(submit) = strategy.submit_result_tool() {
        tools.push(submit);
    }
    let response_format = strategy.response_format();
    let provider_options = record
        .options
        .provider_options
        .as_ref()
        .and_then(|options| serde_json::to_value(options).ok());
    let request_overhead_tokens =
        estimate_request_overhead_tokens(response_format.as_ref(), provider_options.as_ref());

    // Assemble the model-ready context (+ compaction persistence). An
    // impossible fit is a terminal turn outcome, not an unexpected step error.
    //
    // Post-assembly, pre_generate hooks and orphan repair may GROW the
    // request, while assembly fits to the exact usable ceiling — so on a
    // full context even a tiny hook append overflows the final check
    // (observed live: a ~20-token guidance injection over a 220k-usable
    // request killed a 13-step turn). Two defenses, composable: when
    // dynamic pre-generate hooks are bound, reserve the hook text the
    // previous step measured up front; and if the final count still
    // overflows, re-assemble ONCE with the measured deficit folded into the
    // overhead so assembly makes room — failing the turn only when even that
    // is not enough.
    let mut extra_overhead_tokens = pre_generate_allowance(
        pre_generate
            .iter()
            .any(|binding| binding.inject_prompt.is_none()),
        record.pre_generate_hook_tokens,
    );
    let mut reassembled = false;
    let mut inline_emitted = false;
    let (
        gen_system_prompt,
        gen_annotations,
        gen_messages,
        new_notices,
        generation_input_tokens,
        generation_max_output_tokens,
        assembly_pruned,
        source_hints,
    ) = loop {
        let assembled = match boxed(|| {
            assemble_context(
                deps,
                &session,
                &record,
                &anchor,
                &window,
                payload.step,
                ContextAssemblyInputs {
                    entries: &entries,
                    system_prompt: assembly_system_prompt.clone(),
                    tools: &tools,
                    response_format: response_format.as_ref(),
                    request_overhead_tokens: request_overhead_tokens
                        .saturating_add(extra_overhead_tokens),
                },
            )
        })
        .await
        {
            Ok(assembled) => {
                boxed(|| {
                    after_assembly(deps, &session, &mut record, &assembled, &mut inline_emitted)
                })
                .await;
                assembled
            }
            Err(HarnessError::ContextOverflow(reason)) => {
                let failure = overflow_failure(deps, &record).await;
                return finalize_failed(deps, &session, &mut record, &reason, failure)
                    .await
                    .map(PreparedStep::Finished);
            }
            Err(error) => return Err(error),
        };

        // pre_generate hooks: extend the system prompt / append bounded messages,
        // or veto. Annotations ride the assistant entry's origin (audit trail).
        // The hook futures are boxed out of line here and below: inline, they
        // grow this frame past a default thread stack in debug builds.
        let for_hooks = crate::sender_note::without(&assembled.messages, &entries);
        let (gen_system_prompt, appended, append_sources, gen_annotations) = match boxed(|| {
            deps.hooks.run_pre_generate(
                deps,
                &record,
                payload.step,
                assembled.system_prompt.clone(),
                &for_hooks,
                current_generation,
                &decision_tools,
                &entries,
            )
        })
        .await
        {
            crate::hooks::runner::PreGenerateOutcome::Continue {
                system_prompt,
                append_messages,
                append_sources,
                annotations,
            } => (system_prompt, append_messages, append_sources, annotations),
            crate::hooks::runner::PreGenerateOutcome::Deny(reason) => {
                return finalize_failed(
                    deps,
                    &session,
                    &mut record,
                    &format!("pre_generate hook denied: {reason}"),
                    FailureInfo {
                        code: "harness.pre_generate_denied",
                        phase: "pre_generate",
                        retryable: false,
                        kind: None,
                        detail: None,
                        provider: None,
                        model: None,
                        limit: None,
                    },
                )
                .await
                .map(PreparedStep::Finished);
            }
        };
        // The notices land after the hooks ran (they must not read them as
        // the newest user message) and before their appends (hook messages
        // stay last, closest to the decision point).
        // Hook appends are sent exactly as every later step replays them.
        use crate::clients::router::generation_capture as witness;
        let mut source_hints = assembled.source_hints.clone();
        let new_notices = if witness::capture_mode() != witness::CaptureMode::SyntheticIsolation {
            crate::window::unsent_notices(
                &entries,
                &ids::assistant_entry_id(&record.turn_id, payload.step),
                &notice_prefix,
                step_notices.iter().cloned().chain(
                    appended
                        .iter()
                        .filter_map(crate::window::replayed)
                        .map(|m| (HOOK_NOTICE_KIND, m)),
                ),
            )
        } else {
            // Capture mode: one notice at a time, so each fresh Memory append
            // is bound to the message slot and notice entry it lands in.
            let persisted = entries
                .iter()
                .filter(|e| e.entry_id.starts_with(&notice_prefix))
                .count();
            let candidates = step_notices
                .iter()
                .cloned()
                .map(|(kind, m)| (kind, m, None))
                .chain(appended.iter().enumerate().filter_map(|(ordinal, m)| {
                    Some((
                        HOOK_NOTICE_KIND,
                        crate::window::replayed(m)?,
                        append_sources.get(ordinal).cloned().flatten(),
                    ))
                }));
            let mut new_notices = Vec::new();
            let mut fresh_sources = Vec::new();
            for (kind, message, source) in candidates {
                if crate::window::unsent_notices(
                    &entries,
                    &ids::assistant_entry_id(&record.turn_id, payload.step),
                    &notice_prefix,
                    std::iter::once((kind, message.clone())),
                )
                .is_empty()
                {
                    continue;
                }
                if let Some(source) = source
                    && let Some(digest) =
                        witness::message_digest(&message).filter(|_| fresh_sources.len() < 2048)
                {
                    fresh_sources.push(witness::SourceSlot {
                        message_index: assembled.messages.len() + new_notices.len(),
                        entry_id: ids::notice_entry_id(
                            &record.turn_id,
                            payload.step,
                            persisted + new_notices.len(),
                        ),
                        message_sha256: digest,
                        observer_id: source.observer_id,
                        append_ordinal: source.append_ordinal,
                        source: "fresh_memory".into(),
                    });
                }
                new_notices.push((kind, message));
            }
            if source_hints.slots.len().saturating_add(fresh_sources.len()) <= 2048 {
                source_hints.slots.extend(fresh_sources);
            } else {
                source_hints.complete = false;
            }
            new_notices
        };
        let hook_appended = !new_notices.is_empty();
        let mut gen_messages = assembled.messages.clone();
        gen_messages.extend(new_notices.iter().map(|(_, m)| m.clone()));

        // Post-assembly invariant guard: providers reject a context where an
        // assistant function_call has no function_result, or a function_result
        // has no earlier call. Compaction can cut a pair (result summarized
        // away, call kept) even when the TRANSCRIPT is fully paired — patch the
        // assembled copy only.
        let patched = patch_orphaned_calls(&mut gen_messages);
        if patched > 0 {
            source_hints.slots.clear();
            source_hints.complete = false;
            tracing::warn!(
                session_id = %record.session_id,
                turn_id = %record.turn_id,
                patched,
                "assembled context held unpaired function calls or results; dropped results with no earlier call and injected synthetic results for calls without one (compaction cut a pair, a call was interrupted before its result was recorded, or a reply was regenerated over calls that ran)"
            );
        }

        // Never hand the provider an empty messages array (Anthropic 400:
        // "messages: at least one message is required"). Assembly's own guards
        // make this unreachable in practice; if it still happens (e.g. a
        // transcript with no user message at all), fail the turn with a clear
        // harness error instead of emitting a cryptic provider error.
        if gen_messages.is_empty() {
            return finalize_failed(
                deps,
                &session,
                &mut record,
                "assembled context is empty; refusing to call the provider with no messages",
                FailureInfo {
                    code: "harness.empty_context",
                    phase: "context_assembly",
                    retryable: false,
                    kind: None,
                    detail: None,
                    provider: None,
                    model: None,
                    limit: None,
                },
            )
            .await
            .map(PreparedStep::Finished);
        }

        // Hooks and orphan repair can change the assembled request. When nothing
        // did — no appended messages, no orphan patches, prompt unchanged — the
        // request IS the assemble output, whose `token_count` already covers
        // messages + prompt + tools + the request overhead, so the second
        // full-payload count-tokens round trip is pure repetition. Re-count only
        // when the request actually diverged. (The re-count compares against the
        // BASE overhead: the extra reservation exists only to make assembly
        // leave room; it is not part of the real request.)
        let request_unchanged = final_request_unchanged(
            hook_appended,
            patched,
            &gen_system_prompt,
            &assembled.system_prompt,
        );
        let final_request_tokens = if request_unchanged {
            // `assembled.token_count` was fit against the inflated overhead
            // (base + reservation); the reservation went unused on an
            // unchanged request, so it is not part of the real total.
            assembled.token_count.saturating_sub(extra_overhead_tokens)
        } else {
            let final_count = deps
                .context()
                .await
                .count_tokens(crate::clients::context::CountTokensParams {
                    messages: gen_messages.clone(),
                    model_id: record.options.model.clone(),
                    provider: record.options.provider.clone(),
                    system_prompt: gen_system_prompt.clone(),
                    tools: tools.clone(),
                })
                .await
                .map_err(HarnessError::Dependency)?;
            final_count.tokens.saturating_add(request_overhead_tokens)
        };
        let growth = post_assembly_growth(
            final_request_tokens,
            assembled.token_count,
            extra_overhead_tokens,
        );
        if final_request_tokens <= assembled.usable {
            // Only a prompt-only change measures the hook text alone: notices,
            // hook appends and orphan patches are in the next step's window,
            // where assembly already counts them.
            if !hook_appended && patched == 0 {
                record.pre_generate_hook_tokens = Some(growth);
            }
            let max_output_tokens = record
                .options
                .max_output_tokens
                .unwrap_or(assembled.effective_max_output_tokens)
                .min(assembled.effective_max_output_tokens);
            let snapshot = build_context_snapshot(
                &record,
                payload.step,
                &assembled,
                final_request_tokens,
                request_overhead_tokens,
                growth,
            );
            record.context_snapshot = Some(snapshot);
            break (
                gen_system_prompt,
                gen_annotations,
                gen_messages,
                new_notices,
                final_request_tokens,
                max_output_tokens,
                assembled.pruned,
                source_hints,
            );
        }
        if reassembled {
            let reason = format!(
                "final model request exceeds the assembled usable budget: {final_request_tokens} tokens > {} usable (persists after re-assembly with reserved headroom)",
                assembled.usable
            );
            let failure = overflow_failure(deps, &record).await;
            return finalize_failed(deps, &session, &mut record, &reason, failure)
                .await
                .map(PreparedStep::Finished);
        }
        // One-shot recovery: fold the measured post-assembly additions (plus
        // margin for hook variance on the retry — hooks re-run against the
        // smaller context) into the reservation and re-assemble. The
        // compaction bookkeeping entry id is per (turn, step), so a
        // re-assembled compaction dedupes instead of double-writing.
        reassembled = true;
        let deficit = reassembly_deficit(final_request_tokens, assembled.token_count);
        extra_overhead_tokens = extra_overhead_tokens
            .saturating_add(deficit)
            .saturating_add(REASSEMBLY_HEADROOM_MARGIN_TOKENS);
        tracing::warn!(
            session_id = %record.session_id,
            turn_id = %record.turn_id,
            deficit,
            extra_overhead_tokens,
            "post-assembly additions exceeded the usable budget; re-assembling with reserved headroom"
        );
    };

    // Persist what this step adds to the model-facing messages before the
    // request goes out, so every later step replays it in place.
    // Numbered after any an earlier attempt of this step persisted.
    let persisted = entries
        .iter()
        .filter(|e| e.entry_id.starts_with(&notice_prefix))
        .count();
    for (index, (kind, message)) in new_notices.iter().enumerate() {
        tracing::info!(
            session_id = %record.session_id,
            turn_id = %record.turn_id,
            step = record.step,
            kind,
            %message,
            "notice appended to the generate request"
        );
        let id = ids::notice_entry_id(&record.turn_id, payload.step, persisted + index);
        session
            .append_custom(
                &record.session_id,
                crate::window::MODEL_NOTICE,
                crate::window::notice_data(kind, message),
                &id,
                Some(&origin(&record.turn_id)),
            )
            .await?;
        // Empty unless capture mode bound a fresh Memory slot.
        if let Some(slot) = source_hints.slots.iter().find(|s| s.entry_id == id) {
            crate::clients::router::generation_capture::remember(&record.session_id, slot);
        }
    }
    if file_changed.is_some() {
        crate::file_ledger::clear_pending(deps, &record.session_id).await;
    }

    // A stop that landed during context assembly is visible through the
    // in-process signal even though its durable write is blocked by this
    // session lock. Do not reserve budget for a call that will never start.
    if deps.cancels.is_fired(&record.turn_id) {
        record.abort = true;
        return finalize_cancelled(deps, &session, &mut record, "cancelled")
            .await
            .map(PreparedStep::Finished);
    }

    let budget_reservation = match crate::budget::reserve(
        deps,
        &record,
        generation_input_tokens,
        generation_max_output_tokens,
    )
    .await?
    {
        crate::budget::ReserveOutcome::Unlimited => None,
        crate::budget::ReserveOutcome::Reserved(reservation) => Some(reservation),
        crate::budget::ReserveOutcome::Cancelled => {
            record.abort = true;
            return finalize_cancelled(deps, &session, &mut record, "cancelled")
                .await
                .map(PreparedStep::Finished);
        }
        crate::budget::ReserveOutcome::Rejected(rejection) => {
            let failure = match &rejection {
                crate::budget::BudgetRejection::Exceeded(_) => BUDGET_EXCEEDED_FAILURE,
                crate::budget::BudgetRejection::Unavailable(_) => BUDGET_UNAVAILABLE_FAILURE,
            };
            return finalize_failed(deps, &session, &mut record, rejection.reason(), failure)
                .await
                .map(PreparedStep::Finished);
        }
    };

    // A contract may be compacted only while its exact earlier full result is
    // still present in the final request after assembly, hooks, and orphan
    // repair. Persisted pruning happens with the normal pre-generation write.
    call::retain_visible_contract_sources(&mut record.function_contract_ledger, &gen_messages);

    // The router client rewrites file blocks again (hook appends are not
    // covered by assembly): fingerprint a rewritten copy so it is of what it
    // sends, without changing what the rest of the step sees.
    let mut sent_messages = gen_messages.clone();
    crate::clients::router::strip_file_blocks(&mut sent_messages, Some(&record.session_id));
    let assistant_origin = generate_origin(
        &record.turn_id,
        &gen_annotations,
        gen_system_prompt.as_deref(),
        &tools,
        &sent_messages,
    );

    // Generate: append an empty assistant under a deterministic id, stream
    // deltas into it, then write the final message.
    let assistant_id = ids::assistant_entry_id(&record.turn_id, payload.step);
    let provider = record.options.provider.clone().unwrap_or_default();
    // Marked streaming until the final write records the real stop reason,
    // so a reader never takes the placeholder `end` for a finished reply.
    let empty = AssistantMessage {
        streaming: true,
        ..empty_assistant(&provider, &record.options.model)
    };
    // A redelivered step regenerating over a reply that was already billed
    // keeps that generation's usage first, so metrics still see the spend.
    let superseded = superseded_generation(&entries, &record.turn_id, payload.step);
    let appended = async {
        if let Some(data) = superseded {
            // Named by the reply's revision: a delivery that dies before the
            // clear below keeps it again under the same id (append is
            // idempotent), and the clear moves the revision, so the next
            // generation is kept under a new id even when it bills the same.
            let revision = session.revision(&record.session_id, &assistant_id).await?;
            let prefix = ids::superseded_generation_entry_prefix(&record.turn_id, payload.step);
            session
                .append_custom(
                    &record.session_id,
                    SUPERSEDED_GENERATION,
                    data,
                    &format!("{prefix}{revision}"),
                    Some(&origin(&record.turn_id)),
                )
                .await?;
            session
                .update_message(
                    &record.session_id,
                    &assistant_id,
                    &[],
                    Some(&crate::types::event::Usage::default()),
                    None,
                    // The idempotent append below keeps this entry, so the
                    // clear reopens its stream.
                    true,
                    None,
                    Some(&assistant_origin),
                    None,
                )
                .await?;
        }
        session
            .append(
                &record.session_id,
                &AgentMessage::Assistant(empty),
                Some(&assistant_id),
                None,
                Some(&assistant_origin),
            )
            .await
    }
    .await;
    if let Err(error) = appended {
        if let Some(reservation) = budget_reservation.as_ref() {
            crate::budget::release(deps, reservation).await?;
        }
        return Err(error);
    }

    let sink = SessionStreamSink {
        session: session.clone(),
        session_id: record.session_id.clone(),
        entry_id: assistant_id.clone(),
        turn_id: record.turn_id.clone(),
    };
    // Cache seam (MOT-4798): when the final prompt still starts with the
    // stable prefix, it goes out as sections plus the prefix digest so
    // cache-aware providers keep one entry for every session on the same
    // profile, and a second one when the seeded block follows (every session
    // on the same profile, policy and folder preload). Context assembly
    // (summary) and hooks only append, so the split survives them; a hook that
    // rewrote the head, an empty prefix, or the config switch falls back to
    // the flat string alone.
    let split = cfg
        .prompt_cache_sections
        .then_some(gen_system_prompt.as_deref())
        .flatten()
        .and_then(|prompt| split_prompt_sections(prompt, &stable_prompt));
    let sections_fallback = match split {
        Some(_) => None,
        None if !cfg.prompt_cache_sections => Some("disabled"),
        None if stable_prompt.is_empty() => Some("no_stable_prefix"),
        None => Some("prefix_rewritten"),
    };
    let surface_digest = split.map(|(stable, _)| crate::skills::fingerprint(stable));
    let system_sections =
        split.map(|(stable, rest)| prompt_sections(stable, rest, seeded_section.as_deref()));
    let cache_intent = surface_digest
        .as_ref()
        .map(|digest| json!({ "surface_digest": digest }));
    tracing::info!(
        session_id = %record.session_id,
        turn_id = %record.turn_id,
        step = payload.step,
        surface_digest = surface_digest.as_deref().unwrap_or("-"),
        fallback = sections_fallback.unwrap_or("-"),
        "prompt cache sections"
    );
    if let Some(snapshot) = record.context_snapshot.as_mut() {
        snapshot.prompt_surface_digest = surface_digest.clone();
        snapshot.prompt_sections_fallback = sections_fallback.map(str::to_string);
    }
    // A prefix-matching provider cache (DeepSeek) stops reusing at the first
    // row an earlier request already sent and this one changed: name it.
    let prefix_change = crate::context_snapshot::prefix_change(
        &record.session_id,
        gen_system_prompt.as_deref(),
        &gen_messages,
    );
    // What rewrote it, as far as the harness can tell: row 0 is the system
    // prompt (a compaction summary, a prompt change); any other row on a
    // step whose assembly pruned is the prune.
    let prefix_cause = prefix_change
        .as_ref()
        .and_then(|change| match change.index {
            0 => Some("system_prompt"),
            _ if assembly_pruned => Some("prune"),
            _ => None,
        });
    if let Some(change) = &prefix_change {
        tracing::warn!(
            session_id = %record.session_id,
            turn_id = %record.turn_id,
            step = payload.step,
            index = change.index,
            prev_len = change.prev_len,
            role = %change.role,
            call_id = change.call_id.as_deref().unwrap_or("-"),
            offset = ?change.offset,
            cause = prefix_cause.unwrap_or("-"),
            before = %change.before,
            after = %change.after,
            "request rewrote an already-sent context row; the provider prompt cache stops reusing there"
        );
    }
    let params = ChatParams {
        source_hints,
        turn_id: record.turn_id.clone(),
        step: payload.step,
        request_id: format!("{}:{}", record.turn_id, payload.step),
        session_id: record.session_id.clone(),
        model: record.options.model.clone(),
        provider: record.options.provider.clone(),
        // Cloned into the request so the originals stay available for the
        // post-generation exact recount below.
        system_prompt: gen_system_prompt.clone(),
        messages: gen_messages,
        tools: tools.clone(),
        response_format,
        // Forward a cap only when the caller set one. `generation_max_output_tokens`
        // is the internal reservation context assembly budgets against; sending it
        // unasked would put the model's own ceiling on every request and let a
        // provider apply a different policy than its default. When the caller DID
        // ask, send the reservation rather than the raw request — it is their value
        // already clamped to the model's effective limit, so the provider is never
        // told it may emit more than we reserved.
        max_output_tokens: record
            .options
            .max_output_tokens
            .map(|_| generation_max_output_tokens),
        thinking_level: record.options.thinking_level,
        provider_options,
        system_sections,
        cache_intent,
    };
    record.stream_request_id = Some(params.request_id.clone());
    if record.options.skill_context.is_some() {
        record.skills_started = true;
    }
    if let Err(error) = crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await {
        if let Some(reservation) = budget_reservation.as_ref() {
            crate::budget::release(deps, reservation).await?;
        }
        return Err(error);
    }

    // A stop may land after reservation but before dispatch. Release the
    // unused amount before finalising the cancelled turn.
    if deps.cancels.is_fired(&record.turn_id) {
        if let Some(reservation) = budget_reservation.as_ref() {
            crate::budget::release(deps, reservation).await?;
        }
        record.abort = true;
        return finalize_cancelled(deps, &session, &mut record, "cancelled")
            .await
            .map(PreparedStep::Finished);
    }

    // Release the per-session lock across the generation RPC. The loop writes no
    // turn record between here and the post-generation cancellation check
    // (router::chat streams into the SESSION, not the turn record), so dropping
    // the lock lets a concurrent harness::stop take it and set the durable abort
    // flag — observed THIS step by the re-read below — instead of leaving the
    // stop blocked behind the whole step and a step of tool execution leaking.
    drop(_guard);

    // Phase detail: context is assembled, the provider round-trip starts now.
    // This is the window users actually wait in (provider time-to-first-token).
    let waiting_reason = format!("waiting for {}", record.options.model);
    let _ = session
        .set_status(&record.session_id, "working", Some(&waiting_reason))
        .await;

    let router = deps.router().await;
    // Harness-local cancel backstop: cuts this await even when router::abort
    // was a no-op (registration race / router restart). Level-triggered, so a
    // stop fired before this subscribe is still observed.
    let abort_rx = deps.cancels.watch(&record.turn_id);
    let mut outcome = match boxed(|| router.chat(params, &sink, abort_rx)).await {
        Ok(outcome) => outcome,
        Err(error) => {
            // The provider may have consumed the request without returning
            // usage. Charge the full reservation so transport failures cannot
            // bypass a hard budget.
            if let Some(reservation) = budget_reservation.as_ref() {
                crate::budget::reconcile(deps, reservation, None, None).await?;
            }
            return Err(error);
        }
    };
    if let Some(reservation) = budget_reservation.as_ref() {
        boxed(|| crate::budget::settle_send(deps, reservation, &outcome)).await?;
    }
    // The account ledger (D133): `claude-code` usage carries no cost.
    boxed(|| crate::accounts::record_usage(deps, &record, &outcome.message)).await;
    // The daily usage ledger (`harness::metrics::usage`), under the root.
    boxed(|| crate::usage_daily::record_generation(deps, &record, &outcome.message, outcome.ok))
        .await;

    // A stop mid-generation truncates tool-call blocks before their arguments
    // stream. An argument-less call can never execute (the turn is cancelled)
    // and renders as an empty generic card — drop it from the persisted
    // partial. Calls with partial arguments are kept: they show what was
    // forming when the user stopped.
    if outcome.message.stop_reason == crate::types::event::StopReason::Aborted {
        outcome.message.content.retain(|b| {
            !matches!(b, ContentBlock::FunctionCall { arguments, .. }
                if arguments.is_null()
                    || arguments.as_str().is_some_and(str::is_empty)
                    || arguments.as_object().is_some_and(serde_json::Map::is_empty))
        });
    }
    // A call made under its target's own name ran as an `agent_call`: the
    // final write below, the hooks, the dispatch and every later read see it
    // as one. Only here, on the whole reply: whether a call may be recorded
    // depends on what follows it (a thinking block), so a streamed revision
    // keeps the calls as the model emitted them.
    if let Some(content) = policy::recorded_calls(&outcome.message.content, expose) {
        outcome.message.content = content;
    }

    // Generation consumed: advance the steering watermark (persisted by the
    // advance()/finalize call that ends this step).
    record.watermark_entry_id = watermark;

    // Stamp the generation's actual usage into the snapshot, replace the
    // estimated categories with provider-exact counts where a counter
    // exists, and store the session's latest copy. Best-effort: accounting
    // must never fail a turn that generated successfully.
    if let Some(snapshot) = record.context_snapshot.as_mut() {
        snapshot.usage = outcome.message.usage.clone();
        // Accumulate the session's running cost on top of the stored
        // snapshot's total: turns are serialized per session (the harness-turn
        // queue is fifo grouped by session_id) and steps run sequentially
        // within a turn, so the loop is the only writer and the read-back is
        // race-free. Seeding from the store keeps the total honest across
        // turns and harness restarts. A failed read leaves the total unknown
        // rather than fabricating one that resets to the current step's cost.
        let step_cost = outcome
            .message
            .usage
            .as_ref()
            .and_then(|u| u.cost_usd)
            .unwrap_or(0.0);
        let prior =
            crate::context_snapshot::get(&deps.iii, &record.session_id, cfg.session_timeout_ms)
                .await;
        if let Err(error) = &prior {
            tracing::warn!(
                session_id = %record.session_id,
                %error,
                "prior context snapshot read failed; session cost total unknown this step"
            );
        }
        snapshot.session_cost_usd = prior.as_ref().ok().map(|prev| {
            prev.as_ref()
                .and_then(|p| p.session_cost_usd)
                .unwrap_or(0.0)
                + step_cost
        });
        crate::context_snapshot::carry_forward(snapshot, prior.ok().flatten().as_ref());
        let provider_note = outcome
            .message
            .warnings
            .iter()
            .flatten()
            .find(|w| w.starts_with(crate::context_snapshot::PROVIDER_PREFIX_NOTE))
            .cloned();
        if prefix_change.is_some() || provider_note.is_some() {
            snapshot
                .prefix_divergences
                .push(crate::context_snapshot::PrefixDivergenceV1 {
                    turn_id: record.turn_id.clone(),
                    step: payload.step,
                    index: prefix_change.as_ref().map(|c| c.index as u64),
                    prev_len: prefix_change.as_ref().map(|c| c.prev_len as u64),
                    role: prefix_change.as_ref().map(|c| c.role.clone()),
                    call_id: prefix_change.as_ref().and_then(|c| c.call_id.clone()),
                    cause: prefix_cause.map(str::to_string),
                    provider_note,
                    cache_read: snapshot.usage.as_ref().and_then(|u| u.cache_read),
                });
            let overflow = snapshot
                .prefix_divergences
                .len()
                .saturating_sub(crate::context_snapshot::MAX_PREFIX_DIVERGENCES);
            snapshot.prefix_divergences.drain(..overflow);
        }
        crate::context_snapshot::exactify(
            snapshot,
            &router,
            gen_system_prompt.as_deref(),
            crate::skills::attribution(
                record.options.skill_context.as_ref(),
                record.options.skills_prompt.as_deref(),
            ),
            &tools,
        )
        .await;
        if let Err(error) =
            crate::context_snapshot::put(&deps.iii, snapshot, cfg.session_timeout_ms).await
        {
            tracing::warn!(
                session_id = %record.session_id,
                turn_id = %record.turn_id,
                %error,
                "context snapshot store failed"
            );
        }
        // The models index `harness::autocompact::models` lists (D165).
        crate::autocompact::note_model(
            deps,
            snapshot.provider.as_deref(),
            &snapshot.model,
            snapshot.usable,
        )
        .await;
    }

    // Capture mode only: origin on the update event names the current
    // dispatch, unlike the stored append origin (which survives step
    // redelivery). Consumers must use this authenticated Harness update, never
    // the stale transcript origin. Origin alone is not authority: session
    // writers can supply their own annotations.
    let mut assistant_origin = assistant_origin;
    if crate::clients::router::generation_capture::capture_mode()
        == crate::clients::router::generation_capture::CaptureMode::SyntheticIsolation
    {
        assistant_origin["generation_id"] = json!(outcome.generation_id);
    }

    // Persist the final assistant message into the streamed entry.
    boxed(|| {
        save_reply(
            &session,
            &record,
            &assistant_id,
            &outcome.message,
            &assistant_origin,
        )
    })
    .await?;

    // post_generate hooks: observe only (the message already streamed).
    boxed(|| {
        deps.hooks.run_post_generate(
            deps,
            &record,
            payload.step,
            serde_json::to_value(&outcome.message).unwrap_or(Value::Null),
        )
    })
    .await;

    // Re-acquire the lock before any further turn-record write, then refresh
    // the durable fields allowed to change while generation held no lock:
    // abort, function policy, an explicit skill filter from a raced send, and a
    // notification merged into this turn. The frozen skill baseline remains the one used for this
    // generation.
    let _guard = deps.locks.guard(&payload.session_id).await;
    let durable_record =
        crate::state::get_turn_unhydrated(&deps.iii, &payload.session_id, cfg.session_timeout_ms)
            .await?;
    let durable_abort = durable_record.as_ref().is_some_and(|record| record.abort);
    if let Some(durable) = durable_record
        .as_ref()
        .filter(|durable| durable.turn_id == record.turn_id)
    {
        record.stopped_at = record.stopped_at.max(durable.stopped_at);
        record.stopped_by = durable.stopped_by.clone();
        record.written_at = record.written_at.max(durable.written_at);
        record.sends = durable.sends.clone();
        record.options.functions = durable.options.functions.clone();
        record.functions_acknowledged = durable.functions_acknowledged.clone();
    }
    crate::skills::refresh_filter(
        &mut record.options.skill_context,
        durable_record
            .as_ref()
            .and_then(|record| record.options.skill_context.as_ref()),
    );
    for observer in durable_record
        .iter()
        .filter(|durable| durable.turn_id == record.turn_id)
        .flat_map(|durable| &durable.fired_observers)
    {
        if !record.fired_observers.contains(observer) {
            record.fired_observers.push(observer.clone());
        }
    }

    Ok(PreparedStep::Generated(Box::new(GeneratedStep {
        payload,
        cfg,
        session,
        record,
        strategy,
        outcome,
        durable_abort,
        guard: _guard,
        replayed: false,
    })))
}

/// Writes the finished reply into its entry, again while the session store is
/// away for a moment: the reply is billed and nowhere else, and the step's own
/// retry would generate it anew. Nothing holds the session's lock here, so this
/// can wait out a restart.
/// The store replaces the entry's content: written twice it is the same reply,
/// one revision and one update event later.
async fn save_reply(
    session: &SessionClient,
    record: &TurnRecord,
    entry_id: &str,
    reply: &AssistantMessage,
    origin: &Value,
) -> Result<(), HarnessError> {
    /// No new wait begins after it: the last try starts up to 5 s later and may
    /// last `session_timeout_ms` more.
    const PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);
    let finished_at = AgentMessage::now_ms();
    let started = std::time::Instant::now();
    let mut attempt = 0;
    loop {
        attempt += 1;
        let written = session
            .update_message(
                &record.session_id,
                entry_id,
                &reply.content,
                reply.usage.as_ref(),
                Some(reply.stop_reason),
                false,
                Some(finished_at),
                Some(origin),
                // The placeholder carries the turn's provider, empty when the
                // turn named only a model and the router chose: record the one
                // that served it, so usage and telemetry can name it.
                record
                    .options
                    .provider
                    .is_none()
                    .then_some(reply.provider.as_str()),
            )
            .await;
        match written {
            Ok(_) => return Ok(()),
            Err(error) if started.elapsed() < PATIENCE && retryable_reply_write_error(&error) => {
                tracing::warn!(
                    session_id = %record.session_id,
                    turn_id = %record.turn_id,
                    attempt,
                    %error,
                    "the finished reply was not saved; retrying"
                );
                tokio::time::sleep(reply_write_wait(attempt)).await;
            }
            Err(error) => return Err(error),
        }
    }
}

/// The wait after the `attempt`th failed write: 250 ms, doubled up to 5 s.
fn reply_write_wait(attempt: u32) -> std::time::Duration {
    let doubled = 250_u64.saturating_mul(1 << attempt.saturating_sub(1).min(8));
    std::time::Duration::from_millis(doubled.min(5_000))
}

/// Whether the store may take the reply in a moment: it is away, slow, or its
/// storage failed (a full disk). An answer about the write itself stays.
fn retryable_reply_write_error(error: &HarnessError) -> bool {
    const UPDATE: &str = "session::update-message:";
    dependency_catching_up(error, UPDATE)
        || matches!(error, HarnessError::Dependency(message)
            if message.starts_with(UPDATE) && message.contains("session/storage:"))
}

/// Custom entry keeping the usage of a generation a regenerated step
/// overwrote; `harness::metrics` adds it to tokens and cost, not to steps.
pub(crate) const SUPERSEDED_GENERATION: &str = "superseded_generation";

/// The usage to keep when a redelivered step is about to regenerate over its
/// billed reply: `update_message` overwrites the reply's usage, while the
/// running `session_cost_usd` already counted it. `None` when the stored reply
/// has no usage, or only the empty one a previous keep cleared it to.
fn superseded_generation(entries: &[LoadedEntry], turn_id: &str, step: u64) -> Option<Value> {
    let own = ids::assistant_entry_id(turn_id, step);
    let Some(AgentMessage::Assistant(reply)) =
        entries.iter().find(|e| e.entry_id == own)?.message.as_ref()
    else {
        return None;
    };
    let usage = reply
        .usage
        .as_ref()
        .filter(|usage| **usage != crate::types::event::Usage::default())?;
    Some(json!({
        "usage": usage,
        "model": reply.model,
        "provider": reply.provider,
        // A fork's baseline counts the kept generations it copied by this.
        "timestamp": reply.timestamp,
    }))
}

/// This step's stored reply when one of its calls was dispatched and never
/// returned (checkpoint still `Dispatched`). Calls are dispatched only after
/// the final reply is written, so a partially streamed reply never matches:
/// nothing of it ran, and the step regenerates as before. The checkpoints a
/// rolled-back record lost come back first ([`restore_checkpoints`]).
async fn dispatched_reply(
    session: &SessionClient,
    record: &mut TurnRecord,
    step: u64,
) -> Result<Option<AssistantMessage>, HarnessError> {
    let dispatched = |record: &TurnRecord, id: &str| {
        record
            .calls
            .get(id)
            .is_some_and(|c| c.state == CallState::Dispatched)
    };
    // Spares every ordinary step the transcript read.
    if !record.calls.keys().any(|id| dispatched(record, id)) {
        return Ok(None);
    }
    let own = ids::assistant_entry_id(&record.turn_id, step);
    let entries = session.messages(&record.session_id, false).await?;
    let ran = entries.iter().any(|entry| {
        entry.entry_id == own
            && matches!(&entry.message, Some(AgentMessage::Assistant(message))
                if message.content.iter().any(|block| matches!(block,
                    ContentBlock::FunctionCall { id, .. } if dispatched(record, id))))
    });
    Ok(if ran {
        restore_checkpoints(record, &entries)
    } else {
        None
    })
}

/// Finish the step with its stored `message` instead of a new generation: it
/// was counted when it generated, or by [`restore_checkpoints`] when a rolled-back
/// record lost that count.
async fn replay_step(
    deps: &Deps,
    payload: TurnStepPayload,
    cfg: std::sync::Arc<crate::config::WorkerConfig>,
    session: SessionClient,
    record: TurnRecord,
    message: AssistantMessage,
    guard: crate::locks::LockGuard,
) -> PreparedStep {
    let strategy = crate::contract::OutputStrategy::resolve(deps, &record).await;
    PreparedStep::Generated(Box::new(GeneratedStep {
        payload,
        cfg,
        session,
        record,
        strategy,
        outcome: crate::clients::router::ChatOutcome {
            generation_id: None,
            stop_reason: Some(message.stop_reason),
            message,
            ok: true,
            error: None,
            streamed: false,
            retried_usage: None,
        },
        durable_abort: false,
        guard,
        replayed: true,
    }))
}

/// Rebuild the checkpoints of this step's calls a rolled-back turn record lost
/// from their logged results, count its generation when the record lost that
/// too, and return the step's stored reply. A call with
/// neither a result nor a checkpoint closes as interrupted (it may have been
/// in flight), unless every result was `Done` and another call is `Dispatched`:
/// calls run one at a time in content order, so then it never started.
fn restore_checkpoints(
    record: &mut TurnRecord,
    entries: &[LoadedEntry],
) -> Option<AssistantMessage> {
    let own = ids::assistant_entry_id(&record.turn_id, record.step);
    let (at, reply, results) = crate::window::logged_results(entries, &own)?;
    // submit_result never gets a checkpoint: its absence proves nothing.
    let checkpointed = |id: &str| {
        reply.content.iter().any(|block| {
            matches!(block, ContentBlock::FunctionCall { id: call, function_id, .. }
                if call == id && function_id != policy::SUBMIT_RESULT_NAME)
        })
    };
    let logged = |id: &str| results.iter().any(|(_, r)| r.function_call_id == id);
    // A generation's count is first stored with its first call checkpoint (with the write that
    // ends the step when its only call is submit_result): a reply with no checkpoint in the
    // record lost that write, so its generation is counted here.
    // shortcut: agent::extend stores the record before its checkpoint, so a kill between those
    // two writes counts the generation twice; exact needs a durable turn record.
    let counted = reply.content.iter().any(|block| {
        matches!(block, ContentBlock::FunctionCall { id, .. } if record.calls.contains_key(id))
    });
    if !counted {
        record.turn_count += 1;
    }
    let in_flight = reply.content.iter().any(|block| {
        matches!(block, ContentBlock::FunctionCall { id, .. } if !logged(id)
            && record.calls.get(id).is_some_and(|c| c.state == CallState::Dispatched))
    });
    let (mut stale, mut behind) = (false, false);
    for (entry_id, result) in results
        .iter()
        .filter(|(_, r)| checkpointed(&r.function_call_id))
    {
        let id = result.function_call_id.as_str();
        let state = record.calls.get(id).map(|c| c.state);
        stale |= state.is_none();
        if state == Some(CallState::Done) {
            continue;
        }
        behind = true;
        mark_done(record, id, entry_id);
        let done = record.calls.get_mut(id).expect("marked done above");
        done.function_id
            .get_or_insert_with(|| result.function_id.clone());
        if result.function_id == crate::functions::SPAWN_ID {
            let child = &result.details;
            done.child_session_id = child["child_session_id"].as_str().map(str::to_string);
            done.child_turn_id = child["child_turn_id"].as_str().map(str::to_string);
            done.child_session_reused = child["reused"].as_bool() == Some(true);
        }
        if matches!(
            result.function_id.as_str(),
            crate::functions::ASK_ID | crate::private_form::ASK_ID
        ) && result.details["status"] == "awaiting_answer"
        {
            record.ask_step = Some(record.step);
            record.ask_seen_step = Some(record.step);
        }
    }
    // shortcut: a call a post_call hook held, whose Pending write was lost, still reads as in
    // flight, so the call after it can run twice; closing that needs a durable checkpoint write.
    if behind || !in_flight {
        for block in &reply.content {
            let ContentBlock::FunctionCall { id, .. } = block else {
                continue;
            };
            if checkpointed(id) && !logged(id) {
                record.calls.entry(id.clone()).or_insert(CallCheckpoint {
                    state: CallState::Dispatched,
                    function_id: None,
                    entry_id: None,
                    child_session_id: None,
                    child_turn_id: None,
                    child_session_reused: false,
                    held_by: None,
                    held_arguments: None,
                    reconciled: None,
                    pending_timeout_ms: None,
                    pending_at: None,
                    namespace: None,
                });
            }
        }
    }
    if stale && let Some(before) = at.checked_sub(1) {
        record.watermark_entry_id = Some(entries[before].entry_id.clone());
    }
    Some(reply.clone())
}

/// Finish a generated step while the caller holds the session lock.
///
/// This phase is separate from context assembly and provider generation so
/// the executor does not poll one monolithic future with every turn-loop
/// state in the same stack frame. For the same reason every large tail it
/// awaits (finalization, submit handling, spawn, the observe intercept and
/// the stoppable dispatch) is boxed: a debug build reserves a slot in this
/// function's frame for each future it builds inline, and the SDK thread
/// polls it on a default-size stack (`stack_tests`).
async fn finish_step(
    deps: &Deps,
    generated: Box<GeneratedStep>,
) -> Result<TurnStepResult, HarnessError> {
    let GeneratedStep {
        payload,
        cfg,
        session,
        mut record,
        strategy,
        outcome,
        durable_abort,
        guard: _guard,
        replayed,
    } = *generated;
    if !replayed {
        record.turn_count += 1;
    }

    // Cancellation during generation finalises the partial as cancelled.
    if cancel_requested(record.abort, durable_abort, outcome.message.stop_reason) {
        record.abort = true;
        return Box::pin(finalize_cancelled(deps, &session, &mut record, "cancelled")).await;
    }
    // A provider that will not take the native JSON schema (Anthropic refuses
    // `oneOf`, `not`, recursion) refused before producing anything: ask again,
    // once, with `submit_result`, whose arguments are not strict. The refused
    // attempt produced no reply, so it is not counted against `max_turns`;
    // its budget reservation was released (`budget::settle_send`).
    if matches!(
        strategy,
        crate::contract::OutputStrategy::ProviderNativeJson { .. }
    ) && !record.native_json_refused
        && outcome.refused_as_invalid()
    {
        record.native_json_refused = true;
        // Replayed outcomes are never refusals, so this one was counted above.
        record.turn_count = record.turn_count.saturating_sub(1);
        tracing::info!(
            session_id = %record.session_id,
            turn_id = %record.turn_id,
            "the provider refused the JSON schema; retrying with submit_result"
        );
        return Box::pin(advance(deps, &mut record)).await;
    }
    if !outcome.ok {
        let generation_error = outcome.error.clone().unwrap_or_else(|| ChatError {
            code: None,
            message: "The provider rejected this request.".into(),
            detail: Some("generation failed".into()),
            kind: outcome.message.error_kind,
            retryable: crate::clients::router::retryable(
                outcome.message.error_kind,
                outcome.message.error_details.as_ref(),
            ),
            error_details: outcome.message.error_details.clone(),
        });
        let failure = llm_failure_info(
            Some(&generation_error),
            outcome.message.error_kind,
            Some(outcome.message.provider.as_str()).filter(|provider| !provider.is_empty()),
            Some(outcome.message.model.as_str()).filter(|model| !model.is_empty()),
        );
        let reason = generation_error.message.clone();
        let detail = generation_error
            .detail
            .as_deref()
            .unwrap_or(&generation_error.message)
            .to_string();
        preserve_assistant_partial(&mut record.result, &outcome.message);
        if transient_resume_allowed(
            failure.retryable,
            record.transient_resumes,
            record.options.max_transient_resumes,
            record.turn_count,
            record.options.max_turns,
        ) {
            let (attempt, entry) = spend_transient_resume(&mut record);
            let has_partial = outcome.message.has_content();
            let action = if has_partial {
                "Resuming from partial output"
            } else {
                "Retrying from the conversation"
            };
            record_recovery_telemetry(&record, &detail, attempt);
            let _ = session
                .append_custom(
                    &record.session_id,
                    "recovery",
                    json!({
                        "status": "recovering",
                        "summary": format!(
                            "{action} ({attempt}/{}).",
                            record.options.max_transient_resumes
                        ),
                        "reason": reason,
                        "detail": detail,
                        "code": failure.code,
                        "class": failure_class(failure),
                        "provider": failure.provider.or(record.options.provider.as_deref()),
                        "model": failure.model.unwrap_or(&record.options.model),
                        "phase": "generation",
                        "attempt": attempt,
                        "max_attempts": record.options.max_transient_resumes,
                        "partial_result_available": record.result.is_some(),
                        "timestamp": AgentMessage::now_ms(),
                    }),
                    &ids::transient_recovery_entry_id(&record.turn_id, entry, "recovering"),
                    Some(&origin(&record.turn_id)),
                )
                .await;
            // With no output, the transcript already ends at the input to retry.
            if has_partial {
                append_nudge(
                    &session,
                    &record.session_id,
                    &record.turn_id,
                    entry,
                    resume_nudge(&reason),
                )
                .await?;
            }
            // An overloaded provider asked again at once fails again: back off.
            let delay = transient_resume_delay(attempt);
            persist_next_step(deps, &mut record).await?;
            crate::session_status::write_phase(
                deps,
                &record,
                &format!("retrying in {} s", delay.as_secs()),
            )
            .await;
            return Ok(enqueue_step_after(deps, &record, delay));
        }
        return Box::pin(finalize_failed(
            deps,
            &session,
            &mut record,
            &reason,
            failure,
        ))
        .await;
    }

    if let Some((attempt, entry)) = end_transient_streak(&mut record) {
        let _ = session
            .append_custom(
                &record.session_id,
                "recovery",
                json!({
                    "status": "recovered",
                    "summary": format!(
                        "Generation recovered after transient interruption ({attempt}/{}).",
                        record.options.max_transient_resumes
                    ),
                    "phase": "generation",
                    "attempt": attempt,
                    "max_attempts": record.options.max_transient_resumes,
                    "partial_result_available": record.result.is_some(),
                    "timestamp": AgentMessage::now_ms(),
                }),
                &ids::transient_recovery_entry_id(&record.turn_id, entry, "recovered"),
                Some(&origin(&record.turn_id)),
            )
            .await;
    }
    // After the error branch on purpose: a failed generation is no reply and keeps the streak.
    let cut_before_reply = outcome.message.cut_before_reply();
    if !cut_before_reply {
        record.length_cuts = 0;
    }

    // Call the planned functions in content order.
    let expose = record
        .options
        .functions
        .as_ref()
        .map(|f| f.expose)
        .unwrap_or(ExposeMode::AgentCall);
    let mut planned = policy::plan_calls(&outcome.message, expose);
    if expose == ExposeMode::Native {
        // The table the model was shown: a name depends on the other tools, so
        // a newer registry can hand it to another namespace's copy.
        policy::resolve_native_names(&mut planned, &record.native_names);
    }
    let dispatch_calls: Vec<_> = planned
        .iter()
        .filter(|c| c.kind == CallKind::Call)
        .collect();
    let submit_call = planned.iter().find(|c| c.kind == CallKind::SubmitResult);
    // Reply text beside descriptions that all say no work remains and todo
    // lists with no open item is the final reply: the turn ends on it with no
    // extra model step, so the answer is never asked for twice. Anything else
    // goes on as a call step. A kept reply never ends the turn by itself: its
    // step said work remains, so it may only announce the work.
    // The predicate reads the model's raw arguments: a list the reconciler
    // repairs costs one more step, never an early end.
    let has_reply_text = crate::description::has_reply_text(&outcome.message.content);
    let ends_on_reply = crate::description::ends_on_reply(
        dispatch_calls
            .iter()
            .map(|call| (call.function_id.as_str(), &call.arguments)),
        has_reply_text,
        submit_call.is_some(),
    )
        // Under submit_result the result comes from that call: reply text
        // beside a description goes on like any call step.
        && !matches!(
            strategy,
            crate::contract::OutputStrategy::SubmitResultJson { .. }
        );
    let only_bookkeeping = dispatch_calls
        .iter()
        .all(|call| crate::description::is_bookkeeping(&call.function_id));
    // A bookkeeping-only step with no text leaves the kept reply as it is.
    if !dispatch_calls.is_empty() && (has_reply_text || !only_bookkeeping) {
        // A reply beside descriptions or todo lists that goes on stays the
        // turn's answer if the next step ends with no text.
        let describes_beside_reply = !ends_on_reply
            && matches!(strategy, crate::contract::OutputStrategy::Text)
            && submit_call.is_none()
            && has_reply_text
            && only_bookkeeping;
        record.kept_reply =
            describes_beside_reply.then(|| ContentBlock::join_text(&outcome.message.content));
    }

    if !dispatch_calls.is_empty() {
        crate::session_status::write_phase(deps, &record, "running tools").await;
        let policy = CompiledPolicy::from(record.options.functions.as_ref());
        // The calls below are this session's agent's own.
        let engine = deps.engine().await.for_agent_call();
        let session_grants =
            crate::filesystem_grants::roots(&deps.iii, &record.session_id, cfg.session_timeout_ms)
                .await?;
        // A post_call hook can move the root mid-step: later calls take it.
        let mut filesystem_root = record.options.filesystem_root().map(str::to_string);
        for call in dispatch_calls.iter().copied() {
            // Cancel check between tool calls. Only the in-process signal can
            // be observed here: this phase holds the session lock, so the
            // durable abort write in harness::stop is blocked behind it by
            // construction. Executed calls are already checkpointed per-call,
            // so finalizing mid-loop loses nothing.
            if deps.cancels.is_fired(&record.turn_id) {
                record.abort = true;
                return Box::pin(finalize_cancelled(deps, &session, &mut record, "cancelled"))
                    .await;
            }

            // Per-call checkpoint: skip done/pending, recover an interrupted
            // call.
            match record.calls.get(&call.id).map(|c| c.state) {
                Some(CallState::Done) | Some(CallState::Pending) => continue,
                Some(CallState::Dispatched) => {
                    append_unreturned(&session, &mut record, call, interrupted_result()).await?;
                    let eid = record_entry_id(&record, &call.id);
                    mark_done(&mut record, &call.id, &eid);
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    continue;
                }
                _ => {}
            }

            // A call still named `agent_call` here means plan_calls found
            // no resolvable `function` in its arguments (empty/null/
            // unparseable — local models flub JSON args). The wrapper is not
            // an engine function; fail locally with a teachable error instead
            // of the engine's cryptic function_not_found.
            if policy::is_agent_call_name(&call.function_id) {
                let data = call::wrapper_without_target_result(&call.arguments);
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin(&record.turn_id),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // Provider-degraded arguments: a call cut by the output-token
            // limit, or arguments that never formed one valid JSON object,
            // arrive as a salvaged `"_partial": true` prefix, a raw
            // `{"_raw": …}` evidence object (the router's degraded_arguments),
            // or no object at all. Executing partial intent is worse than
            // failing — the complete-looking leading fields may be missing
            // the constraints the model was still writing. The stop reason
            // tells the model which of the two it was.
            if call::arguments_degraded(&call.arguments) {
                let data = call::truncated_arguments_result(
                    &call.function_id,
                    &call.arguments,
                    outcome.message.stop_reason,
                );
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin(&record.turn_id),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // Where the call runs, and where a call without `namespace` would:
            // the harness answers its own controls only when the two agree.
            let namespace = crate::clients::engine::resolve_namespace(
                &call.function_id,
                call.namespace.as_deref(),
            );
            let implicit = crate::clients::engine::resolve_namespace(&call.function_id, None);

            // Fail-closed glob policy first — structural and final. Hooks run
            // only after it passes (a denial never reaches a hook).
            let consult = if crate::side_chat::consult::is_source(&call.function_id)
                && namespace == implicit
            {
                crate::side_chat::consult::record(deps, &record.session_id).await?
            } else {
                None
            };
            let permitted = if call.function_id == crate::todo::TODO_ID && namespace == implicit {
                policy.permits_own(&call.function_id)
            } else if consult.is_some() {
                true
            } else {
                policy.offers_in(&namespace, &call.function_id)
            };
            if !permitted {
                let functions = deps.functions().await;
                let did_you_mean =
                    call::closest_permitted(&namespace, &call.function_id, &policy, &functions);
                let data = call::denied_result_with_hint(
                    &call.function_id,
                    record.options.keeps_to_folder(),
                    did_you_mean.as_deref(),
                    &call::permitted_namespaces(&call.function_id, &policy, &functions),
                );
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin(&record.turn_id),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // A call that already failed identically this turn is answered
            // locally before any hook or approval runs: re-running it would
            // only return the error the model has already seen.
            let failure_key = call::call_digest(&namespace, &call.function_id, &call.arguments);
            if let Some(data) = failure_key.as_deref().and_then(|key| {
                call::repeated_failure_result(&record.failed_calls, key, &call.function_id)
            }) {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin(&record.turn_id),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // Reconcile malformed arguments against the target's schema
            // (MOT-4847) before hooks and approvers see them, so they review
            // what will actually run. Fail-open: `None` dispatches the
            // model's arguments unchanged. The breaker above keys on the
            // model's original arguments, so a repaired call that still fails
            // the same way is still counted.
            let reconciled = crate::reconcile::reconcile(
                deps,
                &cfg,
                &namespace,
                &call.function_id,
                &call.arguments,
                call_description(&outcome.message.content, &call.id),
            )
            .await;
            let call_args = reconciled
                .as_ref()
                .map_or(&call.arguments, |r| &r.arguments);

            // harness::ask is a harness control like submit_result, not a
            // dispatched function, so it is answered HERE, before the
            // pre_call chain: an approval hook could only
            // hold it, and a held call's release re-dispatches it to the
            // registered handler, which cannot show the card. The session's
            // allow/deny policy, the repeated-failure breaker and argument
            // reconciliation above still apply. Decide it (who can answer,
            // one per step, shape, limits), record the awaiting-answer result
            // or the refusal, and mark it Done. Never parks; refusals leave the
            // turn running so the model can react. secrets::form::ask is one
            // too: only here is it known which conversation asks.
            let form = call.function_id == crate::private_form::ASK_ID;
            if (form || call.function_id == crate::functions::ASK_ID) && namespace == implicit {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                // One ask per step, persisted on the record so a redelivered
                // step still refuses a second ask and still ends on the first.
                let mut data = if form {
                    let commands =
                        crate::private_form::runs_commands(&*deps.functions().await, &policy);
                    let ends = strategy.is_json();
                    boxed(|| ask_privately(deps, &mut record, ends, call_args, commands)).await?
                } else {
                    match gate_ask(&mut record, strategy.is_json(), call_args) {
                        Ok(req) => {
                            crate::ask_store::accept(
                                deps,
                                &record.session_id,
                                &record.turn_id,
                                &call.id,
                                &req,
                            )
                            .await?;
                            crate::ask::awaiting_result(
                                &record.session_id,
                                &record.turn_id,
                                &call.id,
                                &req,
                            )
                        }
                        Err(msg) => crate::ask::refused(&msg),
                    }
                };
                let mut ask_annotations = serde_json::Map::new();
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut ask_annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &ask_annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // harness::set-description is answered here too, like the ask:
            // the turn's own session is the only one it writes (D1, D13),
            // through one session::patch-meta. Never parks.
            if call.function_id == crate::description::SET_DESCRIPTION_ID && namespace == implicit {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                let mut data =
                    boxed(|| set_description_result(&session, &record.session_id, call_args)).await;
                let mut annotations = serde_json::Map::new();
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // harness::todo is answered here too, for the turn's own session only.
            if call.function_id == crate::todo::TODO_ID && namespace == implicit {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                // Stored before the result is appended: no result claims an unsaved list.
                let mut data = boxed(|| {
                    todo_result(
                        &deps.iii,
                        &record.session_id,
                        call_args,
                        cfg.session_timeout_ms,
                    )
                })
                .await;
                if let Some(key) = &failure_key {
                    call::note_call_result(&mut record.failed_calls, key, &data);
                }
                let mut annotations = serde_json::Map::new();
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // The source of a side chat is read here too: of the conversation
            // its record names, whatever the call says.
            if let Some(consult) = &consult {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                let mut data = boxed(|| {
                    crate::side_chat::consult::answer(deps, consult, &call.function_id, call_args)
                })
                .await;
                if let Some(key) = &failure_key {
                    call::note_call_result(&mut record.failed_calls, key, &data);
                }
                let mut annotations = serde_json::Map::new();
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // harness::agent::extend is answered here too: it changes this
            // turn's own frozen prompt, which the put_turn below makes what
            // the next generation step sends. Never parks.
            if call.function_id == crate::agent_extend::EXTEND_ID && namespace == implicit {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                let mut data =
                    boxed(|| agent_extend_result(deps, &cfg, &mut record.options, call_args)).await;
                let extended = data.details["extended"].as_bool() == Some(true);
                // A refusal is deterministic: let the breaker answer a third
                // identical call without asking the directory again.
                if let Some(key) = &failure_key {
                    call::note_call_result(&mut record.failed_calls, key, &data);
                }
                let mut annotations = serde_json::Map::new();
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                // Store the extended prompt before the result says it is
                // there: a failed save leaves no result claiming it.
                if extended {
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                }
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // A bound approval gate too old to show a namespace could approve a
            // call in another one unseen: refuse it before any hook runs.
            let gate = if namespace != implicit && deps.hooks.approval_gate_bound() {
                Some(engine.approval_gate_calls_namespaces().await)
            } else {
                None
            };
            let refusal =
                match call::old_gate_refusal(&call.function_id, &namespace, &implicit, gate) {
                    Some(data) => Some(data),
                    None => {
                        let data = boxed(|| {
                            unregistered_refusal(
                                deps,
                                &engine,
                                &policy,
                                &call.function_id,
                                &namespace,
                            )
                        })
                        .await;
                        // Counted like the engine's own miss it stands in for,
                        // so the breaker still answers a third identical call.
                        if let (Some(data), Some(key)) = (&data, &failure_key) {
                            call::note_call_result(&mut record.failed_calls, key, data);
                        }
                        data
                    }
                };
            if let Some(data) = refusal {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin(&record.turn_id),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                mark_done(&mut record, &call.id, &entry_id);
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // pre_call chain: deny / hold / rewrite arguments. Hooks see
            // args ALREADY carrying the filesystem scope stamp so an approver
            // reviews the fs_scope the call will actually run under; the stamp is
            // re-applied after the chain so a hook rewrite can never widen it.
            let filesystem_boundary = deps
                .filesystem_boundary(&call.function_id, Some(&record.options))
                .await;
            let trusted_call_args = crate::filesystem_scope::inject(
                &call.function_id,
                call_args.clone(),
                filesystem_root.as_deref(),
                crate::filesystem_scope::session_grants_in(&namespace, &implicit, &session_grants),
                filesystem_boundary,
            );
            let (eff_args, pre_ann) = match boxed(|| {
                crate::limits::pre_call(
                    deps,
                    &record,
                    payload.step,
                    &call.id,
                    &call.function_id,
                    &namespace,
                    &trusted_call_args,
                    call_description(&outcome.message.content, &call.id),
                    true,
                )
            })
            .await
            {
                crate::hooks::runner::PreCallOutcome::Continue {
                    arguments,
                    annotations,
                } => {
                    let arguments = crate::filesystem_scope::inject(
                        &call.function_id,
                        arguments,
                        filesystem_root.as_deref(),
                        crate::filesystem_scope::session_grants_in(
                            &namespace,
                            &implicit,
                            &session_grants,
                        ),
                        filesystem_boundary,
                    );
                    (arguments, annotations)
                }
                crate::hooks::runner::PreCallOutcome::Deny(reason) => {
                    let mut data = call::ResultData {
                        content: vec![ContentBlock::text(reason.clone())],
                        is_error: true,
                        details: json!({ "error": "hook_denied", "message": reason }),
                    };
                    // The hook judged the repaired arguments: say so.
                    let mut deny_annotations = serde_json::Map::new();
                    if let Some(r) = &reconciled {
                        crate::reconcile::note_result(
                            &mut data,
                            &mut deny_annotations,
                            &r.changes,
                            &call.function_id,
                        );
                    }
                    let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                    append_function_result(
                        &session,
                        &record,
                        call,
                        &data,
                        &entry_id,
                        &origin_with(&record.turn_id, &deny_annotations),
                    )
                    .await?;
                    call::apply_contract_updates_after_append(
                        &mut record.function_contract_ledger,
                        &call.id,
                        Vec::new(),
                    );
                    mark_done(&mut record, &call.id, &entry_id);
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    continue;
                }
                crate::hooks::runner::PreCallOutcome::Hold {
                    held_by, arguments, ..
                } => {
                    let info = call::PendingInfo {
                        pending_timeout_ms: None,
                        held_by: Some(held_by),
                        held_arguments: Some(arguments),
                        reconciled: reconciled.as_ref().map(|r| r.changes.clone()),
                        child_session_id: None,
                        child_turn_id: None,
                    };
                    checkpoint_pending(&mut record, &call.id, call, &info);
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    continue;
                }
            };

            // harness::spawn is fire-and-forget: seed a child and return its
            // ids immediately (never invoke a target, never park).
            // spawn_from_turn adds the parent's child report first; the
            // child's end reaches the parent through it.
            // Guard failures skip post_call.
            if call.function_id == crate::functions::SPAWN_ID && namespace == implicit {
                let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
                // Not held: no person approved it (a sub-agent in another
                // harness needs that where approval-gate runs,
                // `delegation::admit`).
                let (mut data, child) = match boxed(|| {
                    crate::subagent::spawn_from_turn(deps, &record, &call.id, &eff_args, false)
                })
                .await
                {
                    Ok(child) => (crate::subagent::spawned_result(&child), Some(child)),
                    Err(data) => (data, None),
                };
                let mut spawn_annotations = pre_ann;
                crate::reconcile::settle_result(
                    deps,
                    &cfg,
                    &mut data,
                    &mut spawn_annotations,
                    reconciled.as_ref().map(|r| r.changes.as_slice()),
                    &namespace,
                    &call.function_id,
                    call_args,
                    crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
                )
                .await;
                append_function_result(
                    &session,
                    &record,
                    call,
                    &data,
                    &entry_id,
                    &origin_with(&record.turn_id, &spawn_annotations),
                )
                .await?;
                call::apply_contract_updates_after_append(
                    &mut record.function_contract_ledger,
                    &call.id,
                    Vec::new(),
                );
                // Done immediately, but the child ids stay on the checkpoint:
                // they feed `harness::status` children and the stop cascade.
                // The reuse marker keeps re-tasks out of the separate
                // session-creation count used by the fan-out guard.
                record.calls.insert(
                    call.id.clone(),
                    CallCheckpoint {
                        state: CallState::Done,
                        function_id: Some(call.function_id.clone()),
                        entry_id: Some(entry_id),
                        child_session_id: child.as_ref().map(|c| c.session_id.clone()),
                        child_turn_id: child.as_ref().map(|c| c.turn_id.clone()),
                        child_session_reused: child.as_ref().is_some_and(|c| c.reused),
                        held_by: None,
                        held_arguments: None,
                        reconciled: None,
                        pending_timeout_ms: None,
                        pending_at: None,
                        namespace: call.namespace.clone(),
                    },
                );
                crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                continue;
            }

            // An edit to a file the session read checks it first (chat-ux
            // W2.2): a change is told to the model at the next step.
            if namespace == implicit && call.function_id == "coder::update-file" {
                crate::file_ledger::check_before_edit(deps, &session, &record, &eff_args).await;
            }

            // Checkpoint dispatched before invoking the (at-most-once) target.
            record.calls.insert(
                call.id.clone(),
                CallCheckpoint {
                    state: CallState::Dispatched,
                    function_id: Some(call.function_id.clone()),
                    entry_id: None,
                    child_session_id: None,
                    child_turn_id: None,
                    child_session_reused: false,
                    held_by: None,
                    held_arguments: None,
                    reconciled: None,
                    pending_timeout_ms: None,
                    pending_at: None,
                    namespace: call.namespace.clone(),
                },
            );
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;

            // Single invocation chokepoint: subscription control calls are
            // intercepted (trusted session injected); everything else invokes the
            // target. Then the post_call chain runs over the result.
            //
            let raw = match invoke_unless_stopped(deps, &engine, &policy, &record, call, &eff_args)
                .await
            {
                Some(raw) => raw,
                None => {
                    append_stopped(&session, &mut record, call).await?;
                    record.abort = true;
                    return Box::pin(finalize_cancelled(deps, &session, &mut record, "cancelled"))
                        .await;
                }
            };
            let info_raw = (call.function_id == "engine::functions::info").then(|| raw.clone());
            let post_outcome = deps
                .hooks
                .run_post_call(
                    deps,
                    &record,
                    payload.step,
                    &call.id,
                    &call.function_id,
                    &namespace,
                    &eff_args,
                    raw,
                )
                .await;
            let mut annotations = pre_ann;
            let (data, post_ann, moved_root) = match post_outcome {
                crate::hooks::runner::PostCallOutcome::Result {
                    result,
                    annotations,
                    fs_scope_root,
                } => (result, annotations, fs_scope_root),
                crate::hooks::runner::PostCallOutcome::Hold {
                    held_by,
                    annotations: _,
                } => {
                    let info = call::PendingInfo {
                        pending_timeout_ms: None,
                        held_by: Some(held_by),
                        // A post-call release re-invokes the target: keep
                        // the fully pre-mutated args, not the model originals.
                        held_arguments: Some(eff_args.clone()),
                        reconciled: reconciled.as_ref().map(|r| r.changes.clone()),
                        child_session_id: None,
                        child_turn_id: None,
                    };
                    checkpoint_pending(&mut record, &call.id, call, &info);
                    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
                    continue;
                }
            };
            for (k, v) in post_ann {
                annotations.insert(k, v);
            }
            let (mut data, contract_updates) = match info_raw {
                Some(raw) => call::prepare_info_result(
                    &call.id,
                    &eff_args,
                    &data,
                    &record.function_contract_ledger,
                    raw == data,
                ),
                None => (data, Vec::new()),
            };
            // The breaker digests the target's own result, before the harness
            // adds its reconciliation note or schema diagnosis.
            if let Some(key) = &failure_key {
                call::note_call_result(&mut record.failed_calls, key, &data);
            }
            crate::reconcile::settle_result(
                deps,
                &cfg,
                &mut data,
                &mut annotations,
                reconciled.as_ref().map(|r| r.changes.as_slice()),
                &namespace,
                &call.function_id,
                call_args,
                crate::reconcile::contract_in_context(&record, &namespace, &call.function_id),
            )
            .await;
            let moved_from = adopt_moved_root(&mut record, &mut data, moved_root);
            if moved_from.is_some() {
                filesystem_root = record.options.filesystem_root().map(str::to_string);
            }
            let entry_origin = origin_with(&record.turn_id, &annotations);
            let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
            append_function_result(&session, &record, call, &data, &entry_id, &entry_origin)
                .await?;
            if namespace == implicit {
                crate::file_ledger::record_result(
                    deps,
                    &record.session_id,
                    &call.function_id,
                    &eff_args,
                    &data,
                    &entry_id,
                    filesystem_root.as_deref(),
                )
                .await;
            }
            call::apply_contract_updates_after_append(
                &mut record.function_contract_ledger,
                &call.id,
                contract_updates,
            );
            mark_done(&mut record, &call.id, &entry_id);
            crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
            if let Some(from) = moved_from {
                mirror_moved_root(&session, &record, &from).await;
            }
        }
    }

    // If any call deferred, the turn parks: no re-enqueue while the deferred
    // work runs (harness.md, deferred calls).
    let has_pending = record.calls.values().any(|c| c.state == CallState::Pending);
    if has_pending {
        record.status = TurnStatus::AwaitingFunctions;
        record.updated_at = AgentMessage::now_ms();
        crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms).await?;
        crate::session_status::write_phase(deps, &record, crate::session_status::PARKED_PHASE)
            .await;
        return Ok(TurnStepResult {
            session_id: record.session_id.clone(),
            status: TurnStatus::AwaitingFunctions,
            next_step: None,
            skipped: false,
        });
    }

    // submit_result is terminal: dispatched calls already landed above; now
    // the harness consumes the submit_result (validate + record + finalise).
    if let Some(submit) = submit_call {
        return boxed(|| handle_submit(deps, &session, &mut record, &strategy, submit)).await;
    }

    // With dispatched calls and no submit_result, re-enqueue so the model
    // reacts to the results — unless the step showed a harness::ask card:
    // then the turn ends on the question and the answer arrives as the
    // user's next message. A user message already waiting (steering) needs
    // the model, so that step advances as usual. Steering is only read when
    // an ask was accepted, so ordinary function steps pay no extra reads.
    if !dispatch_calls.is_empty() {
        let asked_this_step = ask_accepted_this_step(&record);
        let steering = asked_this_step
            && (has_user_after_watermark(&session, &record).await?
                || has_queued(deps, &record).await?);
        if ends_after_ask(asked_this_step, submit_call.is_some(), steering) {
            return Box::pin(finalize_with_contract(
                deps,
                &session,
                &mut record,
                &strategy,
                &outcome.message,
            ))
            .await;
        }
        // Like a text-only step: a waiting user message goes to the model, and
        // the step cap does not apply. A failed write's error stays in its
        // result for the next turn: re-asking would only draw a second answer.
        if ends_on_reply
            && !(has_user_after_watermark(&session, &record).await?
                || has_queued(deps, &record).await?)
        {
            return Box::pin(finalize_with_contract(
                deps,
                &session,
                &mut record,
                &strategy,
                &outcome.message,
            ))
            .await;
        }
        return advance(deps, &mut record).await;
    }

    // No function calls: steering check, then finalise per the contract.
    if has_user_after_watermark(&session, &record).await? || has_queued(deps, &record).await? {
        // The next step answers the new message, not the kept reply.
        record.kept_reply = None;
        return advance(deps, &mut record).await;
    }

    // A reply cut before any call or text decided nothing: go on, a bounded
    // number of times in a row. The JSON contracts already retry it.
    if cut_before_reply
        && matches!(strategy, crate::contract::OutputStrategy::Text)
        && record.length_cuts < MAX_LENGTH_CUTS
    {
        record.length_cuts += 1;
        // A notice, not a user message: it is no steering and keeps the kept reply.
        // shortcut: a crash before `advance` can leave the note before a regenerated call, as the other nudges can; fix them together if seen.
        session
            .append_custom(
                &record.session_id,
                crate::window::MODEL_NOTICE,
                crate::window::notice_data(
                    LENGTH_CUT_NOTICE_KIND,
                    &notice_message(LENGTH_CUT_NOTICE.to_string()),
                ),
                &ids::length_cut_entry_id(&record.turn_id, record.step),
                Some(&origin(&record.turn_id)),
            )
            .await?;
        return advance(deps, &mut record).await;
    }

    Box::pin(finalize_with_contract(
        deps,
        &session,
        &mut record,
        &strategy,
        &outcome.message,
    ))
    .await
}

/// Answer one in-turn `harness::set-description` for the turn's own session:
/// read the conversation, decide, and write with one `session::patch-meta`.
async fn set_description_result(
    session: &SessionClient,
    session_id: &str,
    args: &Value,
) -> call::ResultData {
    let current = match session.summary(session_id).await {
        Ok(Some(current)) => current,
        Ok(None) => {
            return crate::description::write_failed(&HarnessError::Dependency(format!(
                "session {session_id} does not exist"
            )));
        }
        Err(error) => return crate::description::write_failed(&error),
    };
    match crate::description::decide(args, &current, AgentMessage::now_ms()) {
        crate::description::Decision::Answer(response) => crate::description::result(&response),
        crate::description::Decision::Write { patch, response } => {
            match session.patch_meta(session_id, &patch).await {
                Ok(_) => crate::description::result(&response),
                Err(error) => crate::description::write_failed(&error),
            }
        }
    }
}

/// Answer one in-turn `harness::todo` for the turn's own session: decide,
/// then store the list with the session's finished lists carried over (the
/// key is cleared when nothing is left). Every failure is the model's to
/// read, never the step's.
async fn todo_result(
    iii: &IIIClient,
    session_id: &str,
    args: &Value,
    timeout_ms: u64,
) -> call::ResultData {
    let list = match crate::todo::decide(args, AgentMessage::now_ms()) {
        Ok(list) => list,
        Err(reason) => return crate::todo::refused(&reason),
    };
    // Never write over a row that could not be read: it may hold finished lists.
    let prev = match crate::todo::get(iii, session_id, timeout_ms).await {
        Ok(prev) => prev,
        Err(error) => return crate::todo::write_failed(&error),
    };
    let stored = match crate::todo::carry(prev, list.clone()) {
        Some(row) => crate::todo::put(iii, session_id, &row, timeout_ms).await,
        None => crate::todo::delete(iii, session_id, timeout_ms).await,
    };
    match stored {
        Ok(()) => crate::todo::result(&list),
        Err(error) => crate::todo::write_failed(&error),
    }
}

/// Answer one in-turn `harness::agent::extend`: decide against the turn's
/// options, resolve the profile under the session's current policy without
/// the contracts it already preloads, and add it to `options`, which the
/// caller persists. A resolution failure is the model's to read.
async fn agent_extend_result(
    deps: &Deps,
    cfg: &crate::config::WorkerConfig,
    options: &mut crate::types::turn::TurnOptions,
    args: &Value,
) -> call::ResultData {
    use crate::agent_extend::{Decision, apply, decide, refused, result};
    let profile = match decide(options, args) {
        Decision::Refuse(reason) => return refused(&reason),
        Decision::Answer(response) => return result(&response),
        Decision::Resolve(profile) => profile,
    };
    let policy = CompiledPolicy::from(options.functions.as_ref());
    match crate::agents::resolve_extension(
        deps,
        cfg,
        &profile,
        &policy,
        options.preloaded_contracts.as_ref(),
        options.skill_context.is_some(),
    )
    .await
    {
        Ok(extension) => result(&apply(options, &extension)),
        Err(error) => refused(&error.to_string()),
    }
}

/// The refusal of a call to an id no namespace registers, answered before any
/// pre_call hook so no approval gate holds a call that can never run. The
/// snapshot can lag a fresh registration, so its "absent" only triggers one
/// live lookup in `namespace` and only the engine's own `not_found` refuses:
/// an unseeded snapshot, a failed lookup or any other answer lets the call go
/// on as before, and so does an id another namespace registers (the engine's
/// own miss names where it is). The harness's own controls are never judged.
async fn unregistered_refusal(
    deps: &Deps,
    engine: &crate::clients::EngineClient,
    policy: &CompiledPolicy,
    function_id: &str,
    namespace: &str,
) -> Option<call::ResultData> {
    if crate::functions::observe::is_harness_control(function_id)
        || !deps.function_known_absent(function_id).await
        || !engine.function_not_found(namespace, function_id).await
    {
        return None;
    }
    let functions = deps.functions().await;
    let did_you_mean = call::closest_permitted(namespace, function_id, policy, &functions);
    Some(call::unregistered_result(
        function_id,
        namespace,
        did_you_mean.as_deref(),
    ))
}

/// Decide one in-turn `harness::ask` against the record's per-step markers
/// and record the outcome on the record, which the caller persists. Every
/// decided ask, accepted or refused, uses up the step's one ask
/// (`ask_seen_step`), so the model always sees the first refusal instead of
/// having a second ask accepted over it. Only an accepted ask sets
/// `ask_step`, the marker that ends the turn on the question.
fn gate_ask(
    record: &mut TurnRecord,
    has_output_contract: bool,
    args: &Value,
) -> Result<crate::ask::AskRequest, String> {
    let already_asked = record.ask_seen_step == Some(record.step);
    let decision = crate::ask::decide(record.depth, has_output_contract, already_asked, args);
    record.ask_seen_step = Some(record.step);
    if decision.is_ok() {
        record.ask_step = Some(record.step);
    }
    decision
}

/// [`gate_ask`] for a private form, which `secrets` still has to take: the
/// marker that ends the turn is set only on one the person sees.
async fn ask_privately(
    deps: &Deps,
    record: &mut TurnRecord,
    has_output_contract: bool,
    args: &Value,
    commands: bool,
) -> Result<call::ResultData, HarnessError> {
    if let Err(message) = crate::private_form::gate(record, has_output_contract) {
        return Ok(crate::ask::refused(message));
    }
    let shown = crate::private_form::open(deps, record, args, commands).await?;
    if crate::private_form::is_shown(&shown) {
        record.ask_step = Some(record.step);
    }
    Ok(shown)
}

/// Whether this step accepted a `harness::ask`, or a private form: what ends
/// the turn on the question.
fn ask_accepted_this_step(record: &TurnRecord) -> bool {
    record.ask_step == Some(record.step)
}

/// Whether a step that accepted a `harness::ask` ends the turn on the
/// question without another model call: only when no submit_result closes
/// the step and no user message is waiting (steering needs the model).
fn ends_after_ask(asked_this_step: bool, has_submit: bool, steering: bool) -> bool {
    asked_this_step && !has_submit && !steering
}

fn turn_step_matches(
    record_turn_id: &str,
    record_step: u64,
    payload_turn_id: &str,
    payload_step: u64,
) -> bool {
    record_turn_id == payload_turn_id && payload_step == record_step
}

/// Whether model-visible messages are parked in the session's queue
/// (harness.md § Concurrency & steering), held ones aside
/// ([`crate::held_queue`]) and what a turn can't read ([`crate::stands_alone`]). Custom-role rows never reach the model context, so a custom-only queue must not steer — a re-generate over
/// an assistant-tailed context is a guaranteed provider prefill rejection.
/// The finalize drain still delivers them to the transcript.
async fn has_queued(deps: &Deps, record: &TurnRecord) -> Result<bool, HarnessError> {
    Ok(readable_queue(deps, &record.session_id)
        .await?
        .iter()
        .any(|r| !matches!(r.message, AgentMessage::Custom(_))))
}

/// How many of these parked rows are MODEL-VISIBLE (non-custom). Custom-role
/// rows are transcript-only status notices that never enter the model context,
/// so they neither steer a live turn (`has_queued`) nor, at finalize, warrant
/// starting a fresh one — a re-generate over an assistant-tailed context is a
/// guaranteed provider prefill rejection. A parked notification arrives as a
/// user-role message, so it counts.
fn count_model_visible(rows: &[crate::state::QueuedMessage]) -> usize {
    rows.iter()
        .filter(|r| !matches!(r.message, AgentMessage::Custom(_)))
        .count()
}

/// Ends the session's running turn, its reply written.
#[cfg(test)]
pub(crate) async fn end_turn(deps: &Deps, session_id: &str) {
    let _guard = deps.locks.guard(session_id).await;
    let stored = crate::state::get_turn(&deps.iii, session_id, 1000).await;
    let mut record = stored.unwrap().unwrap();
    let session = deps.session().await;
    Box::pin(finalize_completed(deps, &session, &mut record, None))
        .await
        .unwrap();
}

/// [`drain_rows`], returning how many drained rows were MODEL-VISIBLE.
#[cfg(test)]
pub(crate) async fn drain_queued(
    deps: &Deps,
    session: &SessionClient,
    session_id: &str,
) -> Result<usize, HarnessError> {
    let mut rows = Vec::new();
    boxed(|| drain_rows(deps, session, session_id, "t", None, &mut rows)).await?;
    Ok(count_model_visible(&rows))
}

/// Drain the session's message queue into the transcript in arrival order
/// (held rows stay, [`crate::held_queue`], and those from one that stands alone on,
/// [`crate::stands_alone`]), pushing each row onto `delivered` once it is in the transcript — on error
/// it still holds the rows that reached the transcript before the failure.
///
/// Recheck each listed row under the same guard as console edits. A
/// restart before append leaves the row queued. A restart after append
/// but before deletion retries with the same idempotent entry id.
/// `turn_id` is the turn that takes them. When it was stopped and nothing
/// follows it, `dropped_before` says when: what came before is not answered.
async fn drain_rows(
    deps: &Deps,
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
    dropped_before: Option<i64>,
    delivered: &mut Vec<crate::state::QueuedMessage>,
) -> Result<(), HarnessError> {
    let rows = readable_queue(deps, session_id).await?;
    drain_these(
        deps,
        session,
        session_id,
        turn_id,
        dropped_before,
        rows,
        delivered,
    )
    .await
}

/// The session's queue up to a message that stands alone, in arrival order.
async fn readable_queue(
    deps: &Deps,
    session_id: &str,
) -> Result<Vec<crate::state::QueuedMessage>, HarnessError> {
    let cfg = deps.cfg().await;
    let rows = crate::state::list_queued(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    Ok(crate::stands_alone::readable(rows))
}

/// Whether the reply `own` is finished and a message stands below it: a restart cut the
/// turn's end after that took the queue into the chat. Written again, the reply would
/// answer that message from above it, so the next step does.
fn answered_before_the_last_message(entries: &[LoadedEntry], own: &str) -> bool {
    let Some(at) = entries.iter().position(|entry| entry.entry_id == own) else {
        return false;
    };
    let finished = matches!(&entries[at].message, Some(AgentMessage::Assistant(reply))
        if !reply.streaming
            && !reply.content.iter().any(|block| matches!(block, ContentBlock::FunctionCall { .. })));
    finished
        && entries[at + 1..]
            .iter()
            .any(|entry| matches!(entry.message, Some(AgentMessage::User(_))))
}

/// Those of the queued `rows` that this step reads. One that runs again (a restart in the
/// middle of its reply) writes where the first try began, above what is appended now: the
/// answer would stand over its question. So it takes only what is in the chat already, its
/// removal from the queue lost with the restart; the next step or the end of the turn
/// takes the rest.
async fn rows_for_step(
    session: &SessionClient,
    record: &TurnRecord,
    step: u64,
    rows: Vec<crate::state::QueuedMessage>,
) -> Result<Vec<crate::state::QueuedMessage>, HarnessError> {
    let own_reply = ids::assistant_entry_id(&record.turn_id, step);
    if rows.is_empty() || session.revision(&record.session_id, &own_reply).await? == 0 {
        return Ok(rows);
    }
    let mut there = Vec::new();
    for row in rows {
        if session.revision(&record.session_id, &row.entry_id).await? > 0 {
            there.push(row);
        }
    }
    Ok(there)
}

/// How often a row that was edited since it was read is read again before the drain
/// stops at it.
const DRAIN_TRIES: usize = 3;

/// [`drain_rows`] for `rows` alone, as they were read. One edited or moved since is read
/// again, and those left go in the order of now. They wait for the next drain when that
/// does not settle.
pub(crate) fn drain_these<'a>(
    deps: &'a Deps,
    session: &'a SessionClient,
    session_id: &'a str,
    turn_id: &'a str,
    dropped_before: Option<i64>,
    rows: Vec<crate::state::QueuedMessage>,
    delivered: &'a mut Vec<crate::state::QueuedMessage>,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        let cfg = deps.cfg().await;
        let mut left = std::collections::VecDeque::from(rows);
        let mut moves = 0;
        'rows: while let Some(mut row) = left.pop_front() {
            let mut tries = 0;
            let _guard = loop {
                let claimed =
                    crate::state::claim_queued(&deps.iii, &row, cfg.session_timeout_ms).await?;
                if let Some(guard) = claimed {
                    break guard;
                }
                let now = crate::state::queued_now(&deps.iii, &row, cfg.session_timeout_ms).await?;
                // Taken out or held meanwhile.
                let Some(now) = now.filter(|now| !now.held) else {
                    continue 'rows;
                };
                if now.queued_at != row.queued_at {
                    moves += 1;
                    if moves == DRAIN_TRIES {
                        return Ok(());
                    }
                    left.push_front(now);
                    let mut fresh = readable_queue(deps, session_id).await?;
                    fresh.retain(|row| left.iter().any(|was| was.id == row.id));
                    left = fresh.into();
                    continue 'rows;
                }
                tries += 1;
                // Edited into one that stands alone: no turn reads past it.
                if now.alone.is_some() || tries == DRAIN_TRIES {
                    return Ok(());
                }
                row = now;
            };
            session
                .append_from(
                    session_id,
                    &row.message,
                    Some(&row.entry_id),
                    None,
                    row.origin.as_ref(),
                    row.sender.as_ref(),
                )
                .await?;
            // The retry of a dropped message whose send nobody confirmed is what
            // gets it an answer: its key stays unknown.
            if dropped_before.is_none_or(|at| row.written_at >= Some(at)) {
                // A card takes a tap, never a voice.
                let person = row.written_at.is_some() && row.voice.is_none();
                let send = IdemRecord::of(session_id, turn_id, &row.entry_id, &row.message, person);
                crate::state::note_sends(&deps.iii, &[send], cfg.session_timeout_ms).await;
            }
            // Retry a transient cleanup failure before letting console edits
            // see an already delivered row. Deleting the same key is idempotent.
            let delete = || {
                crate::state::delete_queued(&deps.iii, session_id, &row.id, cfg.session_timeout_ms)
            };
            let deleted = match delete().await {
                Ok(()) => Ok(()),
                Err(error) => {
                    tracing::warn!(%session_id, %error, "retrying queued message deletion after append");
                    delete().await
                }
            };
            delivered.push(row);
            deleted?;
        }
        Ok(())
    })
}

/// Note on `record` what a drain delivered: the observers that fired
/// ([`crate::bindings::note_fired_observer`]), when a person last wrote and
/// that they speak. True when something was new.
fn note_delivered(record: &mut TurnRecord, rows: &[crate::state::QueuedMessage]) -> bool {
    // What was sent before a stop is over with it.
    let counts = |row: &&crate::state::QueuedMessage| {
        record.stopped_at.is_none() || row.written_at >= record.stopped_at
    };
    // As it was queued: delivered twice, a message asks for nothing anew.
    let asked_at = (rows.iter().filter(counts))
        .filter_map(crate::state::QueuedMessage::carry_on_asked_at)
        .max();
    let somebodys = |row: &crate::state::QueuedMessage| row.written_at.is_some() && !row.carry_on;
    let asked_now = rows.iter().filter(counts).any(somebodys);
    record.asked_now |= asked_now;
    note_written(record, rows)
        | crate::side_chat::voice::mark_delivered(&mut record.options, rows)
        | record.options.carry_on_with(asked_at)
        | rows.iter().fold(false, |new, row| {
            crate::bindings::note_fired_observer(record, &row.entry_id, row.origin.as_ref()) | new
        })
}

fn note_written(record: &mut TurnRecord, rows: &[crate::state::QueuedMessage]) -> bool {
    let written_at = rows.iter().filter_map(|row| row.written_at).max();
    let new = written_at > record.written_at;
    record.written_at = record.written_at.max(written_at);
    new
}

/// Which reading of the queue at a turn's end it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sweep {
    /// Before the turn is stored as over.
    First,
    /// Right after that, for what came in between.
    Second,
    /// For a turn after the one that ended, with nothing of it.
    OwnTurn,
}

/// Finalize drain: a message that parked after the loop's last in-step queue
/// check still lands in the transcript here. Returns `true` when it delivered a
/// MODEL-VISIBLE message — the signal that the finalizing turn must reseed
/// (via [`reseed_after_finalize_drain`]) so something reacts to it. Without the
/// reseed a parked notification sits unread with no turn to process it, which
/// strands an autonomous run that ended its turn expecting the fire to notify it.
/// Never blocks the finalise.
async fn drain_queued_best_effort(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    failure: Option<FailureInfo<'_>>,
    sweep: Sweep,
) -> bool {
    let mut rows = Vec::new();
    let dropped_before = record.stopped_at.filter(|_| !record.written_after_stop());
    let drained = boxed(|| {
        drain_rows(
            deps,
            session,
            &record.session_id,
            &record.turn_id,
            dropped_before,
            &mut rows,
        )
    })
    .await;
    // What the turn answered already asked nothing of the one these start. A second
    // sweep adds to the first, and before a turn of their own the record says whether a
    // person let them go ([`alone::start_waiting`]).
    let unanswered = sweep != Sweep::OwnTurn && (failure.is_some() || record.continues);
    record.asked_now &= unanswered || sweep != Sweep::First;
    // Nor did a stopped one, whose message is not carried on. What came after the stop
    // says so itself.
    let stopped = record.stopped_at.is_some() && sweep == Sweep::First;
    record.options.carry_on &= !stopped && (rows.is_empty() || unanswered);
    record.options.news &= record.options.carry_on;
    note_delivered(record, &rows);
    if sweep == Sweep::OwnTurn {
        // Whatever Stop came before: they go on because the person let them.
        record.options.carry_on_only_for(&rows);
        record.asked_now |= rows
            .iter()
            .any(|row| row.written_at.is_some() && !row.carry_on);
        // Another model can have been picked for it since the queue was read.
        if let Some(picks) = rows.first().and_then(|row| row.picks.as_ref()) {
            picks.put_model(&mut record.options);
        }
    }
    // Nobody sits in front of a turn that only news starts.
    let news = |row: &crate::state::QueuedMessage| {
        row.channel == Some(crate::functions::send::DeliveryChannel::Notification)
    };
    if !unanswered
        && !rows.is_empty()
        && rows.iter().all(news)
        && boxed(|| crate::limit_wait::may_wait(deps, &record.session_id)).await
    {
        let came_at = rows.iter().map(|row| row.queued_at).max();
        record.options.carry_on_news(came_at.unwrap_or_default());
    }
    if let Err(error) = drained {
        tracing::warn!(session_id = %record.session_id, %error, "finalize queue drain failed");
        // Only the last append may still be queued. Give it one turn,
        // even if it arrived while step zero or enqueue was failing.
        // Stop only a repeat startup failure on the same retained row.
        if let Some(last) = rows.last()
            && !matches!(last.message, AgentMessage::Custom(_))
        {
            let timeout = deps.cfg().await.session_timeout_ms;
            if !matches!(
                crate::state::claim_queued(&deps.iii, last, timeout).await,
                Ok(None)
            ) {
                let repeated = record.reseed_queue_id.as_ref() == Some(&last.id);
                record.reseed_queue_id = Some(last.id.clone());
                if repeated
                    && record.step == 0
                    && failure.is_some_and(|f| {
                        f.code == INTERNAL_FAILURE.code || f.code == ENQUEUE_FAILURE.code
                    })
                {
                    rows.pop();
                }
            }
        }
    }
    count_model_visible(&rows) > 0
}

/// Seed a fresh turn after a finalize drain delivered a model-visible message
/// with no turn to react to it. Reuses the finalized turn's frozen options
/// (model / provider / dispatch policy / prompt) and last-acked registry
/// generation so the reseeded turn keeps the agent's capabilities — the same
/// outcome an external `harness::send` produces against a now-terminal session.
///
/// MUST be called AFTER the terminal `put_turn`: the turn slot is keyed per
/// session, so seeding before the finalize write would be clobbered by it. The
/// caller gates on the drain actually delivering a row, so a redelivered
/// finalize (queue at-least-once) drains nothing and does not double-seed; a
/// concurrent external send racing the same slot is resolved by `run_step`'s
/// stale-turn guard, exactly as two racing sends already are.
async fn reseed_after_finalize_drain(
    deps: &Deps,
    record: &mut TurnRecord,
) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    if record.queue_next {
        if record.asked_now {
            // For the message of the turn that ended, not for the next one.
            record.asked_now = false;
            crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
        }
        return alone::go_on(deps, record).await;
    }
    // Carry the finalized turn's lineage onto the reseeded one: it is the same
    // session continuing, so its depth still counts against the spawn budget
    // and its console nesting must not flatten.
    let lineage = crate::functions::send::TurnLineage::continuing(record);
    if let Err(e) = crate::functions::send::seed_new(
        deps,
        &cfg,
        &record.session_id,
        record.options.clone(),
        Some(&*record),
        crate::functions::send::Opening {
            written_at: record.written_at,
            asked_now: record.asked_now,
            ..Default::default()
        },
        &lineage,
    )
    .await
    {
        tracing::warn!(
            session_id = %record.session_id,
            error = %e,
            "reseed after finalize drain failed; a parked notification may be stranded",
        );
        return settle_unreseeded(deps, record, cfg.session_timeout_ms).await;
    }
    Ok(())
}

/// No reseeded turn replaces this record, so the terminal decision its
/// finalize deferred is this turn's to make: drop `continues` and complete it
/// again. Skipped once a reseeded record replaced it (a reseed whose first
/// enqueue failed has finalized that turn itself). A failed read or write is
/// the caller's to retry: the stored record still awaits a step, for the
/// reseed or for this completion.
async fn settle_unreseeded(
    deps: &Deps,
    record: &mut TurnRecord,
    timeout_ms: u64,
) -> Result<(), HarnessError> {
    match crate::state::get_turn_unhydrated(&deps.iii, &record.session_id, timeout_ms).await? {
        Some(current) if current.turn_id == record.turn_id => {}
        _ => return Ok(()),
    }
    record.continues = false;
    record.owes_completion = true;
    let terminal = turn_is_terminal(deps, record).await;
    let failed = record.status == TurnStatus::Failed;
    let status = match record.status {
        TurnStatus::Failed => "failed",
        TurnStatus::Cancelled => "cancelled",
        _ => "completed",
    };
    record.exchange_finished = terminal;
    // Written before the completion: the orphan redrive reseeds a stored
    // `continues`, which must not happen after a terminal completion.
    crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
    // The turn that never came may be noted as a try of the limit. Not when a fresh session
    // came instead: that ended the wait, and its chat stands at no limit.
    let before_line = failed
        && crate::fresh::is_before_line(deps, &record.session_id, record.created_at)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(session_id = %record.session_id, %error, "could not read whether a fresh session followed the failed turn");
                false
            });
    if failed && !before_line {
        boxed(|| crate::limit_wait::turn_ended(deps, record)).await;
    }
    crate::hooks::recall::finish_extraction(deps, record, terminal).await;
    let error = record.result_error.as_deref().filter(|_| failed);
    let waits =
        crate::limit_wait::waiting_after(deps, &record.session_id, &record.turn_id, record.status)
            .await;
    deps.events
        .emit_completed(
            &record.session_id,
            &record.turn_id,
            status,
            record.result.as_ref(),
            error,
            error,
            record.parent.as_ref(),
            record.display_parent_session_id.as_deref(),
            terminal,
            record.context_snapshot.as_ref(),
            crate::ask_store::open_count(deps, &record.session_id).await?,
            record.account.as_ref(),
            waits,
            record.stopped_by.as_ref(),
        )
        .await;
    crate::child_report::on_completed(deps, record, terminal, status);
    // A failed write leaves the marker: the completion can repeat, never be lost.
    record.owes_completion = false;
    crate::state::put_turn(&deps.iii, record, timeout_ms).await
}

/// Consume a `submit_result` call: validate its arguments against the
/// contract, record the result, and finalise — or nudge a retry.
async fn handle_submit(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    strategy: &crate::contract::OutputStrategy,
    submit: &policy::PlannedCall,
) -> Result<TurnStepResult, HarnessError> {
    let value = submit.arguments.clone();
    let validation = crate::contract::validate_json(&value, strategy.schema());
    // Close the consumed call in the transcript FIRST: an assistant
    // `function_call` with no `function_result` leaves the persisted history
    // malformed, and the next STEERED turn's provider request then aborts
    // mid-stream ("stream ended without a terminal frame" — reproduced on
    // two providers, repro session steer-repro-1). Deterministic entry id →
    // idempotent under step redelivery.
    let (text, is_error) = match &validation {
        Ok(()) => ("result recorded".to_string(), false),
        Err(msg) => (msg.clone(), true),
    };
    let data = crate::call::ResultData {
        content: vec![ContentBlock::text(text)],
        is_error,
        details: Value::Null,
    };
    let entry_id = ids::function_result_entry_id(&record.turn_id, &submit.id);
    append_function_result(
        session,
        record,
        submit,
        &data,
        &entry_id,
        &origin(&record.turn_id),
    )
    .await?;
    call::apply_contract_updates_after_append(
        &mut record.function_contract_ledger,
        &submit.id,
        Vec::new(),
    );
    match validation {
        Ok(()) => complete_validated(deps, session, record, value).await,
        Err(msg) => retry_or_giveup(deps, session, record, &msg, value).await,
    }
}

/// Contract-valid result → run the `post_turn` hook chain (validators
/// observing `harness::hook::on-post-turn` through `harness::observe`)
/// before finalising; a deny re-prompts through the same retry budget as a
/// schema failure.
async fn complete_validated(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    value: Value,
) -> Result<TurnStepResult, HarnessError> {
    match boxed(|| deps.hooks.run_post_turn(deps, record, record.step, &value)).await {
        // Both tails contain large async states. Inlining them propagates
        // through the output-contract and dispatch futures, exhausting the
        // SDK thread's debug stack when completion reads or resolves a parent.
        Ok(()) => Box::pin(finalize_completed(deps, session, record, Some(value))).await,
        Err(deny) => {
            boxed(|| retry_or_giveup_with(deps, session, record, &deny.reason, value, deny.prompt))
                .await
        }
    }
}

/// Finalise per the output contract when the model stopped without a function
/// call (text result, provider-native JSON, or a missing submit_result).
fn finalize_with_contract(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    strategy: &crate::contract::OutputStrategy,
    message: &AssistantMessage,
) -> impl Future<Output = Result<TurnStepResult, HarnessError>> + Send {
    boxed(|| finalize_with_contract_unboxed(deps, session, record, strategy, message))
}

async fn finalize_with_contract_unboxed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    strategy: &crate::contract::OutputStrategy,
    message: &AssistantMessage,
) -> Result<TurnStepResult, HarnessError> {
    let mut text = ContentBlock::join_text(&message.content);
    // `take` clears the kept reply even when this step has text.
    if let Some(kept) = record.kept_reply.take()
        && text.trim().is_empty()
    {
        text = kept;
    }
    match strategy {
        crate::contract::OutputStrategy::Text => {
            complete_validated(deps, session, record, json!(text)).await
        }
        crate::contract::OutputStrategy::ProviderNativeJson { schema } => {
            match crate::contract::parse_json_text(&text) {
                Ok(value) => match crate::contract::validate_json(&value, Some(schema)) {
                    Ok(()) => complete_validated(deps, session, record, value).await,
                    Err(msg) => retry_or_giveup(deps, session, record, &msg, json!(text)).await,
                },
                Err(msg) => retry_or_giveup(deps, session, record, &msg, json!(text)).await,
            }
        }
        crate::contract::OutputStrategy::SubmitResultJson { .. } => {
            let msg = "this turn must produce its result by calling submit_result; \
                       no submit_result call was made"
                .to_string();
            retry_or_giveup(deps, session, record, &msg, json!(text)).await
        }
    }
}

/// Nudge a validation retry (bounded by `max_validation_retries`); after the
/// budget, finalise `completed` with `result_error` and the best-effort
/// result.
async fn retry_or_giveup(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    error: &str,
    fallback_result: Value,
) -> Result<TurnStepResult, HarnessError> {
    retry_or_giveup_with(deps, session, record, error, fallback_result, None).await
}

/// `nudge_override`: a custom corrective prompt (a post-turn binding's
/// `retry_prompt`) sent verbatim instead of the generic wrapper. `error`
/// still names the real reason for logs and the giveup failure record.
async fn retry_or_giveup_with(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    error: &str,
    fallback_result: Value,
    nudge_override: Option<String>,
) -> Result<TurnStepResult, HarnessError> {
    if record.validation_retries < record.options.max_validation_retries {
        let attempt = record.validation_retries + 1;
        let nudge = AgentMessage::user_text(nudge_override.unwrap_or_else(|| {
            format!(
                "Your previous result was not accepted: {error}. Please provide a corrected \
                 result that satisfies the required output contract."
            )
        }));
        // `validation: true` marks the entry as a validation nudge so the
        // console renders it as machine-authored (like notification/spawn
        // origins) instead of a human-typed message.
        let _ = session
            .append(
                &record.session_id,
                &nudge,
                Some(&ids::validation_nudge_entry_id(&record.turn_id, attempt)),
                None,
                Some(&json!({ "turn_id": record.turn_id, "validation": true })),
            )
            .await?;
        record.validation_retries = attempt;
        advance(deps, record).await
    } else {
        record.result = Some(fallback_result);
        finalize_failed(
            deps,
            session,
            record,
            error,
            FailureInfo {
                code: "harness.output_contract_invalid",
                phase: "output_validation",
                retryable: false,
                kind: None,
                detail: None,
                provider: None,
                model: None,
                limit: None,
            },
        )
        .await
    }
}

/// Persist the advanced step and re-enqueue the next `harness::turn`.
pub(crate) fn advance(
    deps: &Deps,
    record: &mut TurnRecord,
) -> impl Future<Output = Result<TurnStepResult, HarnessError>> + Send {
    boxed(|| advance_unboxed(deps, record))
}

async fn advance_unboxed(
    deps: &Deps,
    record: &mut TurnRecord,
) -> Result<TurnStepResult, HarnessError> {
    persist_next_step(deps, record).await?;
    // Stays up through the enqueue retries and the queue wait.
    crate::session_status::write_phase(deps, record, "queueing next step").await;
    enqueue_step(
        &deps.iii,
        &record.session_id,
        &record.turn_id,
        record.step,
        record.message_preview.as_deref(),
        record.depth,
    )
    .await?;
    Ok(TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Running,
        next_step: Some(record.step),
        skipped: false,
    })
}

async fn persist_next_step(deps: &Deps, record: &mut TurnRecord) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    record.step += 1;
    record.status = TurnStatus::Running;
    record.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await
}

/// A completing turn is terminal unless its session is still observing (an
/// active one-shot observer that notifies it): the wiring turn of a one-way
/// run ends while observing `turn_complete` and completes non-terminally; the
/// final compose turn (notification consumed, nothing observed again) is
/// terminal.
/// Consumers finalize a logical exchange only on `terminal: true`.
async fn turn_is_terminal(deps: &Deps, record: &TurnRecord) -> bool {
    if matches!(
        crate::functions::delete_session_tree::guard_owner(deps, &record.session_id).await,
        Ok(Some(_))
    ) {
        return true;
    }
    !crate::bindings::session_observing(deps, record).await
}

/// After the terminal `Completed` write, a failed deletion-guard lookup must
/// not abort the step: that would skip parent resolution and the queue drain,
/// and a redelivered step is acked as stale. Fail closed instead, resolving
/// the parent as cancelled exactly as for a subtree being deleted.
fn parent_resolution_is_cancelled(
    session_id: &str,
    lookup: Result<Option<String>, crate::error::HarnessError>,
) -> bool {
    match lookup {
        Ok(owner) => owner.is_some(),
        Err(error) => {
            tracing::warn!(
                session_id,
                %error,
                "deletion guard lookup failed after completion; resolving the parent as cancelled"
            );
            true
        }
    }
}

fn finalize_completed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    result: Option<Value>,
) -> impl Future<Output = Result<TurnStepResult, HarnessError>> + Send {
    boxed(|| finalize_completed_unboxed(deps, session, record, result))
}

async fn finalize_completed_unboxed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    result: Option<Value>,
) -> Result<TurnStepResult, HarnessError> {
    if deps.cancels.is_fired(&record.turn_id)
        || crate::functions::delete_session_tree::guard_owner(deps, &record.session_id)
            .await?
            .is_some()
    {
        return Box::pin(finalize_cancelled(
            deps,
            session,
            record,
            "cancelled by user",
        ))
        .await;
    }
    // Autocompact at the end of the turn (D158), before the first drain: the
    // record stays `running` while it summarises, so a send queues and runs
    // after it; the refreshed snapshot rides on-turn-completed. A Stop
    // abandons the summary and the turn still completes.
    boxed(|| crate::autocompact::at_turn_end(deps, session, record)).await;
    record.status = TurnStatus::Completed;
    // An answer got through: the chat stands at no usage limit any more, and
    // what waited for that is drained with the rest.
    boxed(|| crate::limit_wait::turn_ended(deps, record)).await;
    let mut drained_message =
        drain_queued_best_effort(deps, session, record, None, Sweep::First).await;
    record.queue_next = !drained_message && alone::follows(deps, record).await;
    drained_message |= record.queue_next;
    let cfg = deps.cfg().await;
    record.result = result.clone();
    record.result_error = None;
    record.updated_at = AgentMessage::now_ms();
    record.slim_finished();
    record.continues = drained_message;
    crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    deps.cancels.clear(&record.turn_id);
    // Second sweep, right AFTER the terminal write, pairing with `try_enqueue`'s
    // post-enqueue recheck: a send whose recheck still saw `Running` must have
    // enqueued before the terminal write landed, so this sweep collects its
    // row; a recheck that sees the terminal record seeds its own turn. Without
    // it, a row enqueued between the first drain and the terminal write would
    // strand — queued against a turn that will never drain again. It runs
    // before the completion event so `terminal` and `continues` count its row.
    let late = drain_queued_best_effort(deps, session, record, None, Sweep::Second).await;
    // Written also when the first sweep had it continue: this one may have brought what
    // the next turn goes by.
    if late {
        record.continues = true;
        record.queue_next = false;
        // Best effort: failing the step here would skip the reseed below.
        if let Err(error) = crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await
        {
            tracing::warn!(session_id = %record.session_id, %error, "could not mark the finished turn as continuing");
        }
    }
    let drained_message = drained_message || late;
    // A side chat's summary turn (chat-projects §2.2): its reply joins
    // `side_chat_summaries` before clients hear the turn completed.
    crate::side_chat::record_summary_reply(session, record).await;
    // One decision for the proof and the event: an observer can retire in between.
    let terminal = !drained_message && turn_is_terminal(deps, record).await;
    if terminal {
        // Stored before the event: a stop's closer must not complete this exchange again.
        record.exchange_finished = true;
        if let Err(error) = crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await
        {
            tracing::warn!(session_id = %record.session_id, %error, "could not mark the finished turn's exchange as over");
        }
    }
    crate::hooks::recall::finish_extraction(deps, record, terminal).await;
    crate::session_status::project(session, record).await;
    // Before the event: a failed ask read below must not strand the parent until the report's deadline.
    crate::child_report::on_completed(deps, record, terminal, "completed");
    deps.events
        .emit_completed(
            &record.session_id,
            &record.turn_id,
            "completed",
            result.as_ref(),
            None,
            None,
            record.parent.as_ref(),
            record.display_parent_session_id.as_deref(),
            terminal,
            record.context_snapshot.as_ref(),
            crate::ask_store::open_count(deps, &record.session_id).await?,
            record.account.as_ref(),
            None,
            record.stopped_by.as_ref(),
        )
        .await;
    // An exhausted step cap is reported as its own outcome: `completed` alone
    // would hide the one ending that looks like success and is not.
    let outcome = match record.stop_reason.as_deref() {
        Some("max_turns") => "max_turns",
        _ => "completed",
    };
    crate::usage_report::report(deps, record, outcome, None).await;
    // A conversation's first turn names it (chat-ux W3.3), in the background;
    // the first terminal turn after its subagents refreshes the description.
    crate::titles::after_turn(deps, record, terminal);
    // Sub-agent turns resolve the parent's pending call with their result.
    if let Some(parent) = record.parent.clone() {
        if parent_resolution_is_cancelled(
            &record.session_id,
            crate::functions::delete_session_tree::guard_owner(deps, &record.session_id).await,
        ) {
            crate::deferred::resolve_parent(
                deps,
                &parent,
                "cancelled",
                None,
                Some("cancelled by user"),
            )
            .await;
        } else {
            crate::deferred::resolve_parent(deps, &parent, "completed", result.as_ref(), None)
                .await;
        }
    }
    // A message parked during this turn's final step was just drained to the
    // transcript with no turn to react to it; seed one now (after the terminal
    // write above, or it would clobber the fresh turn's slot). It stays after
    // the projection and the completion event: seeded earlier, the new turn's
    // first step (on another instance) could write `working` and emit its
    // `on-turn-started` before this turn's `done` and `on-turn-completed`.
    if drained_message {
        // Best effort: the turn is already final. The record keeps `continues`
        // or the owed completion, so the orphan redrive retries a failed settle.
        if let Err(error) = reseed_after_finalize_drain(deps, record).await {
            tracing::warn!(session_id = %record.session_id, %error, "could not settle a finished turn whose reseed failed");
            crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
        }
    }
    Ok(TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Completed,
        next_step: None,
        skipped: false,
    })
}

#[derive(Debug, PartialEq, Eq)]
struct FailurePresentation {
    summary: String,
    next_actions: Vec<&'static str>,
}

/// The usage limit this turn would surely run into, when nobody sits in front of its
/// message: it waits for that one without asking the provider.
pub(crate) async fn known_limit(deps: &Deps, record: &TurnRecord) -> Option<ErrorDetails> {
    let session_id = &record.session_id;
    if record.asked_now
        || !record.options.carry_on
        || crate::limit_wait::consults(deps, session_id).await
    {
        return None;
    }
    let ran = crate::limit_wait::CheckRequest {
        provider: record.options.provider.clone(),
        model: Some(record.options.model.clone()),
        account: record.account.as_ref().map(|account| account.id.clone()),
        ..Default::default()
    };
    let limit = crate::limit_wait::known_limit(deps, session_id, ran).await?;
    // Somebody wrote since this step read the queue: held for that limit, they would wait
    // behind what nobody sits in front of.
    let queued = readable_queue(deps, session_id).await.unwrap_or_default();
    let somebodys = |row: &crate::state::QueuedMessage| row.written_at.is_some() && !row.carry_on;
    (!queued.iter().any(somebodys)).then_some(limit)
}

/// The failure for an assembly overflow: [`UNKNOWN_MODEL_FAILURE`] only when
/// the router catalog confirms it does not list the turn's model. A lookup
/// that fails keeps [`CONTEXT_OVERFLOW_FAILURE`].
async fn overflow_failure(deps: &Deps, record: &TurnRecord) -> FailureInfo<'static> {
    let listed = deps
        .router()
        .await
        .model_listed(record.options.provider.as_deref(), &record.options.model)
        .await;
    match listed {
        Some(false) => UNKNOWN_MODEL_FAILURE,
        _ => CONTEXT_OVERFLOW_FAILURE,
    }
}

fn failure_class(failure: FailureInfo<'_>) -> &'static str {
    if failure.code == UNKNOWN_MODEL_FAILURE.code {
        return "llm.unknown_model";
    }
    match failure.kind {
        Some(ErrorKind::AuthExpired) => "llm.auth_expired",
        Some(ErrorKind::RateLimited) => "llm.rate_limited",
        Some(ErrorKind::ContextOverflow) => "llm.context_overflow",
        Some(ErrorKind::Transient) => "llm.transient",
        Some(ErrorKind::Permanent) => "llm.permanent",
        None if failure.retryable => "llm.transient",
        None => "llm.unknown",
    }
}

fn failure_presentation(public_message: &str, failure: FailureInfo<'_>) -> FailurePresentation {
    let (summary, next_actions): (&str, &[&str]) = match failure.code {
        "router/not_configured" => (
            "The selected provider is not configured.",
            &[
                "Open LLM Router settings and complete the provider setup.",
                "Retry the turn after the provider is configured.",
            ],
        ),
        "router/provider_unavailable" => (
            "The selected provider is temporarily unavailable.",
            &[
                "Retry the turn in a moment.",
                "Choose another available provider or model.",
            ],
        ),
        "router/unknown_provider" => (
            "The selected provider is no longer registered.",
            &["Refresh the model list and choose another provider."],
        ),
        "router/no_provider_for_model" => (
            "No configured provider can serve the selected model.",
            &[
                "Choose another model.",
                "Configure a provider that supports this model.",
            ],
        ),
        "router/ambiguous_model" => (
            "The selected model is available from multiple providers.",
            &["Choose a provider explicitly, then try again."],
        ),
        "router/invalid_request" => (
            "The model request is invalid.",
            &["Review the request fields, then try again."],
        ),
        "router/structured_output_unsupported" => (
            "The selected model does not support structured output.",
            &[
                "Choose another model.",
                "Disable structured output, then try again.",
            ],
        ),
        "router/request_in_progress" => (
            "A request with the same ID is already in progress.",
            &["Wait for the active request to finish, then try again."],
        ),
        "router/capacity_exceeded" => (
            "The provider is busy right now.",
            &[
                "Wait a moment, then retry the turn.",
                "Choose another available provider or model.",
            ],
        ),
        "router/stream_setup_failed" => (
            "The response stream could not be started.",
            &["Retry the turn in a moment."],
        ),
        "router/stream_idle_timeout" => (
            "The provider stopped responding before the answer completed.",
            &["Retry the turn to continue."],
        ),
        "router/stream_incomplete" => (
            "The provider disconnected before completing the response.",
            &["Retry the turn to continue."],
        ),
        "router/stream_timeout" => (
            "The response ran past the LLM Router stream time limit.",
            &[
                "Raise the stream timeout (stream_timeout_ms) in LLM Router settings, and keep the Harness router timeout (router_timeout_ms) above it.",
                "Lower the thinking level (reasoning effort) or split the task, then retry the turn.",
            ],
        ),
        "router/provider_auth_expired" => (
            "The provider authentication needs attention.",
            &[
                "Update the provider credentials in LLM Router settings.",
                "Retry the turn after the credentials are updated.",
            ],
        ),
        "router/provider_rate_limited" => (
            "The provider is busy right now.",
            &["Wait a moment, then retry the turn."],
        ),
        "harness.unknown_model" => (
            "The selected model is not in the model catalog.",
            &[
                "Choose another model.",
                "Check the model id, or configure a provider that serves it.",
            ],
        ),
        "harness.context_overflow" => (
            "The conversation could not be compacted to fit the selected model.",
            &[
                "Switch back to a model with a larger context window and compact the conversation before switching again.",
                "Shorten the input or start a new conversation.",
            ],
        ),
        "router/context_overflow" => (
            "The conversation is too large for the selected model.",
            &[
                "Compact or shorten the conversation.",
                "Choose a model with a larger context window.",
            ],
        ),
        "router/provider_transient" => (
            "The provider temporarily failed while generating a response.",
            &["Retry the turn in a moment."],
        ),
        "router/provider_rejected" => (
            "The provider rejected this request.",
            &["Review the selected model and provider settings, then try again."],
        ),
        crate::accounts::USAGE_LIMIT_CODE
            if public_message == crate::accounts::KNOWN_LIMIT_MESSAGE =>
        {
            (
                crate::accounts::KNOWN_LIMIT_MESSAGE,
                &[
                    "The turn starts by itself then.",
                    "Or retry it to ask the provider now.",
                ],
            )
        }
        // Another provider's plan (Antigravity's, say) has no accounts to move to.
        crate::accounts::USAGE_LIMIT_CODE
            if failure
                .provider
                .is_some_and(|provider| provider != crate::accounts::PROVIDER) =>
        {
            (
                "The provider's plan reached its usage limit.",
                &[
                    "Wait until the limit resets, then retry the turn.",
                    "Or choose a model from another provider.",
                ],
            )
        }
        crate::accounts::USAGE_LIMIT_CODE => (
            "This Claude Code account reached its usage limit.",
            &[
                "Continue on another Claude Code account.",
                "Or wait until the limit resets, then retry the turn.",
            ],
        ),
        crate::accounts::ACCOUNTS_UNAVAILABLE_CODE => (
            "The Claude Code accounts could not be read.",
            &[
                "Check that the tmux worker is running and the projects file is readable.",
                "Then retry the turn.",
            ],
        ),
        crate::accounts::UNKNOWN_ACCOUNT_CODE => (
            "The Claude Code account this conversation runs on no longer exists.",
            &[
                "Choose another account for the conversation or its project.",
                "Then retry the turn.",
            ],
        ),
        _ => match failure.kind {
            Some(ErrorKind::AuthExpired) => (
                "The provider authentication needs attention.",
                &["Update the provider credentials, then try again."],
            ),
            Some(ErrorKind::RateLimited) => (
                "The provider is busy right now.",
                &["Wait a moment, then retry the turn."],
            ),
            Some(ErrorKind::ContextOverflow) => (
                "The conversation is too large for the selected model.",
                &[
                    "Compact or shorten the conversation.",
                    "Choose a model with a larger context window.",
                ],
            ),
            Some(ErrorKind::Transient) => (
                "The provider temporarily failed while generating a response.",
                &["Retry the turn in a moment."],
            ),
            Some(ErrorKind::Permanent) => (
                "The provider rejected this request.",
                &["Review the selected model and provider settings, then try again."],
            ),
            None => (
                public_message,
                &[
                    "Inspect the failure details.",
                    "Retry only after correcting the dependency or request.",
                ],
            ),
        },
    };
    FailurePresentation {
        summary: summary.to_string(),
        next_actions: next_actions.to_vec(),
    }
}

/// The failure the record keeps: a usage limit, and a pin to a gone
/// account, name the account (contract D).
fn stored_failure(record: &TurnRecord, failure: FailureInfo<'_>) -> TurnFailure {
    let mut stored = failure.stored();
    if let Some(account) = record.account.as_ref()
        && (stored.details.is_some() || failure.code == UNKNOWN_ACCOUNT_FAILURE.code)
    {
        stored.details.get_or_insert_with(Default::default).account = Some(account.id.clone());
    }
    stored
}

/// End the session's turn: with an answer, or at its usage limit.
#[cfg(test)]
pub(crate) async fn end_turn_as(deps: &Deps, session_id: &str, at_limit: bool) {
    let mut record = crate::state::get_turn(&deps.iii, session_id, 1000)
        .await
        .unwrap()
        .unwrap();
    let session = deps.session().await;
    let ended = if at_limit {
        let limit = FailureInfo {
            code: crate::accounts::USAGE_LIMIT_CODE,
            ..INTERNAL_FAILURE
        };
        Box::pin(finalize_failed(deps, &session, &mut record, "limit", limit)).await
    } else {
        Box::pin(finalize_completed(deps, &session, &mut record, None)).await
    };
    ended.unwrap();
}

fn finalize_failed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    public_message: &str,
    failure: FailureInfo<'_>,
) -> impl Future<Output = Result<TurnStepResult, HarnessError>> + Send {
    boxed(|| finalize_failed_unboxed(deps, session, record, public_message, failure))
}

async fn finalize_failed_unboxed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    public_message: &str,
    failure: FailureInfo<'_>,
) -> Result<TurnStepResult, HarnessError> {
    crate::held_queue::hold_at_end(deps, record).await;
    // What failed it may be a worker's own words: they go into the record, the
    // event, the telemetry and the conversation.
    let id = record.session_id.clone();
    let agent = crate::private_form::Reader::agent(&id);
    let clean = |text: &str| crate::private_form::clean_text(deps, agent, text.to_owned());
    let public_message = &*clean(public_message).await;
    let detail = match failure.detail {
        Some(detail) => Some(clean(detail).await),
        None => None,
    };
    let failure = FailureInfo {
        detail: detail.as_deref(),
        ..failure
    };
    crate::limits::withdraw_cards(deps, record).await;
    record.status = TurnStatus::Failed;
    record.failure = Some(stored_failure(record, failure));
    let presentation = failure_presentation(public_message, failure);
    let summary = presentation.summary;
    // Before the wait is decided too: by it a limit that was known is told from a refusal.
    record.result_error = Some(summary.clone());
    record.updated_at = AgentMessage::now_ms();
    // Before the drain, the parent and the event: a chat that waits for its
    // usage limit keeps its queue, and its failure is not the end.
    let waits = boxed(|| crate::limit_wait::turn_ended(deps, record)).await;
    let mut drained_message =
        drain_queued_best_effort(deps, session, record, Some(failure), Sweep::First).await;
    record.queue_next = !drained_message && alone::follows(deps, record).await;
    drained_message |= record.queue_next;
    let cfg = deps.cfg().await;
    let detail = failure.detail.unwrap_or(public_message);
    let mut terminal = !drained_message && turn_is_terminal(deps, record).await;
    // It failed before the stop reached it.
    record.stopped_by = None;
    record.exchange_finished = terminal;
    record.continues = drained_message;
    record.updated_at = AgentMessage::now_ms();
    record_failure_telemetry(record, detail, failure);
    record.slim_finished();
    crate::state::put_terminal_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    // Second sweep, as in `finalize_completed`: right after the terminal write
    // and before the proof and the event, so both count a row enqueued between
    // the first drain and that write.
    if waits {
        crate::limit_wait::queue::hold(deps, &record.session_id).await;
    }
    let late = drain_queued_best_effort(deps, session, record, Some(failure), Sweep::Second).await;
    if late {
        terminal = false;
        record.exchange_finished = false;
        record.continues = true;
        record.queue_next = false;
        // Best effort: failing the step here would skip the reseed below.
        if let Err(error) = crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await
        {
            tracing::warn!(session_id = %record.session_id, %error, "could not mark the failed turn as continuing");
        }
    }
    let drained_message = drained_message || late;
    crate::hooks::recall::finish_extraction(deps, record, terminal).await;
    deps.cancels.clear(&record.turn_id);
    let mut entry = json!({
        "status": "error",
        "summary": summary,
        "reason": detail,
        "code": failure.code,
        "class": failure_class(failure),
        "message": public_message,
        "detail": detail,
        "provider": failure.provider.or(record.options.provider.as_deref()),
        "model": failure.model.unwrap_or(&record.options.model),
        "retryable": failure.retryable,
        "phase": failure.phase,
        "partial_result_available": record.result.is_some(),
        "recovery": {
            "attempted": record.transient_resumes,
            "max_attempts": record.options.max_transient_resumes,
            "outcome": if record.transient_resumes > 0 { "exhausted" } else { "not_attempted" },
        },
        "next_actions": presentation.next_actions,
        "artifacts": {
            "session_id": record.session_id,
            "turn_id": record.turn_id,
        },
        "timestamp": AgentMessage::now_ms(),
    });
    if let Some(details) = record
        .failure
        .as_ref()
        .and_then(|failure| failure.details.as_ref())
    {
        entry["details"] = json!(details);
    }
    let _ = session
        .append_custom(
            &record.session_id,
            "error",
            entry,
            &format!("e_{}_error", record.turn_id),
            Some(&origin(&record.turn_id)),
        )
        .await;
    crate::session_status::project(session, record).await;
    // Before the event: a failed ask read below must not strand the parent until the report's deadline.
    crate::child_report::on_completed(deps, record, terminal, "failed");
    let waits =
        crate::limit_wait::waiting_after(deps, &record.session_id, &record.turn_id, record.status)
            .await;
    deps.events
        .emit_completed(
            &record.session_id,
            &record.turn_id,
            "failed",
            record.result.as_ref(),
            Some(&summary),
            Some(&summary),
            record.parent.as_ref(),
            record.display_parent_session_id.as_deref(),
            terminal,
            record.context_snapshot.as_ref(),
            crate::ask_store::open_count(deps, &record.session_id).await?,
            record.account.as_ref(),
            waits,
            record.stopped_by.as_ref(),
        )
        .await;
    crate::usage_report::report(deps, record, "failed", Some(failure_class(failure))).await;
    if let Some(parent) = record.parent.clone() {
        // Settle any parked parent call. Spawns from a turn settled `Done` at spawn
        // time, so this usually no-ops; the child's end reaches its parent through
        // its child report (`child_report`), not here.
        crate::deferred::resolve_parent(
            deps,
            &parent,
            "failed",
            record.result.as_ref(),
            Some(&summary),
        )
        .await;
    }
    // As in `finalize_completed`: a message that parked during the failing
    // turn's final step is genuine new input (a notification, a steer) and
    // deserves a turn, the same as an external send arriving at a failed
    // session. Gated on the drain, so it cannot loop on the failure itself.
    if drained_message {
        // Best effort, as in `finalize_completed`.
        if let Err(error) = reseed_after_finalize_drain(deps, record).await {
            tracing::warn!(session_id = %record.session_id, %error, "could not settle a finished turn whose reseed failed");
            crate::inflight::suspect_unenqueued(&record.session_id, &record.turn_id, record.step);
        }
    }
    Ok(TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Failed,
        next_step: None,
        skipped: false,
    })
}

fn llm_failure_info<'a>(
    error: Option<&'a ChatError>,
    terminal_kind: Option<ErrorKind>,
    provider: Option<&'a str>,
    model: Option<&'a str>,
) -> FailureInfo<'a> {
    let kind = error.and_then(|error| error.kind).or(terminal_kind);
    let fallback_code = match kind {
        Some(ErrorKind::AuthExpired) => "llm.auth_expired",
        Some(ErrorKind::RateLimited) => "llm.rate_limited",
        Some(ErrorKind::ContextOverflow) => "llm.context_overflow",
        Some(ErrorKind::Transient) => "llm.transient",
        Some(ErrorKind::Permanent) => "llm.permanent",
        None => "llm.generation_failed",
    };
    // A usage limit stays `rate_limited` on the wire (D147), but no retry
    // can pass it before its reset: the transient resume skips it.
    let limit = ErrorDetails::usage_limit(error.and_then(|error| error.error_details.as_ref()));
    FailureInfo {
        code: if limit.is_some() {
            crate::accounts::USAGE_LIMIT_CODE
        } else {
            error
                .and_then(|error| error.code.as_deref())
                .filter(|code| !code.is_empty())
                .unwrap_or(fallback_code)
        },
        phase: "generation",
        retryable: limit.is_none()
            && error
                .and_then(|error| error.retryable)
                .unwrap_or_else(|| kind.is_some_and(ErrorKind::is_retryable)),
        kind,
        detail: error.and_then(|error| error.detail.as_deref()),
        provider,
        model,
        limit,
    }
}

/// The message that resumes a generation cut after streaming part of its
/// answer: the transient resume's, and `harness::retry`'s when the failed
/// turn left partial output.
pub(crate) fn resume_nudge(reason: &str) -> String {
    format!(
        "The provider/router ended transiently after streaming the previous partial \
         response: {reason}. Resume from the transcript and return the complete deliverable, \
         incorporating the previous partial even if it was already nearly complete. Do not \
         repeat function calls that already have successful results."
    )
}

/// Something the harness tells the agent of `turn_id` and no client shows.
pub(crate) async fn append_nudge(
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
    attempt: u32,
    text: String,
) -> Result<(), HarnessError> {
    session
        .append(
            session_id,
            &AgentMessage::user_text(text),
            Some(&ids::transient_resume_nudge_entry_id(turn_id, attempt)),
            None,
            Some(&json!({ "turn_id": turn_id, "resume": true })),
        )
        .await?;
    Ok(())
}

fn record_recovery_telemetry(record: &TurnRecord, reason: &str, attempt: u32) {
    let cx = Context::current();
    let span = cx.span();
    if !span.span_context().is_valid() {
        return;
    }
    span.set_attribute(KeyValue::new("iii.turn.recovery_attempt", attempt as i64));
    span.set_attribute(KeyValue::new(
        "iii.turn.recovery_max",
        record.options.max_transient_resumes as i64,
    ));
    span.set_attribute(KeyValue::new(
        "iii.turn.partial_result_available",
        record.result.is_some(),
    ));
    span.add_event(
        "harness.turn.recovery",
        vec![
            KeyValue::new("attempt", attempt as i64),
            KeyValue::new("max_attempts", record.options.max_transient_resumes as i64),
            KeyValue::new("reason", reason.to_string()),
        ],
    );
}

fn record_failure_telemetry(record: &TurnRecord, reason: &str, failure: FailureInfo<'_>) {
    let cx = Context::current();
    let span = cx.span();
    if !span.span_context().is_valid() {
        return;
    }
    span.set_attribute(KeyValue::new("error.type", failure.code.to_string()));
    span.set_attribute(KeyValue::new("error.message", reason.to_string()));
    span.set_attribute(KeyValue::new("iii.turn.failure_phase", failure.phase));
    span.set_attribute(KeyValue::new("iii.turn.retryable", failure.retryable));
    span.set_attribute(KeyValue::new(
        "iii.turn.partial_result_available",
        record.result.is_some(),
    ));
    span.set_attribute(KeyValue::new(
        "iii.turn.transient_resumes",
        record.transient_resumes as i64,
    ));
    span.set_attribute(KeyValue::new(
        "iii.turn.max_transient_resumes",
        record.options.max_transient_resumes as i64,
    ));
    span.set_attribute(KeyValue::new("iii.tag.outcome", "failed"));
    span.set_status(Status::error(reason.to_string()));
}

/// Keep a streamed partial available to failure observers without turning it
/// into a successful turn result. Text stays ergonomic; non-text blocks retain
/// their typed wire shape. Blank text alone is not a recoverable partial.
fn assistant_partial_result(message: &AssistantMessage) -> Option<Value> {
    if !message.has_content() {
        return None;
    }
    let text = ContentBlock::join_text(&message.content);
    if !text.trim().is_empty() {
        Some(json!(text))
    } else {
        serde_json::to_value(&message.content).ok()
    }
}

fn preserve_assistant_partial(current: &mut Option<Value>, message: &AssistantMessage) {
    if let Some(partial) = assistant_partial_result(message) {
        *current = Some(partial);
    }
}

/// The first step could not decide the turn's Claude Code account (tmux or
/// the projects could not be read): spend one transient resume and run the
/// first step again, after a pause. Nothing was generated, so the turn
/// starts over from the transcript as it is.
async fn retry_account_resolution(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    detail: &str,
) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let (attempt, entry) = spend_transient_resume(record);
    tracing::warn!(
        session_id = %record.session_id,
        turn_id = %record.turn_id,
        attempt,
        detail,
        "the turn's Claude Code account could not be decided; trying again"
    );
    record_recovery_telemetry(record, detail, attempt);
    let _ = session
        .append_custom(
            &record.session_id,
            "recovery",
            json!({
                "status": "recovering",
                "summary": format!(
                    "Reading the Claude Code accounts again ({attempt}/{}).",
                    record.options.max_transient_resumes
                ),
                "reason": crate::accounts::ACCOUNTS_UNAVAILABLE_MESSAGE,
                "detail": detail,
                "code": crate::accounts::ACCOUNTS_UNAVAILABLE_CODE,
                "phase": "pre_turn",
                "attempt": attempt,
                "max_attempts": record.options.max_transient_resumes,
                "partial_result_available": false,
                "timestamp": AgentMessage::now_ms(),
            }),
            &ids::transient_recovery_entry_id(&record.turn_id, entry, "recovering"),
            Some(&origin(&record.turn_id)),
        )
        .await;
    record.updated_at = AgentMessage::now_ms();
    crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    tokio::time::sleep(std::time::Duration::from_millis(
        ACCOUNT_RETRY_BACKOFF_MS * u64::from(attempt),
    ))
    .await;
    enqueue_step(
        &deps.iii,
        &record.session_id,
        &record.turn_id,
        record.step,
        record.message_preview.as_deref(),
        record.depth,
    )
    .await?;
    Ok(TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Running,
        next_step: Some(record.step),
        skipped: false,
    })
}

fn transient_resume_allowed(
    retryable: bool,
    resumes: u32,
    max_resumes: u32,
    turn_count: u32,
    max_turns: u32,
) -> bool {
    retryable && resumes < max_resumes && turn_count < max_turns
}

/// Spend one transient resume. Returns its attempt in the current streak (the
/// "(n/max)" users read) and its turn-wide number, which keys its transcript
/// entries: attempts restart after a success, entry ids must not.
pub(crate) fn spend_transient_resume(record: &mut TurnRecord) -> (u32, u32) {
    // A record from before the turn-wide count has spent at least its streak.
    let spent = record.transient_resumes_total.max(record.transient_resumes);
    record.transient_resumes += 1;
    record.transient_resumes_total = spent + 1;
    (record.transient_resumes, record.transient_resumes_total)
}

/// A generation succeeded: end the streak, so a later failure gets the whole
/// budget again. Returns the streak's last attempt and entry number, if any.
fn end_transient_streak(record: &mut TurnRecord) -> Option<(u32, u32)> {
    let attempt = std::mem::take(&mut record.transient_resumes);
    // A record from before the turn-wide count keeps what its streak spent.
    record.transient_resumes_total = record.transient_resumes_total.max(attempt);
    (attempt > 0).then_some((attempt, record.transient_resumes_total))
}

/// The pause before a streak's `attempt`th resume calls the provider again:
/// 2 s, 8 s, then 30 s. An overload outlasts an immediate retry, and the cap
/// keeps a stalled turn responsive and far inside the orphan re-drive window.
fn transient_resume_delay(attempt: u32) -> std::time::Duration {
    const FIRST_MS: u64 = 2_000;
    const MAX_MS: u64 = 30_000;
    let factor = 4u64.saturating_pow(attempt.saturating_sub(1));
    std::time::Duration::from_millis(FIRST_MS.saturating_mul(factor).min(MAX_MS))
}

/// Enqueue `record`'s persisted step after `delay` from a detached task, so the
/// wait holds no turn-queue slot, session lock or in-flight mark. A stop during
/// the wait finds the session idle and re-drives the step itself, which ends the
/// turn cancelled; this enqueue then arrives stale and is dropped. A crash
/// during the wait leaves a `Running` record for the orphan re-drive.
fn enqueue_step_after(
    deps: &Deps,
    record: &TurnRecord,
    delay: std::time::Duration,
) -> TurnStepResult {
    use iii_helpers::observability::opentelemetry::trace::FutureExt as _;
    let deps = deps.clone();
    let (session_id, turn_id, step, preview, depth) = (
        record.session_id.clone(),
        record.turn_id.clone(),
        record.step,
        record.message_preview.clone(),
        record.depth,
    );
    let wait = async move {
        pause_unless_stopped(&deps.cancels, &turn_id, delay).await;
        // A failed enqueue is already followed up (`suspect_unenqueued`).
        if let Err(error) = enqueue_step(
            &deps.iii,
            &session_id,
            &turn_id,
            step,
            preview.as_deref(),
            depth,
        )
        .await
        {
            tracing::warn!(%session_id, %turn_id, %error, "could not enqueue the resumed step");
        }
    };
    tokio::spawn(wait.with_context(Context::current()));
    TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Running,
        next_step: Some(record.step),
        skipped: false,
    }
}

/// Sleep `delay` unless the turn is stopped first. The cancel signal is
/// level-triggered, so a stop fired before the wait cuts it too.
async fn pause_unless_stopped(
    cancels: &crate::locks::TurnCancels,
    turn_id: &str,
    delay: std::time::Duration,
) {
    let mut stop = cancels.watch(turn_id);
    let _ = tokio::time::timeout(delay, stop.wait_for(|fired| *fired)).await;
}

pub(crate) fn finalize_cancelled(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    reason: &str,
) -> impl Future<Output = Result<TurnStepResult, HarnessError>> + Send {
    boxed(|| finalize_cancelled_unboxed(deps, session, record, reason))
}

async fn finalize_cancelled_unboxed(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    reason: &str,
) -> Result<TurnStepResult, HarnessError> {
    crate::limits::withdraw_cards(deps, record).await;
    let cfg = deps.cfg().await;
    // What waits from a client that shows held messages is held. Deliver any
    // other parked rows to the transcript but do NOT reseed for what
    // was there at the stop: the user stopped this turn, so it waits for the
    // next explicit send rather than auto-starting a turn they just cancelled.
    // So does a notification, whenever it came. A person's message that came
    // after the stop IS that next send, and gets the turn.
    let stopped_at = deps.cancels.stopped_at(&record.turn_id);
    record.stopped_at = record.stopped_at.max(stopped_at);
    if record.stopped_by.is_none() {
        // The stop signals the turn before it can write its record.
        record.stopped_by = deps.cancels.stopped_by(&record.turn_id);
    }
    let by = record.stopped_by.as_ref();
    let reason: &str = &crate::turn_stopped::reason(&record.session_id, by, reason);
    if record.stopped_at.is_none() {
        // Nothing says when it was asked for, as when the harness died before
        // it noted the stop: then what still waits is answered, and nothing
        // that the turn already took in.
        record.stopped_at = Some(record.written_at.unwrap_or_default() + 1);
    }
    // What stands alone, and what waits behind it, was for a session the person
    // has just stopped: it waits for them.
    if let Some(at) = record.stopped_at
        && let Err(error) = crate::held_queue::hold_alone(deps, &record.session_id, at).await
    {
        tracing::warn!(session_id = %record.session_id, %error, "could not hold what stands alone behind a stopped turn");
    }
    note_waiting(deps, record, cfg.session_timeout_ms).await;
    if record.written_after_stop() {
        // What the next turn answers comes after it.
        append_stopped_notice(session, record).await;
    }
    crate::held_queue::hold_at_end(deps, record).await;
    let drained = drain_queued_best_effort(deps, session, record, None, Sweep::First).await;
    // A stopped session's children are cancelled with it: no report is coming.
    boxed(|| crate::child_report::drop_own_reports(deps, &record.session_id)).await;
    record.status = TurnStatus::Cancelled;
    record.continues = answers_next(deps, record).await;
    record.queue_next = record.continues && !drained && alone::follows(deps, record).await;
    let mut terminal = !record.continues && turn_is_terminal(deps, record).await;
    record.exchange_finished = terminal;
    record.updated_at = AgentMessage::now_ms();
    record.slim_finished();
    crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    append_stopped_notice(session, record).await;
    // Second post-terminal sweep (see `finalize_completed`): a row enqueued
    // between the first drain and the terminal write still reaches the
    // transcript, and the same rule says whether it gets a turn.
    let late = drain_queued_best_effort(deps, session, record, None, Sweep::Second).await;
    if (!record.continues && answers_next(deps, record).await) || (late && record.queue_next) {
        record.continues = true;
        record.queue_next = false;
        terminal = false;
        record.exchange_finished = false;
        // Best effort, as in `finalize_completed`.
        if let Err(error) = crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await
        {
            tracing::warn!(session_id = %record.session_id, %error, "could not mark the stopped turn as continuing");
        }
    }
    // Whoever stops a chat does not want it to start by itself.
    boxed(|| crate::limit_wait::turn_ended(deps, record)).await;
    crate::hooks::recall::finish_extraction(deps, record, terminal).await;
    crate::session_status::project(session, record).await;
    deps.events
        .emit_completed(
            &record.session_id,
            &record.turn_id,
            "cancelled",
            None,
            None,
            Some(reason),
            record.parent.as_ref(),
            record.display_parent_session_id.as_deref(),
            terminal,
            record.context_snapshot.as_ref(),
            crate::ask_store::open_count(deps, &record.session_id).await?,
            record.account.as_ref(),
            None,
            record.stopped_by.as_ref(),
        )
        .await;
    crate::child_report::on_completed(deps, record, terminal, "cancelled");
    crate::usage_report::report(deps, record, "cancelled", None).await;
    if let Some(parent) = record.parent.clone() {
        crate::deferred::resolve_parent(deps, &parent, "cancelled", None, Some(reason)).await;
    }
    if record.continues {
        boxed(|| answer_after_stop(deps, record, cfg.session_timeout_ms)).await;
    }
    deps.cancels.clear(&record.turn_id);
    Ok(TurnStepResult {
        session_id: record.session_id.clone(),
        status: TurnStatus::Cancelled,
        next_step: None,
        skipped: false,
    })
}

/// Whether a stopped turn is followed by one of its own accord: a person wrote
/// after the stop, and the session is not being deleted.
async fn answers_next(deps: &Deps, record: &TurnRecord) -> bool {
    record.written_after_stop()
        && !matches!(
            crate::functions::delete_session_tree::guard_owner(deps, &record.session_id).await,
            Ok(Some(_))
        )
}

/// Note on `record` what a person wrote after its stop while that still waits
/// in the queue: the drain takes it off, and a process that dies between the
/// drain and the terminal write finds it here.
async fn note_waiting(deps: &Deps, record: &mut TurnRecord, timeout_ms: u64) {
    let noted = async {
        let rows = crate::stands_alone::list_due(deps, &record.session_id).await?;
        if note_written(record, &rows) && record.written_after_stop() {
            crate::state::put_turn(&deps.iii, record, timeout_ms).await?;
        }
        Ok::<(), HarnessError>(())
    }
    .await;
    if let Err(error) = noted {
        tracing::warn!(session_id = %record.session_id, %error, "could not note what waits for a stopped turn");
    }
}

/// Seed the turn of what a person wrote after the stop, unless they stopped
/// again since. Best effort: the turn is final, and its record keeps the
/// promise or the owed completion for the orphan redrive.
async fn answer_after_stop(deps: &Deps, record: &mut TurnRecord, timeout_ms: u64) {
    let stopped_at = deps.cancels.stopped_at(&record.turn_id);
    record.stopped_at = record.stopped_at.max(stopped_at);
    let done = if record.written_after_stop() {
        redeliver_finished(deps, record.clone(), timeout_ms).await
    } else {
        // Stopped a second time: the first one keeps its name.
        crate::functions::stop::cancel_continuation(deps, record, None, timeout_ms).await
    };
    if let Err(error) = done {
        tracing::warn!(session_id = %record.session_id, %error, "could not start the turn of a message sent after a stop");
    }
}

/// Durable stop marker: without it the transcript just ends mid-thought after a
/// reload. Deterministic id so the live `stop-reason` notice (translate.ts) dedupes
/// against this entry, mirroring `e_{turn}_error`.
async fn append_stopped_notice(session: &SessionClient, record: &TurnRecord) {
    let by = record.stopped_by.as_ref();
    let _ = session
        .append_custom(
            &record.session_id,
            "notice",
            crate::turn_stopped::notice(&record.session_id, by),
            &format!("e_{}_stopped", record.turn_id),
            Some(&origin(&record.turn_id)),
        )
        .await;
    crate::turn_stopped::append(session, &record.session_id, &record.turn_id, by).await;
}

/// End an exchange a stop reached while its session waited on observers, once the
/// last observer is gone without a delivery. Its turn completed `terminal: false`, leaving the
/// outcome to a later turn that will not come. A parked turn's output is only its
/// wiring, so it must not read as the session's result: it ends as cancelled. The
/// turn's usage and parent were settled when it finished.
///
/// The observer that led here is already gone, so no sweep comes back to this: a store
/// failure is retried in the background, leaving the caller free, and past that the
/// session stays as it was, logged.
pub(crate) async fn finish_stopped_exchange(deps: &Deps, session_id: &str, turn_id: &str) {
    const RETRY_DELAYS_S: [u64; 4] = [1, 2, 4, 8];
    let Err(error) = try_finish_stopped_exchange(deps, session_id, turn_id).await else {
        return;
    };
    tracing::warn!(session_id, turn_id, %error, "could not end a stopped exchange; retrying");
    let (deps, session_id, turn_id) = (deps.clone(), session_id.to_string(), turn_id.to_string());
    tokio::spawn(async move {
        for delay in RETRY_DELAYS_S {
            tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
            match try_finish_stopped_exchange(&deps, &session_id, &turn_id).await {
                Ok(()) => return,
                Err(error) => tracing::warn!(
                    session_id,
                    turn_id,
                    %error,
                    "could not end a stopped exchange"
                ),
            }
        }
    });
}

/// Under the session lock and on a fresh record: it waits out a turn finishing its
/// stop, leaves a turn started meanwhile alone, and only the first caller completes
/// the exchange. A failure can repeat the completion, never lose it: the event goes
/// first, because a waiter left without one stays stuck.
async fn try_finish_stopped_exchange(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
) -> Result<(), HarnessError> {
    let cfg = deps.cfg().await;
    let _guard = deps.locks.guard(session_id).await;
    let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, session_id, cfg.session_timeout_ms)
            .await?
            .filter(|record| {
                record.turn_id == turn_id
                    && record.status.is_terminal()
                    && !record.exchange_finished
            })
    else {
        return Ok(());
    };
    end_stopped_exchange(deps, &mut record).await.map(|_| ())
}

/// [`try_finish_stopped_exchange`] for a caller that holds the session lock and read
/// `record`, finished and not yet `exchange_finished`, under it. False while an
/// observer is left, with at most the owed-completion marker dropped: its going ends the
/// exchange.
pub(crate) async fn end_stopped_exchange(
    deps: &Deps,
    record: &mut TurnRecord,
) -> Result<bool, HarnessError> {
    let cfg = deps.cfg().await;
    let session = deps.session().await;
    let now = AgentMessage::now_ms();
    let observer_left = deps
        .bindings()
        .await
        .list_for_owner(&record.session_id)
        .await?
        .iter()
        .any(|binding| crate::bindings::is_active_observer(binding, now));
    if observer_left {
        // A stored marker would have the orphan redrive deliver the step every window.
        if record.owes_completion {
            record.owes_completion = false;
            crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
        }
        return Ok(false);
    }
    if record.status == TurnStatus::Completed {
        if !record.abort {
            // Parked on its sub-agents only: the stop dropped their reports
            // and had no turn to write on. The last Stop a compaction took
            // (`compaction_stopped`) was not about this.
            let spent = record.written_at.filter(|_| record.compaction_stopped);
            let since = spent.unwrap_or(record.created_at);
            let session_id = &record.session_id;
            record.stopped_by = deps.cancels.stopper_since(session_id, Some(since));
        }
        record.status = TurnStatus::Cancelled;
        record.updated_at = now;
        crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    }
    if record.status == TurnStatus::Cancelled {
        append_stopped_notice(&session, record).await;
        crate::session_status::project(&session, record).await;
    }
    let status = match record.status {
        TurnStatus::Failed => "failed",
        _ => "cancelled",
    };
    // A sub-agent was stopped, not this one: it may still carry on after its limit.
    let waits =
        crate::limit_wait::waiting_after(deps, &record.session_id, &record.turn_id, record.status)
            .await;
    let by = record.stopped_by.as_ref();
    let reason = crate::turn_stopped::reason(&record.session_id, by, "cancelled by user");
    deps.events
        .emit_completed(
            &record.session_id,
            &record.turn_id,
            status,
            None,
            record.result_error.as_deref(),
            Some(&reason),
            record.parent.as_ref(),
            record.display_parent_session_id.as_deref(),
            true,
            record.context_snapshot.as_ref(),
            crate::ask_store::open_count(deps, &record.session_id).await?,
            record.account.as_ref(),
            waits,
            record.stopped_by.as_ref(),
        )
        .await;
    crate::child_report::on_completed(deps, record, true, status);
    record.exchange_finished = true;
    record.owes_completion = false;
    crate::state::put_turn(&deps.iii, record, cfg.session_timeout_ms).await?;
    crate::hooks::recall::finish_extraction(deps, record, true).await;
    Ok(true)
}

/// The step of a turn could not be queued: nobody ran it.
pub(crate) const ENQUEUE_FAILED_CODE: &str = "harness.enqueue_failed";

const ENQUEUE_FAILURE: FailureInfo<'static> = FailureInfo {
    code: ENQUEUE_FAILED_CODE,
    phase: "scheduling",
    retryable: true,
    kind: None,
    detail: None,
    provider: None,
    model: None,
    limit: None,
};

/// Finalise a freshly seeded turn whose first step could not be enqueued.
/// The caller holds the session's delivery lock (or runs inside a finalize
/// that does), so this does not take it. Best effort: a finalize error is
/// logged and the orphan sweep remains the backstop.
pub(crate) async fn fail_unenqueued_turn(
    deps: &Deps,
    record: &mut TurnRecord,
    error: &HarnessError,
) {
    // The send fails with it: made again, it is new.
    record.sends.clear();
    let session = deps.session().await;
    let message = format!("could not schedule the turn: {error}");
    if let Err(e) = finalize_failed(deps, &session, record, &message, ENQUEUE_FAILURE).await {
        tracing::warn!(
            session_id = %record.session_id,
            turn_id = %record.turn_id,
            error = %e,
            "failed to finalize a turn whose first step could not be enqueued"
        );
    }
}

/// Finalise a turn as failed after an unexpected step error (harness.md §
/// `harness::turn` failure handling). Idempotent: a terminal turn is left
/// untouched.
pub async fn fail_turn(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    reason: &str,
) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let session = deps.session().await;
    // Serialize with stop/resolve/sweep like every other turn-record writer
    // (locks.rs). Safe: the only caller runs after run_step returned, so its
    // guard is gone. Lock-free, this finalize could interleave with
    // harness::stop's under-lock "stopping" ack and strand the session status.
    let _guard = deps.locks.guard(session_id).await;
    // Unhydrated: finalizing reads no prompt text, and a lost prompt body is
    // the step error this most often finalizes.
    let record =
        crate::state::get_turn_unhydrated(&deps.iii, session_id, cfg.session_timeout_ms).await?;
    match record {
        Some(mut rec) if rec.turn_id == turn_id && !rec.status.is_terminal() => {
            finalize_failed(deps, &session, &mut rec, reason, INTERNAL_FAILURE).await
        }
        _ => Ok(skipped(session_id)),
    }
}

fn skipped(session_id: &str) -> TurnStepResult {
    TurnStepResult {
        session_id: session_id.to_string(),
        status: TurnStatus::Running,
        next_step: None,
        skipped: true,
    }
}

fn checkpoint_pending(
    record: &mut TurnRecord,
    call_id: &str,
    call: &policy::PlannedCall,
    info: &call::PendingInfo,
) {
    record.calls.insert(
        call_id.to_string(),
        CallCheckpoint {
            state: CallState::Pending,
            function_id: Some(call.function_id.clone()),
            entry_id: None,
            child_session_id: info.child_session_id.clone(),
            child_turn_id: info.child_turn_id.clone(),
            child_session_reused: false,
            held_by: info.held_by.clone(),
            held_arguments: info.held_arguments.clone(),
            reconciled: info.reconciled.clone(),
            pending_timeout_ms: info.pending_timeout_ms,
            pending_at: Some(AgentMessage::now_ms()),
            namespace: call.namespace.clone(),
        },
    );
}

fn mark_done(record: &mut TurnRecord, call_id: &str, entry_id: &str) {
    record.calls.insert(
        call_id.to_string(),
        CallCheckpoint {
            state: CallState::Done,
            function_id: record
                .calls
                .get(call_id)
                .and_then(|c| c.function_id.clone()),
            entry_id: Some(entry_id.to_string()),
            child_session_id: None,
            child_turn_id: None,
            child_session_reused: false,
            held_by: None,
            held_arguments: None,
            reconciled: None,
            pending_timeout_ms: None,
            pending_at: None,
            namespace: record.calls.get(call_id).and_then(|c| c.namespace.clone()),
        },
    );
}

fn record_entry_id(record: &TurnRecord, call_id: &str) -> String {
    ids::function_result_entry_id(&record.turn_id, call_id)
}

fn append_function_result(
    session: &SessionClient,
    record: &TurnRecord,
    call: &policy::PlannedCall,
    data: &call::ResultData,
    entry_id: &str,
    origin: &Value,
) -> impl Future<Output = Result<(), HarnessError>> + Send {
    boxed(|| append_function_result_unboxed(session, record, call, data, entry_id, origin))
}

async fn append_function_result_unboxed(
    session: &SessionClient,
    record: &TurnRecord,
    call: &policy::PlannedCall,
    data: &call::ResultData,
    entry_id: &str,
    origin: &Value,
) -> Result<(), HarnessError> {
    let data = crate::side_chat::consult::mask::result(record, data.clone());
    let message = AgentMessage::FunctionResult(crate::types::message::FunctionResultMessage {
        role: crate::types::message::FunctionResultRoleTag::FunctionResult,
        function_call_id: call.id.clone(),
        function_id: call.function_id.clone(),
        content: data.content,
        details: data.details,
        is_error: data.is_error,
        timestamp: AgentMessage::now_ms(),
    });
    // The engine can reconnect this worker before session-manager has replayed
    // `session::append`. Keep the per-session step lock while the dependency
    // catches up: this append is idempotent on `entry_id`, and retaining the
    // lock prevents a restart-redelivered copy of the same step from
    // regenerating against the still-dispatched call checkpoint.
    const ATTEMPTS: u32 = 10;
    const BACKOFF_MS: u64 = 250;
    for attempt in 1..=ATTEMPTS {
        match session
            .append(
                &record.session_id,
                &message,
                Some(entry_id),
                None,
                Some(origin),
            )
            .await
        {
            Ok(_) => return Ok(()),
            Err(error) if attempt < ATTEMPTS && retryable_function_result_append_error(&error) => {
                tracing::warn!(
                    session_id = %record.session_id,
                    turn_id = %record.turn_id,
                    call_id = %call.id,
                    attempt,
                    error = %error,
                    "function result append raced dependency registration; retrying"
                );
                tokio::time::sleep(std::time::Duration::from_millis(BACKOFF_MS)).await;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("bounded function result append loop always returns")
}

fn retryable_function_result_append_error(error: &HarnessError) -> bool {
    // A timed-out append is retried too: the append is idempotent on
    // `entry_id`, and a slow session store (cold replay of a large transcript)
    // is a dependency catching up, not a broken turn — one timeout finalised a
    // live turn as failed with no retry (Linkly Ch. 7, MOT-4718).
    dependency_catching_up(error, "session::append:")
}

/// Whether the call `error` names by its `prefix` failed because its worker is
/// not registered yet, not connected, slow, or went away during the call (the
/// engine answers `invocation_stopped`).
fn dependency_catching_up(error: &HarnessError, prefix: &str) -> bool {
    let HarnessError::Dependency(message) = error else {
        return false;
    };
    let message = message.to_ascii_lowercase();
    message.starts_with(prefix)
        && (message.contains("function_not_found")
            || message.contains("invocation_stopped")
            || message.contains("not connected")
            || message.contains("timed out"))
}

fn interrupted_result() -> call::ResultData {
    call::ResultData {
        content: vec![ContentBlock::text(
            "interrupted: executed at most once, result unknown (restart during execution)"
                .to_string(),
        )],
        is_error: true,
        details: json!({ "error": "interrupted" }),
    }
}

/// The result of a call `harness::stop` cut off before its target returned.
/// The engine cannot reach the worker running it, so the text tells the model
/// the effects are unknown, not undone.
fn stopped_result(call: &policy::PlannedCall) -> call::ResultData {
    let msg = format!(
        "{} was stopped by the user before it returned. Its result was discarded and it may \
         still be running on its worker: do not assume it completed, and do not assume its \
         side effects were undone.",
        call.function_id
    );
    call::ResultData {
        content: vec![ContentBlock::text(msg.clone())],
        is_error: true,
        details: json!({ "error": "cancelled", "cancelled_by": "user", "message": msg }),
    }
}

/// Record a call `harness::stop` cut off: its result says so, and it is done.
pub(crate) async fn append_stopped(
    session: &SessionClient,
    record: &mut TurnRecord,
    call: &policy::PlannedCall,
) -> Result<(), HarnessError> {
    append_unreturned(session, record, call, stopped_result(call)).await?;
    let entry_id = record_entry_id(record, &call.id);
    mark_done(record, &call.id, &entry_id);
    Ok(())
}

/// Invoke a call's target for a caller that holds the session's lock, unless
/// `harness::stop` fires first (`None`).
///
/// An engine dispatch is raced against the stop: a target that never returns
/// would otherwise hold the session lock `harness::stop` waits on until the
/// dispatch timeout. Interceptions are short and not drop-safe, so they run
/// uninterrupted. Boxed: a call can release another one, so the future holds
/// itself.
pub(crate) fn invoke_unless_stopped<'a>(
    deps: &'a Deps,
    engine: &'a crate::clients::EngineClient,
    policy: &'a policy::CompiledPolicy,
    record: &'a TurnRecord,
    call: &'a policy::PlannedCall,
    arguments: &'a Value,
) -> futures_util::future::BoxFuture<'a, Option<call::ResultData>> {
    Box::pin(async move {
        use crate::functions::observe;
        let implicit = crate::clients::engine::resolve_namespace(&call.function_id, None);
        let namespace =
            crate::clients::engine::resolve_namespace(&call.function_id, call.namespace.as_deref());
        if namespace == implicit
            && observe::is_locally_intercepted(
                &call.function_id,
                arguments,
                &record.session_id,
                true,
            )
        {
            let raw = boxed(|| {
                observe::invoke(
                    deps,
                    engine,
                    policy,
                    &call.function_id,
                    call.namespace.as_deref(),
                    arguments,
                    &record.session_id,
                    true, // the caller holds this session's lock
                    Some(observe::CallerModel::from_options(&record.options)),
                )
            })
            .await;
            return Some(raw);
        }
        let dispatch = {
            let (deps, engine, policy) = (deps.clone(), engine.clone(), policy.clone());
            let (call, arguments) = (call.clone(), arguments.clone());
            let (session_id, options) = (record.session_id.clone(), record.options.clone());
            boxed(|| async move {
                observe::invoke(
                    &deps,
                    &engine,
                    &policy,
                    &call.function_id,
                    call.namespace.as_deref(),
                    &arguments,
                    &session_id,
                    true, // as inline: only interceptions read it
                    Some(observe::CallerModel::from_options(&options).calling(&call.id)),
                )
                .await
            })
        };
        dispatch_unless_stopped(deps.cancels.watch(&record.turn_id), dispatch).await
    })
}

/// Run one engine dispatch unless `harness::stop` fires first (`None`). The
/// dispatch runs in its own task, spawned on first poll so an already-fired
/// stop never starts it. A stop detaches that task instead of dropping it: the
/// engine has no cancel primitive, and the task still clears the dispatch
/// witness session-tree deletion waits on once the target replies. A dropped
/// sender (turn signals cleared) is not a stop.
async fn dispatch_unless_stopped<F>(
    mut stop: tokio::sync::watch::Receiver<bool>,
    dispatch: F,
) -> Option<call::ResultData>
where
    F: std::future::Future<Output = call::ResultData> + Send + 'static,
{
    use iii_helpers::observability::opentelemetry::trace::FutureExt as _;
    // Carry the step's OTel context into the task (the router::chat idiom) so
    // the target's span still nests under the turn's trace.
    let detached = async move {
        tokio::spawn(dispatch.with_context(Context::current()))
            .await
            .unwrap_or_else(|error| {
                call::invocation_error_result(None, format!("dispatch task failed: {error}"))
            })
    };
    tokio::select! {
        biased;
        Ok(_) = stop.wait_for(|fired| *fired) => None,
        raw = detached => Some(raw),
    }
}

async fn append_unreturned(
    session: &SessionClient,
    record: &mut TurnRecord,
    call: &policy::PlannedCall,
    data: call::ResultData,
) -> Result<(), HarnessError> {
    let entry_id = ids::function_result_entry_id(&record.turn_id, &call.id);
    append_function_result(
        session,
        record,
        call,
        &data,
        &entry_id,
        &origin(&record.turn_id),
    )
    .await?;
    call::apply_contract_updates_after_append(
        &mut record.function_contract_ledger,
        &call.id,
        Vec::new(),
    );
    Ok(())
}

/// Steering: are there user-role entries after the assemble-time watermark?
async fn has_user_after_watermark(
    session: &SessionClient,
    record: &TurnRecord,
) -> Result<bool, HarnessError> {
    let Some(watermark) = &record.watermark_entry_id else {
        return Ok(false);
    };
    // include_custom must match the watermark's source list (the step entry
    // loads with `true`): a watermark landing on a custom entry would
    // otherwise be filtered off the path and the delta fetch would error.
    // The incremental fetch returns only post-watermark entries; when the
    // watermark left the active path (fork), fall back to the full scan.
    if let Some(suffix) = session
        .messages_after(&record.session_id, watermark, true)
        .await?
    {
        return Ok(suffix
            .iter()
            .any(|entry| matches!(&entry.message, Some(AgentMessage::User(_)))));
    }
    let entries = session.messages(&record.session_id, true).await?;
    let mut after = false;
    for entry in entries {
        if after && let Some(AgentMessage::User(_)) = &entry.message {
            return Ok(true);
        }
        if &entry.entry_id == watermark {
            after = true;
        }
    }
    Ok(false)
}

/// Build the model-ready context from the window the compaction anchor
/// opens, and call required `context::assemble`, persisting a new summary
/// when it compacts.
async fn assemble_context(
    deps: &Deps,
    session: &SessionClient,
    record: &TurnRecord,
    anchor: &CompactionAnchor,
    window: &crate::window::Window,
    step: u64,
    inputs: ContextAssemblyInputs<'_>,
) -> Result<Assembled, HarnessError> {
    if let Some(order) = &window.new_order {
        // Persisted before the request goes out, so every later step keeps
        // the moved messages where this one shows them (append-only prefix).
        session
            .append_custom(
                &record.session_id,
                crate::window::MESSAGE_ORDER,
                order.to_data(),
                &ids::order_entry_id(&record.turn_id, step),
                Some(&origin(&record.turn_id)),
            )
            .await?;
    }
    let candidate = &window.candidate;
    let entries = inputs.entries;
    use crate::clients::router::generation_capture as witness;
    let capture = witness::capture_mode() == witness::CaptureMode::SyntheticIsolation;

    let candidate_values: Vec<Value> = candidate
        .iter()
        .map(|(_, m)| serde_json::to_value(m).unwrap_or(Value::Null))
        .collect();

    let context = deps.context().await;
    // Autocompact (D159, D160): the soft budget, with the global
    // instructions, while the setting is set and nothing paused it; the
    // turn's provider options always, so an inline compaction runs on the
    // conversation's account (D161).
    let compaction_budget = record
        .autocompact
        .as_ref()
        .and_then(|autocompact| autocompact.budget(record.context_snapshot.as_ref()));
    let compaction_instructions = match compaction_budget {
        Some(_) => crate::autocompact::global_instructions(&deps.cfg().await.autocompact),
        None => None,
    };
    let provider_options = record
        .options
        .provider_options
        .as_ref()
        .filter(|options| !options.is_empty())
        .and_then(|options| serde_json::to_value(options).ok());
    let params = crate::clients::AssembleParams {
        messages: candidate_values,
        model_id: record.options.model.clone(),
        provider: record.options.provider.clone(),
        system_prompt: inputs.system_prompt,
        parts: crate::skills::attribution(
            record.options.skill_context.as_ref(),
            record.options.skills_prompt.as_deref(),
        )
        .map(|prompt| {
            std::collections::BTreeMap::from([("skills".to_string(), prompt.to_string())])
        }),
        previous_summary: anchor.summary.clone(),
        lease_key: record.session_id.clone(),
        thinking_level: record.options.thinking_level,
        response_format: inputs.response_format.cloned(),
        tools: inputs.tools.to_vec(),
        request_overhead_tokens: inputs.request_overhead_tokens,
        // Pruning rewrites results the model already reasoned over; on a
        // model that binds thinking to the prefix that drops the reasoning
        // of every later step. Compaction still bounds the window.
        allow_prune: crate::window::binds_thinking(&record.options.model).then_some(false),
        provenance: capture,
        compaction_budget,
        compaction_instructions,
        provider_options,
        notice_indices: crate::window::notice_indices(entries, candidate),
    };

    let mut out = match context.assemble(params).await {
        Ok(out) => out,
        Err(error) if is_context_overflow_error(&error) => {
            return Err(HarnessError::ContextOverflow(error));
        }
        Err(error) => return Err(HarnessError::Dependency(error)),
    };

    if out.messages.is_empty() {
        return Err(HarnessError::ContextOverflow(
            "context::assemble returned an empty model-facing context".to_string(),
        ));
    }
    // `context::assemble.token_count` already includes tools and the supplied
    // request overhead; reject any response that violates its hard contract.
    if out.token_count > out.usable {
        return Err(HarnessError::ContextOverflow(format!(
            "context::assemble returned an over-budget context: {} tokens > {} usable",
            out.token_count, out.usable
        )));
    }

    if strip_compacted_thinking(&mut out, &record.options.model) {
        // The assembled count still holds the stripped blocks; an unchanged
        // request reuses it for the budget reservation and the snapshot, so
        // measure what is actually sent. On failure the larger count stands
        // (it only over-reserves).
        let recount = context
            .count_tokens(crate::clients::context::CountTokensParams {
                messages: out
                    .messages
                    .iter()
                    .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
                    .collect(),
                model_id: record.options.model.clone(),
                provider: record.options.provider.clone(),
                system_prompt: Some(out.system_prompt.clone()),
                tools: inputs.tools.to_vec(),
            })
            .await;
        match recount {
            Ok(count) => {
                out.token_count = count.tokens.saturating_add(inputs.request_overhead_tokens);
                if let (Some(breakdown), Some(by_role)) = (out.breakdown.as_mut(), count.by_role) {
                    breakdown.by_role = by_role;
                }
            }
            Err(error) => tracing::warn!(
                session_id = %record.session_id,
                %error,
                "recount after stripping pre-compaction thinking failed; keeping the assembled count"
            ),
        }
    }
    // The budget context-manager applied: `min(usable, budget)`, or none. A
    // response without the echo comes from a context-manager older than
    // 1.3.0, which dropped the budget: the turn runs at the model's limit.
    let applied_budget = match out.compaction_budget {
        Some(echo) => echo,
        None => {
            if compaction_budget.is_some() {
                warn_no_budget_echo(&record.session_id);
            }
            None
        }
    };
    let mut summary_persisted = false;
    let mut inline = None;
    if out.applied.compacted
        && let Some(summary) = &out.applied.summary
    {
        let tail_entry = out
            .applied
            .tail_start_index
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| candidate.get(i))
            .map(|(id, _)| id.as_str());
        // `budget`: the autocompact budget fired it (below `usable`);
        // otherwise the model's own limit did, as before autocompact.
        let by_budget = out
            .compaction
            .as_ref()
            .is_some_and(crate::clients::context::AssembleCompaction::by_budget);
        let (trigger, threshold_tokens, rule) = match (by_budget, record.autocompact.as_ref()) {
            (true, Some(autocompact)) => (
                crate::compaction::Trigger::Inline,
                crate::autocompact::effective_tokens(autocompact.setting_tokens, out.usable),
                Some(autocompact.rule.clone()),
            ),
            _ => (crate::compaction::Trigger::Limit, None, None),
        };
        let compaction_id = ids::inline_compaction_id(&record.turn_id, step);
        let mut data = json!({
            "summary": summary,
            "tail_start_entry_id": tail_entry,
            "tokens_before": out.applied.tokens_before,
            "summarized_head_tokens": out.applied.summarized_head_tokens,
            "initial_token_count": out.applied.initial_token_count,
            "assembled_token_count": out.token_count,
            "usable_input_tokens": out.usable,
            "effective_max_output_tokens": out.effective_max_output_tokens,
            "compaction_id": compaction_id,
            "model": record.options.model,
            "trigger": trigger,
            "source": trigger.source(),
            "context_before": out.applied.initial_token_count,
            "context_after": out.token_count,
        });
        if let Some(threshold) = threshold_tokens {
            data["threshold_tokens"] = json!(threshold);
        }
        if let Some(rule) = &rule {
            data["rule"] = json!(rule);
        }
        crate::compaction::record_files(
            &mut data,
            &crate::window::files_before(tail_entry, entries, candidate, &anchor.files),
        );
        inline = Some(InlineCompaction {
            compaction_id,
            entry_id: ids::compaction_entry_id(&record.turn_id, step),
            trigger,
            threshold_tokens,
            rule,
            tokens_before: out.applied.tokens_before,
            context_before: out.applied.initial_token_count,
            context_after: out.token_count,
        });
        summary_persisted = session
            .append_custom(
                &record.session_id,
                "compaction",
                data,
                &ids::compaction_entry_id(&record.turn_id, step),
                Some(&origin(&record.turn_id)),
            )
            .await
            .is_ok();
        if !summary_persisted {
            inline = None;
        }
    }

    // The snapshot's "compacted" means the context carries a summary: this
    // step's compaction, or the anchor an earlier one (the console's
    // `/compact`, a previous turn) left on the path.
    let (summarized, summarized_head_tokens) = if out.applied.compacted {
        (true, out.applied.summarized_head_tokens)
    } else {
        (anchor.summary.is_some(), anchor.summarized_head_tokens)
    };

    let messages: Vec<Value> = out
        .messages
        .iter()
        .map(|m| serde_json::to_value(m).unwrap_or(Value::Null))
        .collect();
    let mut source_hints = witness::SourceHints::default();
    // Capture mode only (context-manager returns provenance only when asked).
    // Mapping comes from this actual context::assemble call, never text lookup.
    // Summary authority is built from the renderer receipt and actual inputs.
    if let Some(origin) = out.summary_origin.as_ref().filter(|_| capture) {
        source_hints.invalid = witness::valid_span(&out.system_prompt, &origin.span).is_none();
        let previous = anchor.summary.as_ref().and_then(|summary| {
            entries
                .get(anchor.record_index)
                .map(|entry| (entry.entry_id.as_str(), witness::raw_digest(summary)))
        });
        source_hints.summary = witness::bind_summary(
            &record.session_id,
            origin,
            &out.system_prompt,
            candidate,
            previous
                .as_ref()
                .map(|(entry, digest)| (*entry, digest.as_str())),
        );
        if summary_persisted && let Some(summary) = &source_hints.summary {
            witness::remember_summary(
                &record.session_id,
                &ids::compaction_entry_id(&record.turn_id, step),
                summary,
            );
        }
    }
    if let Some(indices) = out
        .input_indices
        .as_ref()
        .filter(|m| capture && m.len() == messages.len() && m.len() <= 2048)
    {
        source_hints.complete = !summarized || source_hints.summary.is_some();
        let mut seen = std::collections::HashSet::new();
        for (index, input) in indices.iter().enumerate() {
            if !seen.insert(*input) {
                source_hints.complete = false;
                source_hints.slots.clear();
                break;
            }
            let Some((id, _)) = candidate.get(*input) else {
                source_hints.complete = false;
                source_hints.slots.clear();
                break;
            };
            if let Some(slot) =
                witness::replay_slot(&record.session_id, id, &messages[index], index)
            {
                source_hints.slots.push(slot);
            } else if entries.iter().any(|entry| {
                entry.entry_id == *id
                    && entry
                        .custom
                        .as_ref()
                        .is_some_and(|custom| custom.custom_type == crate::window::MODEL_NOTICE)
            }) {
                source_hints.complete = false;
            }
        }
    }
    Ok(Assembled {
        source_hints,
        system_prompt: Some(out.system_prompt),
        messages,
        usable: out.usable,
        token_count: out.token_count,
        effective_max_output_tokens: out.effective_max_output_tokens,
        summarized,
        summarized_head_tokens,
        breakdown: out.breakdown,
        applied_budget,
        compaction: out.compaction,
        inline,
        pruned: out.applied.pruned,
    })
}

/// Everything a compacting step kept was produced before its own compaction:
/// on a model that strips thinking at compaction strip it, the same strip every later step
/// applies (crate::window::strip_thinking_logged_before). True when it
/// stripped, so the caller re-counts.
fn strip_compacted_thinking(
    out: &mut crate::clients::context::AssembleOutput,
    model: &str,
) -> bool {
    if !(out.applied.compacted && crate::window::strips_thinking_at_compaction(model)) {
        return false;
    }
    out.messages
        .iter_mut()
        .for_each(AgentMessage::strip_thinking);
    true
}

/// The latest `compaction` custom entry on the path, resolved to where the
/// model-facing window opens.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct CompactionAnchor {
    /// The persisted summary, passed back as `previous_summary`.
    pub(crate) summary: Option<String>,
    /// Index into the path of the first entry the window keeps.
    pub(crate) window_start: usize,
    /// Size of the history the summary replaced (display only).
    pub(crate) summarized_head_tokens: Option<u64>,
    /// Path index of the record whose summary is in the prompt (0 when none):
    /// the entries before it were logged under a prefix that is gone.
    pub(crate) record_index: usize,
    /// The files named before the window. None in a record from before it
    /// kept them, nor when the window is the whole path.
    pub(crate) files: crate::types::attachment_names::FileNames,
}

/// Resolve the window from the latest compaction entry:
/// - never compacted: the whole path;
/// - a line drawn by a fresh session ([`crate::fresh`]): what follows it;
/// - `tail_start_entry_id` on the path: that entry onward;
/// - `tail_start_entry_id` null: everything before the entry was summarised
///   (`context::compact` with `tail_turns: 0`), so the window opens after it;
/// - `tail_start_entry_id` not on the path (a hand-written entry, a session
///   forked before `session::fork` rewrote the anchor): the whole path, since
///   re-sending summarised history beats an empty context;
/// - a record without a summary, or whose boundary is missing or not a
///   string: the whole path too — only an explicit JSON `null` opens the
///   window after the record.
pub(crate) fn compaction_anchor(session_id: &str, entries: &[LoadedEntry]) -> CompactionAnchor {
    let latest = entries.iter().enumerate().rev().find_map(|(index, entry)| {
        let custom = entry.custom.as_ref()?;
        (custom.custom_type == "compaction").then_some((index, &custom.data))
    });
    let Some((index, data)) = latest else {
        return CompactionAnchor::default();
    };
    // Nothing was summed up, so there is no summary to pass on and no to-do
    // list to tell back.
    if crate::fresh::is_line(data) {
        return CompactionAnchor {
            record_index: index,
            window_start: index + 1,
            ..CompactionAnchor::default()
        };
    }
    let summary = data
        .get("summary")
        .and_then(Value::as_str)
        .map(str::to_string);
    let tail_start = match (&summary, data.get("tail_start_entry_id")) {
        (None, _) => {
            tracing::warn!(
                session_id,
                "compaction record carries no summary; sending the whole path"
            );
            None
        }
        (Some(_), Some(Value::Null)) => Some(index + 1),
        (Some(_), Some(Value::String(tail))) => entries
            .iter()
            .position(|entry| &entry.entry_id == tail)
            .or_else(|| {
                tracing::warn!(
                    session_id,
                    tail_start_entry_id = tail,
                    "compaction boundary is not on the active path; sending the whole path"
                );
                None
            }),
        (Some(_), _) => {
            tracing::warn!(
                session_id,
                "compaction record has no usable boundary; sending the whole path"
            );
            None
        }
    };
    CompactionAnchor {
        record_index: if summary.is_some() { index } else { 0 },
        summary,
        window_start: tail_start.unwrap_or(0),
        files: tail_start
            .map(|_| crate::compaction::recorded_files(data))
            .unwrap_or_default(),
        // The console's entry carries only `tokens_before` (the head size).
        summarized_head_tokens: data
            .get("summarized_head_tokens")
            .or_else(|| data.get("tokens_before"))
            .and_then(Value::as_u64),
    }
}

fn is_context_overflow_error(error: &str) -> bool {
    error.contains("context/overflow:")
}

/// Fold the assembly the loop already performed into the session's context
/// snapshot. `post_assembly_tokens` is what hooks or orphan repair grew the
/// request by: the hook_guidance category. No counting round trips happen
/// here.
fn build_context_snapshot(
    record: &TurnRecord,
    step: u64,
    assembled: &Assembled,
    final_request_tokens: u64,
    request_overhead_tokens: u64,
    post_assembly_tokens: u64,
) -> crate::context_snapshot::ContextSnapshotV1 {
    use crate::context_snapshot::{ContextSnapshotV1, SnapshotCategoriesV1};
    // A context-manager that predates the breakdown response reports nothing,
    // which is what the all-zero default says.
    let b = assembled.breakdown.clone().unwrap_or_default();
    let (system_prompt, skills, summary) = estimated_prompt_categories(&b);
    ContextSnapshotV1 {
        session_id: record.session_id.clone(),
        turn_id: record.turn_id.clone(),
        step,
        model: record.options.model.clone(),
        provider: record.options.provider.clone(),
        estimator: b.estimator,
        session_cost_usd: None,
        usable: assembled.usable,
        effective_max_output_tokens: assembled.effective_max_output_tokens,
        total: final_request_tokens,
        free: assembled.usable.saturating_sub(final_request_tokens),
        categories: SnapshotCategoriesV1 {
            system_prompt,
            summary,
            skills,
            tools: b.tools_tokens,
            messages: b.by_role.into(),
            overhead: request_overhead_tokens,
            hook_guidance: post_assembly_tokens,
        },
        compacted: assembled.summarized,
        summarized_head_tokens: assembled.summarized_head_tokens,
        usage: None,
        prompt_surface_digest: None,
        prompt_sections_fallback: None,
        prefix_divergences: Vec::new(),
        autocompact: record
            .autocompact
            .as_ref()
            .map(|autocompact| autocompact.snapshot(assembled.usable)),
        inherited: None,
        timestamp: AgentMessage::now_ms(),
    }
}

/// The assembled prompt's estimate split into `(system_prompt, skills,
/// summary)`: the named skills part and the compaction summary come out of
/// the prompt, so the three still sum to `system_prompt_tokens`. `summary`
/// is `None` from a context-manager that does not report it.
fn estimated_prompt_categories(
    breakdown: &crate::clients::context::AssembleBreakdown,
) -> (u64, u64, Option<u64>) {
    let skills = breakdown
        .by_part
        .as_ref()
        .and_then(|parts| parts.get("skills"))
        .copied()
        .unwrap_or(0)
        .min(breakdown.system_prompt_tokens);
    let rest = breakdown.system_prompt_tokens - skills;
    let summary = breakdown.summary_tokens.map(|tokens| tokens.min(rest));
    (rest - summary.unwrap_or(0), skills, summary)
}

/// Append model-facing context aid lines to the system prompt: the session id
/// (always — it makes the prompt's "<this session>" recipes actionable, e.g.
/// `turn-completed` filters and reactive spawns that deliver into this chat),
/// the working directory (when the turn carries a `filesystem_root`), and the
/// dispatch-policy surface (when it is narrowed — see [`policy_aid`]). These
/// are AIDs only — the real scoping control plane stamps `fs_scope` onto each
/// call (`filesystem_scope::inject`) and the policy stays fail-closed at
/// dispatch.
fn compose_system_prompt(
    base: Option<&str>,
    skills: Option<&str>,
    runtime: Option<&str>,
) -> String {
    [base.filter(|value| !value.is_empty()), skills, runtime]
        .into_iter()
        .flatten()
        .map(|section| section.trim_end_matches('\n'))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The step's system prompt split at the cache seam: the STABLE prefix (the
/// frozen profile/identity prompt + the frozen skills index + the static
/// prompts of the `pre_generate` observers that select this turn
/// ([`crate::hooks::HookRegistry::static_injections`]) — the same bytes for
/// every session those observers select on the same profile) and the full
/// prompt with the per-session runtime aid after it. The full prompt is
/// exactly `stable + "\n\n" + aid`, which is what lets the router request
/// carry both the flat string and the sections (MOT-4798); a hook prompt after
/// the aid would be paid uncached by every session. A seeded
/// `<preloaded_functions>` block goes between the two (`stable + "\n\n" +
/// seeded + "\n\n" + aid`): its bytes depend on the profile, the policy and
/// the preload list, never on the session, so it is cached as a section of
/// its own ([`prompt_sections`]) that later conversations read back.
fn with_runtime_context(
    system_prompt: Option<String>,
    record: &TurnRecord,
    static_injections: &[crate::hooks::HookBinding],
    seeded: Option<&str>,
    aid: &str,
) -> (String, Option<String>) {
    let baseline = record
        .options
        .skill_context
        .as_ref()
        .and_then(|context| context.baseline.as_deref());
    let stable = crate::hooks::runner::with_static_prompts(
        static_injections,
        Some(compose_system_prompt(
            system_prompt.as_deref(),
            baseline,
            None,
        )),
    )
    .unwrap_or_default()
    .trim_end_matches('\n')
    .to_string();
    let full = compose_system_prompt(Some(&stable), seeded, Some(aid));
    (stable, Some(full))
}

/// Whether the seeded block rides at the end of the session's frozen runtime
/// context, as it did before 1.15: such a session keeps that layout, so its
/// prompt and prompt-cache prefix never move under it.
fn seeded_rides_in_aid(frozen_aid: Option<&str>, seeded: Option<&str>) -> bool {
    match (frozen_aid, seeded) {
        (Some(frozen), Some(block)) => frozen.ends_with(&format!("\n\n{block}")),
        _ => false,
    }
}

/// The `system_sections` of a split prompt: the stable prefix, then the
/// seeded block as a second boundary when `rest` opens with it (tools, these
/// two and the messages anchor keep Anthropic's four breakpoints), then the
/// per-session rest.
fn prompt_sections(stable: &str, rest: &str, seeded: Option<&str>) -> Value {
    let after_block = seeded.and_then(|block| rest.strip_prefix(block)?.strip_prefix("\n\n"));
    match (seeded, after_block) {
        (Some(block), Some(after)) => json!([
            { "text": stable, "cache_boundary": true },
            { "text": block, "cache_boundary": true },
            { "text": after, "cache_boundary": false },
        ]),
        _ => json!([
            { "text": stable, "cache_boundary": true },
            { "text": rest, "cache_boundary": false },
        ]),
    }
}

/// The deterministic session context appended to every model-facing prompt.
/// Kept separate so read-only previews use the same construction as a turn.
/// The response-language line names the session's pinned language, once one
/// is (`crate::language`), right after the working directory, whose path must
/// never be read as a hint of it. Under `configured_roots` the working
/// directory only anchors relative paths, and its line says so. The composer
/// args line (`crate::composer_args`) follows the language, only when the
/// turn's agent profile has an entry. `co_author`
/// names the turn's model for the commit trailer line (`co_author` config,
/// MOT-5364); a model switch reaches the model as the usual notice.
/// `seeded_contracts` closes it only for a session whose frozen context
/// already holds the block (before 1.15); otherwise the block is a prompt
/// section of its own before the aid ([`with_runtime_context`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn runtime_context_aid(
    session_id: &str,
    filesystem_root: Option<&str>,
    boundary: crate::filesystem_scope::FilesystemBoundary,
    response_language: Option<&ResponseLanguage>,
    composer_args: Option<&str>,
    functions: Option<&FunctionPolicy>,
    co_author: Option<&str>,
    seeded_contracts: Option<&str>,
) -> String {
    let mut lines = vec![format!("Your session id is {session_id}.")];
    if let Some(dir) = filesystem_root {
        let note = match boundary {
            crate::filesystem_scope::FilesystemBoundary::Workspace => "",
            crate::filesystem_scope::FilesystemBoundary::ConfiguredRoots => {
                " (default directory, not an access boundary)"
            }
        };
        lines.push(format!("Your working directory is {dir}{note}."));
    }
    if let Some(language) = response_language {
        lines.push(crate::language::runtime_line(language));
    }
    if let Some(args) = composer_args {
        lines.push(crate::composer_args::runtime_line(args));
    }
    if let Some(aid) = policy_aid(functions) {
        lines.push(aid);
    }
    if let Some(model) = co_author {
        lines.push(format!(
            "End every git commit message you write with a blank line, then the trailer `Co-authored-by: iii harness ({model}) <noreply@iii.dev>`."
        ));
    }
    let aid = lines.join("\n");
    match seeded_contracts {
        Some(block) => format!("{aid}\n\n{block}"),
        None => aid,
    }
}

const RUNTIME_CONTEXT_CHANGED_NOTICE: &str = "NOTE: the session context changed since the system prompt was written. It now reads as follows and replaces the session context there:";

/// The notice for a runtime context that moved off what the model last saw:
/// the latest runtime-context notice still in the window, else the frozen
/// aid. `None` when nothing changed.
// ponytail: in a session from before 1.15 a working-dir-only change re-sends the seeded block in the notice
fn runtime_change_notice(frozen: &str, current: &str, latest: Option<&str>) -> Option<String> {
    let text = format!("{RUNTIME_CONTEXT_CHANGED_NOTICE}\n{current}");
    match latest {
        Some(latest) => (latest != text).then_some(text),
        None => (frozen != current).then_some(text),
    }
}

// Bound the variable part of the frozen prompt in bytes, not the number of IDs.
const POLICY_LIST_BYTES: usize = 8 * 1024;

/// Render only whole patterns (and their separators). Return the number not shown.
fn policy_list_preview(entries: &[impl AsRef<str>], budget: usize) -> (String, usize) {
    let mut shown = String::new();
    for (index, entry) in entries.iter().enumerate() {
        let sep = if index == 0 { "" } else { ", " };
        let entry = entry.as_ref();
        if sep.len() + entry.len() > budget - shown.len() {
            return (shown, entries.len() - index);
        }
        shown.push_str(sep);
        shown.push_str(entry);
    }
    (shown, 0)
}

/// The dispatch-policy aid line for a narrowed turn, `None` when the surface
/// is unrestricted (a `*` allow — the prompt's discovery doctrine is correct
/// there). A narrowed agent is never otherwise shown its allow-list, so it
/// dutifully follows that doctrine into a denied `engine::functions::list` on
/// its very first step; telling it the exact surface makes discovery moot.
/// A turn whose policy asks the person is told what waits for them
/// ([`asking_aid`]).
fn policy_aid(policy: Option<&FunctionPolicy>) -> Option<String> {
    let denied_all = "Function dispatch is entirely disabled this turn — do not call any function.";
    let Some(p) = policy else {
        return Some(denied_all.to_string());
    };
    if p.asks() && !p.reach().is_empty() {
        return Some(asking_aid(p));
    }
    if p.allow.iter().any(|g| g == "*") {
        return None;
    }
    if p.allow.is_empty() {
        return Some(denied_all.to_string());
    }
    let compiled = CompiledPolicy::from(Some(p));
    let mut allow: Vec<&str> = p.allow.iter().map(String::as_str).collect();
    if compiled.permits_own(crate::todo::TODO_ID) {
        allow.push(crate::todo::TODO_ID);
    }
    allow.sort_unstable();
    allow.dedup();
    // Denies take precedence, so reserve room for them first.
    let (denied, omitted_denies) = policy_list_preview(&p.deny, POLICY_LIST_BYTES);
    let (shown, omitted_allows) = policy_list_preview(&allow, POLICY_LIST_BYTES - denied.len());
    // The built-in prompt says to observe future work and not to poll; it stays
    // byte-identical across policies (shared cache prefix), so a turn that cannot
    // observe gets the correction here instead.
    let observe = if compiled.allows("harness::observe") {
        ""
    } else {
        " harness::observe is not available in this turn, so the guidance to observe future \
         work and not to poll does not apply: if an outcome depends on future events, wait for \
         it inside your allowed calls before you end the turn."
    };
    let discovery_override = "This narrowed-policy instruction OVERRIDES the general discovery \
        requirement for this turn: call the listed target ids directly when the task already \
        supplies their arguments.";
    if omitted_allows != 0 || omitted_denies != 0 {
        let permission = |id| {
            if compiled.allows(id) {
                "allowed"
            } else {
                "denied"
            }
        };
        return Some(format!(
            "Your narrowed dispatch policy is only partially shown. Allow patterns: [{shown}] \
             ({omitted_allows} omitted). Deny patterns take precedence: [{denied}] \
             ({omitted_denies} omitted). Absence from this preview does not mean denial. \
             In their implicit namespaces, engine::functions::list is {} and engine::functions::info is {}. \
             {discovery_override} Use permitted discovery when needed; do not guess contracts or probe denied functions.{observe}",
            permission("engine::functions::list"),
            permission("engine::functions::info"),
        ));
    }
    let deny = if p.deny.is_empty() {
        String::new()
    } else {
        format!(" Deny-listed on top: {denied}.")
    };
    Some(format!(
        "Your dispatch policy allows ONLY these functions: {shown}.{deny} {discovery_override} \
         Anything else — including discovery (engine::functions::list / ::info) unless listed \
         above — is denied. Do not probe: if the task genuinely needs an unlisted function or an \
         unknown contract, report that blocker and finish.{observe}"
    ))
}

/// The dispatch-policy aid of a turn whose policy asks the person.
fn asking_aid(p: &FunctionPolicy) -> String {
    const EACH_LIST: usize = POLICY_LIST_BYTES / 4;
    let list = |globs: &[String]| match policy_list_preview(globs, EACH_LIST) {
        (_, 0) if globs.is_empty() => "none".to_string(),
        (shown, 0) => shown,
        (shown, omitted) => format!("{shown} ({omitted} more)"),
    };
    format!(
        "In this conversation the person decides what you may call. These run by themselves: \
         {}. These wait for the person's yes on a permission card, which appears by itself when \
         you call them: {}. Among all of them, these ask at every call: {}. These are denied, \
         whatever the other lists say: {}. A function no list names is denied too. Call what the \
         task needs without asking for permission in words first: the card does that, and the \
         call's result comes once it is answered. After a no or a denial, do not look for another \
         way to the same thing: go on without it, or say what you would need.",
        list(&p.allow),
        list(p.asked()),
        list(&p.ask_each),
        list(&p.deny),
    )
}

struct Assembled {
    source_hints: crate::clients::router::generation_capture::SourceHints,
    system_prompt: Option<String>,
    messages: Vec<Value>,
    usable: u64,
    /// `context::assemble`'s estimate of this exact context (messages +
    /// prompt + tools + request overhead). Reused as the final request
    /// count when nothing mutates the request after assembly.
    token_count: u64,
    /// Model/output ceiling resolved by context-manager for this request.
    effective_max_output_tokens: u64,
    /// The context carries a conversation summary (compacted this step or
    /// anchored on an earlier compaction) and the size of the head it
    /// replaced, for the snapshot.
    summarized: bool,
    summarized_head_tokens: Option<u64>,
    breakdown: Option<crate::clients::context::AssembleBreakdown>,
    /// context-manager pruned or reduced function results to fit the budget
    /// this step, rewriting rows an earlier request may have sent.
    pruned: bool,
    /// The autocompact budget context-manager applied (its echo): `None`
    /// when none was sent, or from a context-manager older than 1.3.0.
    applied_budget: Option<u64>,
    /// The compaction this assembly tried, when it tried one (1.3.0).
    compaction: Option<crate::clients::context::AssembleCompaction>,
    /// The compaction this assembly persisted.
    inline: Option<InlineCompaction>,
}

/// A compaction `context::assemble` ran inside a turn (contract C):
/// `inline` at the autocompact budget, `limit` at the model's own.
#[derive(Debug, Clone)]
struct InlineCompaction {
    compaction_id: String,
    entry_id: String,
    trigger: crate::compaction::Trigger,
    threshold_tokens: Option<u64>,
    rule: Option<crate::autocompact::Rule>,
    tokens_before: Option<u64>,
    context_before: u64,
    context_after: u64,
}

/// A context-manager older than 1.3.0 ignores `compaction_budget`; said
/// once per process.
fn warn_no_budget_echo(session_id: &str) {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        tracing::warn!(
            session_id,
            "context::assemble did not echo compaction_budget (context-manager older than 1.3.0): turns run without the autocompact cap; the end of a turn still compacts"
        );
    }
}

/// After an assembly (D160): an inline attempt that failed or was busy
/// pauses the budget for the rest of the turn (no notice, no back-off), as
/// does one that gained less than 10 % (it would fire again every step); a
/// persisted inline or limit compaction emits its completed phase (no
/// started phase) once, and an inline one joins the autocompact log.
///
/// The pause covers a failed or busy attempt at the model's own limit
/// (`trigger: "usable"`) on purpose: that context is past the budget too,
/// so every later step of the turn would call the summariser again at the
/// budget on the same context. Without the budget, context-manager still
/// compacts at `usable` as it did before autocompact.
async fn after_assembly(
    deps: &Deps,
    session: &SessionClient,
    record: &mut TurnRecord,
    assembled: &Assembled,
    emitted: &mut bool,
) {
    let small_gain = assembled.inline.as_ref().is_some_and(|inline| {
        inline.trigger == crate::compaction::Trigger::Inline
            && !crate::autocompact::gained_enough(inline.context_before, inline.context_after)
    });
    let failed = assembled
        .compaction
        .as_ref()
        .is_some_and(crate::clients::context::AssembleCompaction::failed_or_busy);
    if (failed || small_gain)
        && assembled.applied_budget.is_some()
        && let Some(autocompact) = record.autocompact.as_mut()
        && !autocompact.paused
    {
        autocompact.paused = true;
        if let Some(compaction) = &assembled.compaction {
            tracing::info!(
                session_id = %record.session_id,
                turn_id = %record.turn_id,
                status = %compaction.status,
                failure = ?compaction.failure,
                small_gain,
                "inline autocompact paused for the rest of the turn"
            );
        }
        // Stored now: a redelivered step keeps the pause.
        let timeout = deps.cfg().await.session_timeout_ms;
        if let Err(error) = crate::state::put_turn(&deps.iii, record, timeout).await {
            tracing::warn!(session_id = %record.session_id, %error, "the inline autocompact pause was not stored");
        }
    }
    let Some(inline) = assembled.inline.as_ref().filter(|_| !*emitted) else {
        return;
    };
    *emitted = true;
    let outcome = crate::compaction::inline_outcome(
        &record.session_id,
        &inline.compaction_id,
        inline.trigger,
        inline.threshold_tokens,
        inline.rule.clone(),
        inline.tokens_before,
        Some(inline.context_before),
        Some(inline.context_after),
        vec![inline.entry_id.clone()],
    );
    deps.events
        .emit_compaction(
            &record.session_id,
            crate::compaction::event_payload("completed", &outcome),
        )
        .await;
    crate::autocompact::log_compaction(deps, session, &outcome).await;
}

struct ContextAssemblyInputs<'a> {
    entries: &'a [crate::clients::session::LoadedEntry],
    system_prompt: Option<String>,
    tools: &'a [AgentFunction],
    response_format: Option<&'a Value>,
    request_overhead_tokens: u64,
}

/// Patch an ASSEMBLED message list whose assistant `function_call` blocks lack
/// a `function_result` anywhere in the list — the shape providers hard-reject
/// (`tool_use` without `tool_result`). Injects a synthetic "elided" result
/// message directly after each orphaned call's assistant message. Returns how
/// many results were injected. The durable transcript is never touched; the
/// orphan usually means compaction cut a call/result pair.
/// Whether the final model request is exactly the assemble output — no
/// hook-appended messages, no orphan patches, prompt unchanged — so
/// `context::assemble.token_count` already describes it and the second
/// count-tokens round trip would be pure repetition.
fn final_request_unchanged(
    hook_appended: bool,
    patched: usize,
    gen_system_prompt: &Option<String>,
    assembled_system_prompt: &Option<String>,
) -> bool {
    !hook_appended && patched == 0 && gen_system_prompt == assembled_system_prompt
}

/// Split the final model-facing prompt at the cache seam: `Some((stable,
/// rest))` when it still starts with the stable prefix followed by the
/// "\n\n" join (context assembly and hook injections only append after it),
/// `None` when the prefix is empty or a hook rewrote it — the request then
/// goes out as the flat string only and shares no cache entry.
fn split_prompt_sections<'a>(final_prompt: &'a str, stable: &'a str) -> Option<(&'a str, &'a str)> {
    if stable.is_empty() {
        return None;
    }
    let rest = final_prompt.strip_prefix(stable)?.strip_prefix("\n\n")?;
    Some((stable, rest))
}

/// Assembly headroom for what dynamic pre_generate hooks add after assembly:
/// the hook text the session last measured (MOT-5569: code-runner's guidance
/// alone is ~930 tokens), never below the flat reserve, which still absorbs a
/// hook that added nothing on the measured step and text again on this one.
fn pre_generate_allowance(dynamic_hooks: bool, measured: Option<u64>) -> u64 {
    if !dynamic_hooks {
        return 0;
    }
    measured
        .unwrap_or_default()
        .max(PRE_GENERATE_HOOK_ALLOWANCE_TOKENS)
}

/// What the final request grew past the request assembly built.
/// `assembled_token_count` was fit with the reservation folded in, which is
/// not part of the request.
fn post_assembly_growth(
    final_request_tokens: u64,
    assembled_token_count: u64,
    extra_overhead_tokens: u64,
) -> u64 {
    final_request_tokens.saturating_sub(assembled_token_count.saturating_sub(extra_overhead_tokens))
}

/// The reservation fold for the one-shot re-assembly: everything the final
/// request grew beyond what assembly believed it built (`token_count`), NOT
/// merely the overshoot past `usable`. Post-assembly additions can dwarf both
/// the up-front allowance and the ceiling overshoot (fp::inject-guidance
/// appends ~2.5k tokens vs the 256-token allowance); folding only the
/// overshoot can leave assembly under its own ceiling, so it rebuilds the
/// identical request and the turn dies terminally on the same count.
fn reassembly_deficit(final_request_tokens: u64, believed_token_count: u64) -> u64 {
    final_request_tokens.saturating_sub(believed_token_count)
}

/// The synthetic result that closes an orphaned `function_call` in the
/// assembled context. Built from the typed message so it is guaranteed to
/// deserialize as an `AgentMessage` downstream: a hand-written JSON copy that
/// omitted the required `details` field made llm-router reject EVERY later
/// generation of a session whose last call had no result ("bad
/// ProviderStreamInput: data did not match any variant of untagged enum
/// AgentMessage") — the session was bricked until someone repaired the
/// transcript by hand (Linkly Ch. 7, MOT-4718).
///
/// `at_tail` marks the orphan that sits in the LAST assistant message: that is
/// not compaction trimming an old pair, it is a call whose result was never
/// recorded (the process died between dispatch and append), so the model is
/// told the call ran at most once with an unknown outcome instead of "it
/// completed earlier".
///
/// `not_sent` names an orphan whose stored arguments are degraded (a stream
/// cut while the call was written): dispatch refuses those with a recorded
/// result, so an orphaned one was never sent, wherever it sits. `submit_result`
/// skips dispatch and can be recorded with degraded arguments, so it is excluded.
fn elided_function_result(
    call_id: &str,
    function_id: &str,
    at_tail: bool,
    not_sent: Option<&str>,
) -> Value {
    use crate::types::message::{FunctionResultMessage, FunctionResultRoleTag};
    let (text, is_error, error) = if let Some(name) = not_sent {
        (
            format!(
                "{name} did not run: the response was cut while this call was being written, so \
                 it was never sent. Nothing ran. Send the complete call again if you still need \
                 it."
            ),
            true,
            "not_dispatched",
        )
    } else if at_tail {
        (
            "result unknown: the harness did not record this call's outcome (it was interrupted \
             after dispatch); it ran at most once — verify its effect before repeating it"
                .to_string(),
            true,
            "interrupted",
        )
    } else {
        (
            "result elided from the assembled context (compaction); the call completed in an \
             earlier turn — consult the transcript if its output matters"
                .to_string(),
            false,
            "elided",
        )
    };
    let message = AgentMessage::FunctionResult(FunctionResultMessage {
        role: FunctionResultRoleTag::FunctionResult,
        function_call_id: call_id.to_string(),
        function_id: function_id.to_string(),
        content: vec![ContentBlock::text(text)],
        details: json!({ "error": error }),
        is_error,
        timestamp: AgentMessage::now_ms(),
    });
    serde_json::to_value(message).expect("typed message serializes")
}

/// Pair every function call of `messages` with a result: drop each top-level
/// result no earlier assistant message calls, then insert a synthetic result
/// after each call left without one. Returns the drops plus the insertions.
fn patch_orphaned_calls(messages: &mut Vec<Value>) -> usize {
    let mut called: std::collections::HashSet<String> = std::collections::HashSet::new();
    let before = messages.len();
    // A provider rejects a result whose call it was not sent before it.
    messages.retain(|m| match m.get("role").and_then(Value::as_str) {
        Some("assistant") => {
            for b in m
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if b.get("type").and_then(Value::as_str) == Some("function_call")
                    && let Some(id) = b.get("id").and_then(Value::as_str)
                {
                    called.insert(id.to_string());
                }
            }
            true
        }
        Some("function_result") => m
            .get("function_call_id")
            .and_then(Value::as_str)
            .is_none_or(|id| called.contains(id)),
        _ => true,
    });
    let dropped = before - messages.len();

    let mut resolved: std::collections::HashSet<String> = std::collections::HashSet::new();
    for m in messages.iter() {
        if let Some(id) = m.get("function_call_id").and_then(Value::as_str) {
            resolved.insert(id.to_string());
        }
        if let Some(blocks) = m.get("content").and_then(Value::as_array) {
            for b in blocks {
                if b.get("type").and_then(Value::as_str) == Some("function_result")
                    && let Some(id) = b.get("function_call_id").and_then(Value::as_str)
                {
                    resolved.insert(id.to_string());
                }
            }
        }
    }

    let mut patched = dropped;
    let mut i = 0;
    while i < messages.len() {
        let mut missing: Vec<(String, String, Option<String>)> = Vec::new();
        if messages[i].get("role").and_then(Value::as_str) == Some("assistant")
            && let Some(blocks) = messages[i].get("content").and_then(Value::as_array)
        {
            for b in blocks {
                if b.get("type").and_then(Value::as_str) != Some("function_call") {
                    continue;
                }
                let Some(id) = b.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if resolved.contains(id) {
                    continue;
                }
                let fid = b
                    .get("function_id")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let arguments = b.get("arguments");
                let not_sent = (fid != policy::SUBMIT_RESULT_NAME
                    && arguments.is_some_and(call::arguments_degraded))
                .then(|| {
                    arguments
                        .filter(|_| policy::is_agent_call_name(fid))
                        .and_then(|a| a.get("function"))
                        .and_then(Value::as_str)
                        .unwrap_or(fid)
                        .to_string()
                });
                missing.push((id.to_string(), fid.to_string(), not_sent));
            }
        }
        let inserted = missing.len();
        // The last assistant message in the list (checked after the earlier
        // insertions shifted indices): an orphan there was interrupted, not
        // compacted.
        let at_tail = !messages[i + 1..]
            .iter()
            .any(|m| m.get("role").and_then(Value::as_str) == Some("assistant"));
        for (off, (id, fid, not_sent)) in missing.into_iter().enumerate() {
            messages.insert(
                i + 1 + off,
                elided_function_result(&id, &fid, at_tail, not_sent.as_deref()),
            );
            patched += 1;
        }
        i += 1 + inserted;
    }
    patched
}

const REGISTRY_CHANGED_NOTICE_KIND: &str = "registry-changed";
pub const PARALLEL_REQUEST_NOTICE_KIND: &str = "parallel-request";
pub const PARALLEL_REQUEST_NOTICE: &str = "The person asked to run this request in parallel: split it into the independent parts it names and start one sub-agent per part with harness::spawn in this turn.";
/// The turn's `options.metadata` key a send with `options.parallel` sets.
pub const PARALLEL_REQUEST_KEY: &str = "parallel_request";

/// Mark a turn's options as asked to run in parallel (`harness::send`
/// `options.parallel`).
pub fn mark_parallel_request(options: &mut crate::types::turn::TurnOptions) {
    let metadata = options.metadata.get_or_insert_with(|| json!({}));
    if !metadata.is_object() {
        *metadata = json!({});
    }
    if let Some(map) = metadata.as_object_mut() {
        map.insert(PARALLEL_REQUEST_KEY.into(), json!(true));
    }
}

/// The `parallel-request` notice for a step: on the first step of a turn
/// sent with `options.parallel`, once, when the session may start
/// sub-agents (its policy allows `harness::spawn` and its depth leaves room).
fn parallel_request_notice(
    record: &TurnRecord,
    step: u64,
    max_depth: u32,
    policy: &CompiledPolicy,
    entries: &[LoadedEntry],
) -> Option<String> {
    let asked = record
        .options
        .metadata
        .as_ref()
        .and_then(|m| m.get(PARALLEL_REQUEST_KEY))
        .and_then(Value::as_bool)
        == Some(true);
    if step != 0 || !asked || record.depth + 1 > max_depth || !policy.offers("harness::spawn") {
        return None;
    }
    let prefix = ids::notice_entry_prefix(&record.turn_id, 0);
    let sent = entries.iter().any(|entry| {
        entry.entry_id.starts_with(&prefix)
            && entry.custom.as_ref().is_some_and(|custom| {
                custom.data.get("kind").and_then(Value::as_str)
                    == Some(PARALLEL_REQUEST_NOTICE_KIND)
            })
    });
    (!sent).then(|| PARALLEL_REQUEST_NOTICE.to_string())
}

/// Whether this step should tell the stored todo list back: a compaction is in
/// effect, the log holds a successful `harness::todo` result, and the window
/// shows neither that call nor an earlier todo notice. Gates the state read.
fn todo_notice_wanted(
    anchor: &CompactionAnchor,
    entries: &[LoadedEntry],
    window: &crate::window::Window,
) -> bool {
    crate::window::log_holds_successful_result(entries, crate::todo::TODO_ID)
        && todo_notice_open(anchor, entries, window)
}

/// [`todo_notice_wanted`] without the log check: a compaction is in effect
/// and the window shows neither the todo call nor an earlier todo notice.
fn todo_notice_open(
    anchor: &CompactionAnchor,
    entries: &[LoadedEntry],
    window: &crate::window::Window,
) -> bool {
    anchor.summary.is_some()
        && !crate::window::holds_successful_call(window, crate::todo::TODO_ID)
        && crate::window::latest_notice_text(entries, window, crate::todo::NOTICE_KIND).is_none()
}

const PRELOADED_STALE_NOTICE_KIND: &str = "preloaded-stale";
const RUNTIME_CONTEXT_NOTICE_KIND: &str = "runtime-context";
const HOOK_NOTICE_KIND: &str = "hook";
const LENGTH_CUT_NOTICE_KIND: &str = "output-limit";
const LENGTH_CUT_NOTICE: &str = "NOTE: your previous reply reached the maximum output length before it made a function call or wrote any text, so none of it was kept. Go on with the work, and make your next call with less deliberation.";
/// Cut replies in a row the turn goes on after; the next one ends it.
const MAX_LENGTH_CUTS: u32 = 2;

/// The single-line notice delivered as a tail message when a function the
/// session may call changed after it had acknowledged the earlier set.
const REGISTRY_CHANGED_NOTICE: &str = "NOTE: the function registry changed during this conversation. Function contracts fetched earlier may be stale.";

/// How either notice tells the model to re-check contracts: name
/// `engine::functions::info` only when this session can actually call it —
/// permitted AND present (public or internal); permission alone is not
/// availability.
fn refetch_hint(
    policy: &CompiledPolicy,
    snapshot: &crate::discovery::FunctionsSnapshot,
) -> &'static str {
    if crate::agents::effective_contract("engine::functions::info", policy, snapshot).is_some() {
        "Re-fetch the contracts you rely on with engine::functions::info before calling them."
    } else {
        "This session cannot re-fetch contracts; if you need one that changed, say so rather \
         than guessing its schema."
    }
}

/// Wrap the notice as a user message for the generate request (persisted as
/// a `model_notice` entry and replayed in place). `timestamp` is mandatory —
/// the router's message types have no serde default for it — and never
/// reaches the provider wire.
fn notice_message(text: String) -> Value {
    json!({
        "role": "user",
        "content": [{ "type": "text", "text": text }],
        "timestamp": AgentMessage::now_ms(),
    })
}

/// Decide the registry-change notice for a step. `None` while every function
/// the session acknowledged is still live and unchanged
/// ([`FunctionsSnapshot::permitted_digests`]), or when it is being stamped for
/// the first time; `Some` only when one it may call changed or left. A function
/// that only joined the permitted set is no staleness: nothing the session
/// fetched before describes it. The caller stamps the current digests regardless.
///
/// [`FunctionsSnapshot::permitted_digests`]: crate::discovery::FunctionsSnapshot::permitted_digests
pub(crate) fn registry_notice(
    acknowledged: Option<&[u32]>,
    current: &[u32],
    policy: &CompiledPolicy,
    snapshot: &crate::discovery::FunctionsSnapshot,
) -> Option<String> {
    let stale = acknowledged?
        .iter()
        .any(|digest| current.binary_search(digest).is_err());
    stale.then(|| {
        format!(
            "{REGISTRY_CHANGED_NOTICE} {}",
            refetch_hint(policy, snapshot)
        )
    })
}

/// The frozen preloaded ids the cached snapshot cannot vouch for: frozen
/// with a contract, permitted, and absent from the snapshot. The freeze
/// fell back to `engine::functions::info` for such ids, so
/// [`preloaded_stale_notice`] judges them by that source (`live`).
pub(crate) fn unlisted_preloaded(
    frozen: Option<&std::collections::BTreeMap<String, Option<String>>>,
    snapshot: &crate::discovery::FunctionsSnapshot,
    policy: &CompiledPolicy,
) -> Vec<String> {
    frozen
        .into_iter()
        .flatten()
        .filter(|(id, digest)| {
            digest.is_some()
                && policy.offers(id)
                && crate::agents::effective_contract(id, policy, snapshot).is_none()
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// Name the profile's preloaded contracts that no longer match the live
/// registry. The frozen `<preloaded_functions>` block in the prompt is never
/// rewritten (it is the shared cache prefix), so the correction rides as an
/// appended notice, told again whenever it changes or a compaction
/// summarized the last one away. Ids whose live descriptor carries no schema
/// (`parameters: None`) are not judged.
pub(crate) fn preloaded_stale_notice(
    frozen: Option<&std::collections::BTreeMap<String, Option<String>>>,
    snapshot: &crate::discovery::FunctionsSnapshot,
    policy: &CompiledPolicy,
    live: &std::collections::BTreeMap<String, Option<String>>,
) -> Option<String> {
    let frozen = frozen?;
    let (mut changed, mut removed, mut available, mut denied) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (id, digest) in frozen {
        if !policy.offers(id) {
            if digest.is_some() {
                denied.push(id.as_str());
            }
            continue;
        }
        let descriptor = crate::agents::effective_contract(id, policy, snapshot);
        match (digest, descriptor) {
            // Not in the snapshot: `live` (see [`unlisted_preloaded`]) says
            // whether the engine still has it, and with which contract.
            (Some(frozen_digest), None) => match live.get(id) {
                Some(Some(current)) if current == frozen_digest => {}
                Some(Some(_)) => changed.push(id.as_str()),
                Some(None) => removed.push(id.as_str()),
                // Not looked up, or the lookup failed: no verdict.
                None => {}
            },
            (Some(frozen_digest), Some(d)) if d.request_schema.is_some() => {
                if crate::agents::digest_of(&d) != *frozen_digest {
                    changed.push(id.as_str());
                }
            }
            (None, Some(d)) if d.request_schema.is_some() => available.push(id.as_str()),
            _ => {}
        }
    }
    if changed.is_empty() && removed.is_empty() && available.is_empty() && denied.is_empty() {
        return None;
    }
    let list = |ids: &[&str]| {
        ids.iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut parts = Vec::new();
    if !changed.is_empty() {
        parts.push(format!("changed: {}", list(&changed)));
    }
    if !removed.is_empty() {
        parts.push(format!("no longer registered: {}", list(&removed)));
    }
    if !available.is_empty() {
        parts.push(format!("now available: {}", list(&available)));
    }
    if !denied.is_empty() {
        parts.push(format!("not permitted in this session: {}", list(&denied)));
    }
    Some(format!(
        "NOTE: preloaded function contracts in your instructions are out of date — {}. \
         {} Do not call removed or denied functions.",
        parts.join("; "),
        refetch_hint(policy, snapshot)
    ))
}

/// The concrete tool schemas this turn's dispatch policy allows: one per
/// allowed registry function, plus the harness-intercepted subscription
/// controls (virtual functions the engine's public registry intentionally
/// does not list). This is the decision surface hooks reason over,
/// independent of how tools reach the provider. `hidden` are the spawn's
/// dispatch-only grants (`TurnRecord::dispatch_only_functions`): still
/// callable by id, never a tool. The copy a bare call reaches is named by its
/// id. In native exposure every other copy gets its own name
/// ([`native_tool_name`]), listed in the returned table; other modes keep one
/// tool per id.
fn concrete_allowed_tools(
    policy: &CompiledPolicy,
    descriptors: &[crate::clients::FunctionDescriptor],
    hidden: &[String],
    expose: ExposeMode,
) -> (Vec<AgentFunction>, policy::NativeNames) {
    let mut tools = crate::functions::observe::native_control_tools(policy);
    // A hidden grant is still called by its id, so no other copy takes that name.
    let mut taken: std::collections::BTreeSet<String> = tools
        .iter()
        .map(|tool| tool.name.clone())
        .chain(hidden.iter().cloned())
        .collect();
    let mut names = policy::NativeNames::new();
    let (own, mut other): (Vec<_>, Vec<_>) = descriptors
        .iter()
        .filter(|d| {
            policy.offers_in(&d.namespace, &d.function_id) && !hidden.contains(&d.function_id)
        })
        .partition(|d| {
            d.namespace == crate::clients::engine::resolve_namespace(&d.function_id, None)
        });
    other.sort_by(|a, b| (&a.namespace, &a.function_id).cmp(&(&b.namespace, &b.function_id)));
    let tool =
        |name: String, description: String, d: &crate::clients::FunctionDescriptor| AgentFunction {
            name,
            description,
            parameters: d
                .parameters
                .clone()
                .unwrap_or_else(|| json!({ "type": "object" })),
            label: None,
            execution_mode: Some("sequential".to_string()),
        };
    for d in own {
        if taken.insert(d.function_id.clone()) {
            let description = d.description.clone().unwrap_or_default();
            tools.push(tool(d.function_id.clone(), description, d));
        }
    }
    for d in other {
        let (ns, id) = (&d.namespace, &d.function_id);
        let name = match expose {
            ExposeMode::Native => {
                let name = native_tool_name(ns, id, &taken);
                names.insert(name.clone(), (ns.clone(), id.clone()));
                name
            }
            ExposeMode::AgentCall if taken.contains(id) => continue,
            ExposeMode::AgentCall => id.clone(),
        };
        taken.insert(name.clone());
        let description = format!(
            "Runs in namespace `{ns}`. {}",
            d.description.as_deref().unwrap_or_default()
        );
        tools.push(tool(name, description, d));
    }
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    (tools, names)
}

/// The `harness::set-description` definition offered to a turn, or `None` when its policy
/// denies it or the Chat setting `descriptions.agent_writes` is off.
fn description_tool(
    policy: &CompiledPolicy,
    agent_writes: bool,
) -> Option<crate::types::model::AgentFunction> {
    (agent_writes && policy.offers(crate::description::SET_DESCRIPTION_ID))
        .then(crate::description::tool)
}

/// The `harness::todo` definition offered to a turn, or `None` when the turn may call
/// nothing or a deny glob names it.
fn todo_tool(policy: &CompiledPolicy) -> Option<crate::types::model::AgentFunction> {
    policy
        .permits_own(crate::todo::TODO_ID)
        .then(crate::todo::tool)
}

/// The native tool name of `function_id` in a namespace other than its
/// implicit one: `<namespace>::<id>`, or a head of it plus a hash of the pair
/// when that is too long or already taken; the hash is salted and retried
/// until the name is free.
fn native_tool_name(
    namespace: &str,
    function_id: &str,
    taken: &std::collections::BTreeSet<String>,
) -> String {
    // 64 = strictest provider tool-name limit. llm-router sends `::` as `__` (same length) and maps it back,
    // so a name is free only when no other tool has its wire form. `ns2` has no `_`; an id holding `__`
    // still decodes wrong (llm-router names.rs).
    let wire = |name: &str| name.replace("::", "__");
    let ns2: String = namespace
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let free = |name: &str| {
        let name = wire(name);
        !taken.iter().any(|t| wire(t) == name)
    };
    let base = format!("{ns2}::{function_id}");
    if base.len() <= 64 && free(&base) {
        return base;
    }
    let head = base[..base.floor_char_boundary(55)].trim_end_matches(':');
    // Salt 0 hashes the bare pair, so a name that was free before stays the same.
    (0u32..)
        .map(|salt| {
            let seed = match salt {
                0 => format!("{namespace}/{function_id}"),
                n => format!("{namespace}/{function_id}/{n}"),
            };
            let hash = format!("{:x}", Sha256::digest(seed.as_bytes()));
            format!("{head}-{}", &hash[..8])
        })
        .find(|name| free(name))
        .expect("`taken` is finite")
}

/// The invocation-schema surface attached to the generate request
/// (harness.md § Exposure modes). Default: the single `agent_call`
/// schema, its `description` label naming the session's response language.
/// Native: the concrete allowed tools verbatim.
fn provider_tools(
    expose: ExposeMode,
    concrete: &[crate::types::model::AgentFunction],
    response_language: Option<&ResponseLanguage>,
) -> Vec<crate::types::model::AgentFunction> {
    match expose {
        ExposeMode::AgentCall => vec![policy::agent_call_schema(response_language)],
        ExposeMode::Native => concrete.to_vec(),
    }
}

/// Streams coalesced partials into the assistant entry via
/// `session::update-message`. Failures are logged, never fatal.
struct SessionStreamSink {
    session: SessionClient,
    session_id: String,
    entry_id: String,
    turn_id: String,
}

#[async_trait]
impl StreamSink for SessionStreamSink {
    async fn on_update(&self, message: &AssistantMessage) {
        let origin = origin(&self.turn_id);
        if let Err(e) = self
            .session
            .update_message(
                &self.session_id,
                &self.entry_id,
                &message.content,
                message.usage.as_ref(),
                None,
                true,
                None,
                Some(&origin),
                None,
            )
            .await
        {
            tracing::warn!(session_id = %self.session_id, error = %e, "stream update-message failed");
        }
    }
}

impl Clone for SessionStreamSink {
    fn clone(&self) -> Self {
        Self {
            session: self.session.clone(),
            session_id: self.session_id.clone(),
            entry_id: self.entry_id.clone(),
            turn_id: self.turn_id.clone(),
        }
    }
}

pub(crate) mod alone;
#[cfg(test)]
mod stack_tests;

#[cfg(test)]
mod tests {
    fn parallel_turn(depth: u32) -> super::TurnRecord {
        let mut record = crate::types::turn::tests::record();
        record.depth = depth;
        record.options.metadata = Some(serde_json::json!({ "fs_scope": { "root": "/w" } }));
        super::mark_parallel_request(&mut record.options);
        record
    }

    fn allow(deny: &[&str]) -> crate::policy::CompiledPolicy {
        crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            deny: deny.iter().map(|d| d.to_string()).collect(),
            ..Default::default()
        }))
    }

    /// chat-ux W3.5: a send with `options.parallel` gets the notice on its
    /// turn's first step, once.
    #[test]
    fn parallel_adds_notice() {
        let record = parallel_turn(0);
        assert_eq!(
            record.options.metadata.as_ref().unwrap()["fs_scope"]["root"],
            "/w",
            "the folder stays"
        );
        let notice = super::parallel_request_notice(&record, 0, 3, &allow(&[]), &[]);
        assert_eq!(notice.as_deref(), Some(super::PARALLEL_REQUEST_NOTICE));
        assert!(
            super::PARALLEL_REQUEST_NOTICE
                .contains("start one sub-agent per part with harness::spawn")
        );
        assert_eq!(
            super::parallel_request_notice(&record, 1, 3, &allow(&[]), &[]),
            None,
            "the first step only"
        );
        let sent: Vec<crate::clients::LoadedEntry> = serde_json::from_value(serde_json::json!([{
            "entry_id": crate::ids::notice_entry_id(&record.turn_id, 0, 0),
            "custom": { "custom_type": "model_notice",
                        "data": { "kind": "parallel-request", "text": super::PARALLEL_REQUEST_NOTICE } }
        }]))
        .unwrap();
        assert_eq!(
            super::parallel_request_notice(&record, 0, 3, &allow(&[]), &sent),
            None,
            "a retried first step does not say it twice"
        );
        let plain = crate::types::turn::tests::record();
        assert_eq!(
            super::parallel_request_notice(&plain, 0, 3, &allow(&[]), &[]),
            None
        );
    }

    /// A session that may not start sub-agents ignores it: a leaf child (its
    /// policy denies harness::spawn) or one at the depth budget.
    #[test]
    fn parallel_ignored_for_leaf_child() {
        let child = parallel_turn(1);
        let leaf = allow(&crate::policy::CONTROL_PLANE_DENY);
        assert!(!leaf.allows("harness::spawn"));
        assert_eq!(
            super::parallel_request_notice(&child, 0, 3, &leaf, &[]),
            None
        );
        assert_eq!(
            super::parallel_request_notice(&parallel_turn(3), 0, 3, &allow(&[]), &[]),
            None,
            "at max_depth"
        );
        assert!(super::parallel_request_notice(&child, 0, 3, &allow(&[]), &[]).is_some());
    }

    #[test]
    fn a_regenerated_step_keeps_the_billed_generation_it_overwrites() {
        let entries = |values: serde_json::Value| -> Vec<crate::clients::LoadedEntry> {
            serde_json::from_value(values).unwrap()
        };
        let reply = serde_json::json!({"entry_id": "e_t1_2_assistant", "message": {
            "role": "assistant", "stop_reason": "end", "model": "m", "provider": "p",
            "timestamp": 1, "content": [{"type": "text", "text": "hi"}],
            "usage": {"input": 10, "output": 4, "cost_usd": 0.25}}});
        assert_eq!(
            super::superseded_generation(&entries(serde_json::json!([reply])), "t1", 2),
            Some(serde_json::json!({
                "usage": {"input": 10, "output": 4, "cost_usd": 0.25}, "model": "m",
                "provider": "p", "timestamp": 1
            }))
        );

        // Nothing billed to keep: a first delivery, a reply cut before usage,
        // or one a previous keep cleared.
        assert_eq!(super::superseded_generation(&[], "t1", 2), None);
        for usage in [serde_json::Value::Null, serde_json::json!({})] {
            let mut unbilled = reply.clone();
            unbilled["message"]["usage"] = usage;
            assert_eq!(
                super::superseded_generation(&entries(serde_json::json!([unbilled])), "t1", 2),
                None
            );
        }
    }

    #[test]
    fn an_assistant_step_carries_its_build_and_a_fingerprint_of_the_request() {
        let tools = vec![super::AgentFunction {
            name: "agent_call".into(),
            description: "Call a function".into(),
            parameters: serde_json::json!({ "type": "object" }),
            label: None,
            execution_mode: None,
        }];
        let messages = vec![serde_json::json!({ "role": "user", "content": "hi" })];
        let annotations = serde_json::Map::new();
        let origin =
            |system: &str, tools: &[super::AgentFunction], messages: &[serde_json::Value]| {
                super::generate_origin("t1", &annotations, Some(system), tools, messages)
            };

        let base = origin("be brief", &tools, &messages);
        assert_eq!(base["turn_id"], "t1");
        assert_eq!(base["build"], env!("GIT_SHA"));
        assert!(!env!("GIT_SHA").is_empty());
        assert_eq!(base["req"]["n"], 1);
        for key in ["system_sha", "tools_sha", "messages_sha"] {
            let sha = base["req"][key].as_str().unwrap();
            assert!(
                sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                "{key}: {sha}"
            );
        }

        // Same request, same fingerprint; a different system prompt moves
        // only its own digest.
        assert_eq!(base["req"], origin("be brief", &tools, &messages)["req"]);
        let changed = origin("be verbose", &tools, &messages);
        assert_ne!(base["req"]["system_sha"], changed["req"]["system_sha"]);
        for key in ["tools_sha", "messages_sha", "n"] {
            assert_eq!(base["req"][key], changed["req"][key], "{key}");
        }
        let more = [messages[0].clone(), messages[0].clone()];
        let longer = origin("be brief", &tools, &more);
        assert_ne!(base["req"]["messages_sha"], longer["req"]["messages_sha"]);
        assert_eq!(longer["req"]["n"], 2);
        assert_ne!(
            base["req"]["tools_sha"],
            origin("be brief", &[], &messages)["req"]["tools_sha"]
        );
    }

    #[test]
    fn the_request_fingerprint_ignores_key_order_and_resists_hook_annotations() {
        let forward = serde_json::json!({ "a": 1, "b": { "c": 2, "d": 3 } });
        let reversed: serde_json::Value =
            serde_json::from_str(r#"{ "b": { "d": 3, "c": 2 }, "a": 1 }"#).unwrap();
        assert_eq!(super::json_sha(&forward), super::json_sha(&reversed));

        let mut annotations = serde_json::Map::new();
        annotations.insert("build".into(), "forged".into());
        annotations.insert("req".into(), "forged".into());
        annotations.insert("memory".into(), "bank".into());
        let origin = super::generate_origin("t1", &annotations, None, &[], &[forward]);
        assert_eq!(origin["build"], env!("GIT_SHA"));
        assert!(origin["req"].is_object());
        assert_eq!(origin["memory"], "bank");
    }

    #[test]
    fn the_request_fingerprint_is_the_sha256_of_the_canonical_json() {
        // The integration runner pins the same vectors when it checks a stamped
        // entry against the request the router received.
        let messages = [serde_json::json!({ "role": "user", "content": "hi" })];
        let origin = super::generate_origin("t1", &serde_json::Map::new(), None, &[], &messages);
        assert_eq!(
            origin["req"],
            serde_json::json!({
                "system_sha": "74234e98afe7498fb5daf1f36ac2d78acc339464f950703b8c019892f982b90b",
                "tools_sha": "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
                "messages_sha": "4e79873118cd9be7a1f0308b9cd772950c5410c74ca3fe1ba2626cba009a9237",
                "n": 1,
            })
        );
    }

    fn valid_ask() -> serde_json::Value {
        serde_json::json!({ "questions": [ {
            "header": "Approach",
            "question": "Pause or end?",
            "options": [ { "label": "Pause" }, { "label": "End" } ]
        } ] })
    }

    #[test]
    fn a_refused_first_ask_still_counts_toward_one_ask_per_step() {
        let mut record = crate::types::turn::tests::record();
        let first = super::gate_ask(&mut record, false, &serde_json::json!({ "questions": [] }));
        assert!(first.is_err(), "{first:?}");
        let second = super::gate_ask(&mut record, false, &valid_ask());
        assert_eq!(
            second,
            Err(
                "only one harness::ask per step; put all your questions (up to 4) in one call"
                    .into()
            )
        );
        assert!(
            !super::ask_accepted_this_step(&record),
            "a step with only refused asks must not end the turn"
        );
    }

    #[test]
    fn an_accepted_ask_refuses_a_second_and_ends_the_turn() {
        let mut record = crate::types::turn::tests::record();
        assert!(super::gate_ask(&mut record, false, &valid_ask()).is_ok());
        let second = super::gate_ask(&mut record, false, &valid_ask());
        assert_eq!(
            second,
            Err(
                "only one harness::ask per step; put all your questions (up to 4) in one call"
                    .into()
            )
        );
        assert!(super::ask_accepted_this_step(&record));
        assert!(super::ends_after_ask(
            super::ask_accepted_this_step(&record),
            false,
            false
        ));
    }

    #[test]
    fn a_step_with_only_a_refused_ask_does_not_end_the_turn() {
        let mut record = crate::types::turn::tests::record();
        // A structured-output turn: no human to answer, so the ask is refused.
        assert!(super::gate_ask(&mut record, true, &valid_ask()).is_err());
        assert!(!super::ask_accepted_this_step(&record));
        assert!(!super::ends_after_ask(
            super::ask_accepted_this_step(&record),
            false,
            false
        ));
    }

    #[test]
    fn the_ask_markers_belong_to_one_step() {
        let mut record = crate::types::turn::tests::record();
        assert!(super::gate_ask(&mut record, false, &serde_json::json!({})).is_err());
        record.step += 1;
        assert!(!super::ask_accepted_this_step(&record));
        assert!(super::gate_ask(&mut record, false, &valid_ask()).is_ok());
        assert!(super::ask_accepted_this_step(&record));
    }

    #[test]
    fn completed_child_resolves_parent_as_cancelled_when_guarded_or_unknown() {
        use super::parent_resolution_is_cancelled as cancelled;
        assert!(!cancelled("s", Ok(None)));
        assert!(cancelled("s", Ok(Some("delete_op".into()))));
        assert!(cancelled(
            "s",
            Err(crate::error::HarnessError::Dependency(
                "state::get harness_deletion_guard: invocation timed out".into()
            ))
        ));
    }

    /// `preloaded_stale_notice` where the live lookup of every unlisted
    /// frozen id succeeded and found nothing: those ids read as removed.
    fn stale(
        frozen: Option<&std::collections::BTreeMap<String, Option<String>>>,
        snapshot: &crate::discovery::FunctionsSnapshot,
        policy: &crate::policy::CompiledPolicy,
    ) -> Option<String> {
        let live = super::unlisted_preloaded(frozen, snapshot, policy)
            .into_iter()
            .map(|id| (id, None))
            .collect();
        super::preloaded_stale_notice(frozen, snapshot, policy, &live)
    }

    #[test]
    fn a_step_ends_on_an_accepted_ask_only_without_submit_or_steering() {
        // (asked this step, submit_result in the step, steering) -> ends
        for (asked, submit, steering, ends) in [
            (true, false, false, true),
            (true, false, true, false),
            (true, true, false, false),
            (true, true, true, false),
            (false, false, false, false),
            (false, false, true, false),
            (false, true, false, false),
            (false, true, true, false),
        ] {
            assert_eq!(
                super::ends_after_ask(asked, submit, steering),
                ends,
                "asked={asked} submit={submit} steering={steering}"
            );
        }
    }

    fn snap(live: &[crate::clients::FunctionDescriptor]) -> crate::discovery::FunctionsSnapshot {
        crate::discovery::snapshot_of(live.to_vec())
    }

    use std::sync::Arc;

    use async_trait::async_trait;
    use tokio::sync::Mutex;

    use super::{
        ExposeMode, call_description, cancel_requested, concrete_allowed_tools,
        count_model_visible, dispatch_unless_stopped, reply_write_wait,
        retryable_function_result_append_error, retryable_reply_write_error,
        transient_resume_allowed, turn_step_matches,
    };

    #[test]
    fn compaction_anchor_resolves_where_the_window_opens() {
        use super::{CompactionAnchor, LoadedEntry, compaction_anchor};
        use serde_json::{Value, json};
        let msg = |id: &str| -> LoadedEntry {
            serde_json::from_value(json!({ "entry_id": id, "message": {
                "role": "user", "content": [{ "type": "text", "text": id }], "timestamp": 1
            }}))
            .unwrap()
        };
        let compaction = |id: &str, summary: &str, tail: Value| -> LoadedEntry {
            serde_json::from_value(json!({ "entry_id": id, "custom": {
                "custom_type": "compaction",
                "data": { "summary": summary, "tail_start_entry_id": tail, "tokens_before": 7 }
            }}))
            .unwrap()
        };
        let start = |path: &[LoadedEntry]| compaction_anchor("s", path).window_start;

        // Never compacted: the whole path, no summary.
        assert_eq!(
            compaction_anchor("s", &[msg("u1"), msg("u2")]),
            CompactionAnchor::default()
        );
        // Boundary on the path; the LATEST compaction wins.
        let path = [
            msg("u1"),
            compaction("c1", "old", json!("u1")),
            msg("u2"),
            compaction("c2", "new", json!("u2")),
            msg("u3"),
        ];
        assert_eq!(
            compaction_anchor("s", &path),
            CompactionAnchor {
                summary: Some("new".into()),
                window_start: 2,
                summarized_head_tokens: Some(7),
                record_index: 3,
                files: Default::default(),
            }
        );
        // The summary is in the prompt even when the boundary is off the
        // path, so thinking logged before the record is still stale.
        assert_eq!(
            compaction_anchor("s", &[msg("u1"), compaction("c1", "s", json!("gone"))]).record_index,
            1
        );
        // Null boundary: everything before the entry was summarised.
        assert_eq!(
            start(&[msg("u1"), compaction("c1", "s", Value::Null), msg("u2")]),
            2
        );
        // Boundary off the path (a hand-written entry): the whole path, never
        // an empty window that would drop the current user message.
        assert_eq!(
            start(&[msg("u1"), compaction("c1", "s", json!("gone")), msg("u2")]),
            0
        );
        // The files named before the window: none when it is the whole path,
        // nor in a record that keeps no list or one that can't be read.
        let names = json!([{ "attachment_id": "a_1", "name": "plan.md" }]);
        let files = |tail: Value, names: &Value| {
            let mut record = compaction("c1", "s", tail);
            record.custom.as_mut().unwrap().data["file_names"] = names.clone();
            json!(compaction_anchor("s", &[msg("u1"), record, msg("u2")]).files)
        };
        assert_eq!(files(Value::Null, &names), names);
        assert_eq!(files(json!("u1"), &names), names);
        assert_eq!(files(json!("gone"), &names), json!([]));
        assert_eq!(files(Value::Null, &Value::Null), json!([]));
        assert_eq!(files(Value::Null, &json!({ "a_1": "plan.md" })), json!([]));
        // Only an explicit null is the after-record boundary: a missing or
        // non-string field, or a record without a summary, is the whole path.
        let raw = |data: Value| -> LoadedEntry {
            serde_json::from_value(json!({ "entry_id": "c1", "custom": {
                "custom_type": "compaction", "data": data
            }}))
            .unwrap()
        };
        assert_eq!(
            start(&[msg("u1"), raw(json!({ "summary": "s" })), msg("u2")]),
            0
        );
        assert_eq!(
            start(&[
                msg("u1"),
                raw(json!({ "summary": "s", "tail_start_entry_id": 7 })),
                msg("u2")
            ]),
            0
        );
        assert_eq!(
            compaction_anchor(
                "s",
                &[
                    msg("u1"),
                    raw(json!({ "tail_start_entry_id": null })),
                    msg("u2")
                ]
            ),
            CompactionAnchor::default()
        );
        // A fresh session: only what follows the line, and no summary, not
        // even that of a compaction before it.
        let line = raw(crate::fresh::line(1));
        let path = [
            msg("u1"),
            compaction("c0", "old", Value::Null),
            msg("u2"),
            line,
            msg("u3"),
        ];
        assert_eq!(
            compaction_anchor("s", &path),
            CompactionAnchor {
                window_start: 4,
                record_index: 3,
                ..CompactionAnchor::default()
            }
        );
        // A compaction after the line sums up the fresh session only.
        let mut path = path.to_vec();
        path.push(compaction("c2", "new", Value::Null));
        let anchor = compaction_anchor("s", &path);
        assert_eq!(
            (anchor.summary.as_deref(), anchor.window_start),
            (Some("new"), 6)
        );
    }

    #[test]
    fn todo_notice_wanted_only_after_a_compaction_without_the_list_in_the_window() {
        use super::{LoadedEntry, compaction_anchor, todo_notice_wanted};
        use serde_json::{Value, json};
        let entry = |value: Value| -> LoadedEntry { serde_json::from_value(value).unwrap() };
        let user = |id: &str| {
            entry(json!({ "entry_id": id, "message": {
                "role": "user", "content": [{ "type": "text", "text": id }], "timestamp": 1
            }}))
        };
        let call = || {
            entry(json!({ "entry_id": "a1", "message": {
                "role": "assistant", "content": [{ "type": "function_call", "id": "c1",
                    "function_id": "harness::todo", "arguments": { "items": [] } }],
                "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 2
            }}))
        };
        let result = || {
            entry(json!({ "entry_id": "r1", "message": {
                "role": "function_result", "function_call_id": "c1", "function_id": "harness::todo",
                "content": [{ "type": "text", "text": "ok" }], "details": null,
                "is_error": false, "timestamp": 3
            }}))
        };
        let compaction = |id: &str, tail: Value| {
            entry(
                json!({ "entry_id": id, "custom": { "custom_type": "compaction",
                "data": { "summary": "S", "tail_start_entry_id": tail } } }),
            )
        };
        let notice = || {
            entry(
                json!({ "entry_id": "n1", "custom": { "custom_type": "model_notice",
                "data": { "kind": "todo", "text": "NOTE: your execution list" } } }),
            )
        };
        let wanted = |path: &[LoadedEntry]| {
            let anchor = compaction_anchor("s", path);
            let window =
                crate::window::build("s", path, anchor.window_start, &anchor.files, None, None);
            todo_notice_wanted(&anchor, path, &window)
        };

        assert!(!wanted(&[user("u1"), call(), result(), user("u2")]));
        assert!(wanted(&[
            user("u1"),
            call(),
            result(),
            compaction("k1", Value::Null),
            user("u2")
        ]));
        assert!(!wanted(&[
            user("u1"),
            call(),
            result(),
            compaction("k1", json!("a1")),
            user("u2")
        ]));
        assert!(!wanted(&[
            user("u1"),
            call(),
            result(),
            compaction("k1", Value::Null),
            notice(),
            user("u2")
        ]));
        assert!(!wanted(&[
            user("u1"),
            compaction("k1", Value::Null),
            user("u2")
        ]));
        // A second compaction cut the first notice out of the window.
        assert!(wanted(&[
            user("u1"),
            call(),
            result(),
            compaction("k1", Value::Null),
            notice(),
            user("u2"),
            compaction("k2", Value::Null),
            user("u3")
        ]));
        // A fresh session has no list from before.
        let line = entry(json!({ "entry_id": "l1", "custom": {
            "custom_type": "compaction", "data": crate::fresh::line(1) } }));
        assert!(!wanted(&[user("u1"), call(), result(), line, user("u2")]));
    }

    #[test]
    fn a_compacting_step_strips_kept_thinking_only_on_binding_models() {
        use serde_json::json;
        let assembled = |compacted: bool| -> crate::clients::context::AssembleOutput {
            serde_json::from_value(json!({
                "messages": [
                    { "role": "user", "content": [{ "type": "text", "text": "go" }], "timestamp": 1 },
                    { "role": "assistant", "content": [
                        { "type": "thinking", "text": "", "signature": "sig" },
                        { "type": "redacted_thinking", "data": "x" },
                        { "type": "function_call", "id": "c1", "function_id": "shell::exec", "arguments": {} }
                    ], "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 2 }
                ],
                "token_count": 10, "usable": 100, "effective_max_output_tokens": 10,
                "applied": { "compacted": compacted, "summary": "s" }
            }))
            .unwrap()
        };
        let thinking = |out: &crate::clients::context::AssembleOutput| {
            out.messages.iter().any(|m| match m {
                AgentMessage::Assistant(a) => a.content.iter().any(|b| {
                    matches!(
                        b,
                        ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. }
                    )
                }),
                _ => false,
            })
        };
        for model in ["claude-sonnet-5-5", "codex/gpt-6.2-sol"] {
            let mut out = assembled(true);
            assert!(super::strip_compacted_thinking(&mut out, model));
            assert!(
                !thinking(&out),
                "{model}: stale thinking would reach the request"
            );
        }
        for (compacted, model) in [(false, "claude-opus-5-5"), (true, "claude-sonnet-4-6")] {
            let mut out = assembled(compacted);
            assert!(!super::strip_compacted_thinking(&mut out, model));
            assert!(
                thinking(&out),
                "{model} compacted={compacted} keeps its thinking"
            );
        }
    }

    #[test]
    fn call_description_reads_only_the_agent_call_wrapper() {
        let blocks = vec![
            ContentBlock::FunctionCall {
                id: "c1".into(),
                function_id: "agent_call".into(),
                arguments: serde_json::json!({ "function": "x::y", "description": "look up" }),
            },
            ContentBlock::FunctionCall {
                id: "c2".into(),
                function_id: "directory::skills::create".into(),
                arguments: serde_json::json!({ "name": "s", "description": "a skill that…" }),
            },
        ];

        assert_eq!(call_description(&blocks, "c1"), Some("look up"));
        assert_eq!(call_description(&blocks, "c2"), None);
        assert_eq!(call_description(&blocks, "c3"), None);
    }
    use crate::clients::router::ChatError;
    use crate::error::HarnessError;
    use crate::types::content::ContentBlock;
    use crate::types::event::{ErrorKind, StopReason};
    use crate::types::message::{AgentMessage, CustomMessage, CustomRoleTag};
    use crate::types::turn::SkillAck;

    #[derive(Default)]
    struct FakeSkillCorrectionStore {
        entry: Arc<Mutex<Option<(String, String)>>>,
        fail_replace: bool,
    }

    #[async_trait]
    impl super::SkillCorrectionStore for FakeSkillCorrectionStore {
        async fn append_correction(
            &self,
            _session_id: &str,
            entry_id: &str,
            message: &str,
        ) -> Result<(), HarnessError> {
            let mut entry = self.entry.lock().await;
            if entry.is_none() {
                *entry = Some((entry_id.to_string(), message.to_string()));
            }
            Ok(())
        }

        async fn replace_correction(
            &self,
            _session_id: &str,
            entry_id: &str,
            message: &str,
        ) -> Result<(), HarnessError> {
            if self.fail_replace {
                return Err(HarnessError::Dependency("replace failed".into()));
            }
            let mut entry = self.entry.lock().await;
            let Some((stored_id, stored_message)) = entry.as_mut() else {
                return Err(HarnessError::Dependency("missing correction".into()));
            };
            assert_eq!(stored_id, entry_id);
            *stored_message = message.to_string();
            Ok(())
        }
    }

    #[tokio::test]
    async fn correction_redelivery_replaces_a_same_id_entry_before_acknowledging_newer_content() {
        let store = FakeSkillCorrectionStore::default();
        let mut ack = None;
        super::persist_skill_correction(
            &store,
            "s_1",
            "e_t_1_skills_0",
            "catalog B",
            &mut ack,
            SkillAck {
                generation: 2,
                fingerprint: Some("sha256:b".into()),
                ids: None,
            },
        )
        .await
        .unwrap();

        // The transcript write survived, but the process lost the record write.
        ack = None;
        super::persist_skill_correction(
            &store,
            "s_1",
            "e_t_1_skills_0",
            "catalog C",
            &mut ack,
            SkillAck {
                generation: 3,
                fingerprint: Some("sha256:c".into()),
                ids: None,
            },
        )
        .await
        .unwrap();

        assert_eq!(
            *store.entry.lock().await,
            Some(("e_t_1_skills_0".into(), "catalog C".into()))
        );
        assert_eq!(
            ack,
            Some(SkillAck {
                generation: 3,
                fingerprint: Some("sha256:c".into()),
                ids: None,
            })
        );
    }

    #[tokio::test]
    async fn correction_ack_does_not_advance_when_transcript_replacement_fails() {
        let store = FakeSkillCorrectionStore {
            entry: Arc::new(Mutex::new(Some((
                "e_t_1_skills_0".into(),
                "catalog B".into(),
            )))),
            fail_replace: true,
        };
        let mut ack = Some(SkillAck {
            generation: 2,
            fingerprint: Some("sha256:b".into()),
            ids: None,
        });

        let result = super::persist_skill_correction(
            &store,
            "s_1",
            "e_t_1_skills_0",
            "catalog C",
            &mut ack,
            SkillAck {
                generation: 3,
                fingerprint: Some("sha256:c".into()),
                ids: None,
            },
        )
        .await;

        assert!(result.is_err());
        assert_eq!(
            *store.entry.lock().await,
            Some(("e_t_1_skills_0".into(), "catalog B".into()))
        );
        assert_eq!(ack.unwrap().generation, 2);
    }

    #[test]
    fn normal_sibling_info_results_wait_for_context_validation_before_reuse() {
        let details = serde_json::json!({
            "function_id": "worker::function",
            "request_schema": { "type": "object" },
            "response_schema": { "type": "object" }
        });
        let data = crate::call::ResultData {
            content: vec![ContentBlock::text(details.to_string())],
            is_error: false,
            details,
        };
        let arguments = serde_json::json!({ "function_id": "worker::function" });
        let mut ledger = std::collections::BTreeMap::new();

        let (first, updates) =
            crate::call::prepare_info_result("call-1", &arguments, &data, &ledger, true);
        crate::call::apply_contract_updates_after_append(&mut ledger, "call-1", updates);

        let (second, updates) =
            crate::call::prepare_info_result("call-2", &arguments, &data, &ledger, true);
        assert_eq!(second.content, first.content, "a sibling result stays full");
        crate::call::apply_contract_updates_after_append(&mut ledger, "call-2", updates);

        crate::call::retain_visible_contract_sources(
            &mut ledger,
            &[serde_json::json!({
                "role": "function_result",
                "function_call_id": "call-2",
                "function_id": "engine::functions::info",
                "content": serde_json::to_value(&second.content).unwrap()
            })],
        );
        let (third, updates) =
            crate::call::prepare_info_result("call-3", &arguments, &data, &ledger, true);

        assert_eq!(
            third.content,
            vec![ContentBlock::text(
                serde_json::json!({
                    "function_id": "worker::function",
                    "contract_status": "unchanged_in_context",
                    "source_function_call_id": "call-2"
                })
                .to_string()
            )]
        );
        // The marker only counts the repeat; its source stays.
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].1.source_function_call_id, "call-2");
        assert_eq!(updates[0].1.repeats, 1);
        assert_eq!(
            first.content,
            crate::call::prepare_info_result("probe", &arguments, &data, &Default::default(), true)
                .0
                .content,
            "the first result is the full (response-schema-stripped) rendering"
        );
    }

    #[test]
    fn dispatch_only_grants_stay_callable_but_never_become_native_tools() {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["db::x".into(), "directory::skills::get".into()],
                deny: vec![],
                expose: Default::default(),
                ..Default::default()
            }));
        let descriptors = vec![
            crate::clients::FunctionDescriptor {
                function_id: "db::x".into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            },
            crate::clients::FunctionDescriptor {
                function_id: "directory::skills::get".into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            },
        ];
        let hidden = vec!["directory::skills::get".to_string()];
        let names: Vec<_> =
            concrete_allowed_tools(&policy, &descriptors, &hidden, ExposeMode::AgentCall)
                .0
                .into_iter()
                .map(|tool| tool.name)
                .collect();
        assert_eq!(names, vec!["db::x"], "the grant is not a tool");
        assert!(
            policy.allows("directory::skills::get"),
            "but it is still callable by id"
        );
    }

    #[test]
    fn normal_result_append_invalidates_a_reused_source_id_without_replacing_it() {
        use crate::types::turn::FunctionContractLedgerEntry;

        let old_source = FunctionContractLedgerEntry {
            contract_digest: "old".into(),
            source_function_call_id: "reused-call".into(),
            source_content_digest: "old-content".into(),
            eligible: true,
            repeats: 0,
        };
        let unrelated_source = FunctionContractLedgerEntry {
            contract_digest: "other".into(),
            source_function_call_id: "other-call".into(),
            source_content_digest: "other-content".into(),
            eligible: true,
            repeats: 0,
        };
        let replacement = FunctionContractLedgerEntry {
            contract_digest: "new".into(),
            source_function_call_id: "reused-call".into(),
            source_content_digest: "new-content".into(),
            eligible: false,
            repeats: 0,
        };
        let mut ledger = std::collections::BTreeMap::from([
            ("worker::function".into(), old_source),
            ("worker::other".into(), unrelated_source.clone()),
        ]);

        crate::call::apply_contract_updates_after_append(
            &mut ledger,
            "reused-call",
            vec![("worker::function".into(), replacement)],
        );

        assert_eq!(
            ledger,
            std::collections::BTreeMap::from([("worker::other".into(), unrelated_source)])
        );
    }

    #[test]
    fn a_denied_adapter_id_is_not_a_native_tool() {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".into()],
                deny: vec!["sandbox::fs::rm".into()],
                expose: crate::types::turn::ExposeMode::Native,
                ..Default::default()
            }));
        let descriptors = ["sandbox-libkrun::fs::rm", "sandbox-libkrun::fs::ls"].map(|id| {
            crate::clients::FunctionDescriptor {
                function_id: id.into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            }
        });
        let names: Vec<_> = concrete_allowed_tools(&policy, &descriptors, &[], ExposeMode::Native)
            .0
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        assert!(!names.iter().any(|name| name == "sandbox-libkrun::fs::rm"));
        assert!(names.iter().any(|name| name == "sandbox-libkrun::fs::ls"));
    }

    #[test]
    fn concrete_native_tools_are_sorted_by_function_id() {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".into()],
                deny: vec![],
                expose: crate::types::turn::ExposeMode::Native,
                ..Default::default()
            }));
        let descriptors = vec![
            crate::clients::FunctionDescriptor {
                function_id: "z::last".into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            },
            crate::clients::FunctionDescriptor {
                function_id: "a::first".into(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            },
        ];

        let names: Vec<_> = concrete_allowed_tools(&policy, &descriptors, &[], ExposeMode::Native)
            .0
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn native_tools_name_other_namespace_copies_apart() {
        use sha2::{Digest, Sha256};
        let own = crate::clients::engine::own_namespace();
        // `*shell::exec` keeps the harness control tools out of the list.
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*shell::exec".into()],
                deny: vec![],
                expose: ExposeMode::Native,
                ..Default::default()
            }));
        let d = |ns: &str, id: &str| crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: Some("run".into()),
            parameters: None,
        };
        let hash = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()))[..8].to_string();
        let long = "n".repeat(70);
        let (tools, names) = concrete_allowed_tools(
            &policy,
            &[
                d(&own, "shell::exec"),
                d("zz-a", "shell::exec"),
                d("my.box_1", "shell::exec"),
                d(&own, "zz-a::shell::exec"),
                d(&long, "shell::exec"),
            ],
            &[],
            ExposeMode::Native,
        );
        let collided = format!("zz-a::shell::exec-{}", hash("zz-a/shell::exec"));
        let shortened = format!(
            "{}-{}",
            "n".repeat(55),
            hash(&format!("{long}/shell::exec"))
        );
        let tool_names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            tool_names,
            vec![
                "my-box-1::shell::exec",
                shortened.as_str(),
                "shell::exec",
                "zz-a::shell::exec",
                collided.as_str()
            ]
        );
        assert_eq!(
            names.get(&collided),
            Some(&("zz-a".to_string(), "shell::exec".to_string()))
        );
        assert_eq!(
            names.get("my-box-1::shell::exec"),
            Some(&("my.box_1".to_string(), "shell::exec".to_string()))
        );
        assert_eq!(names.len(), 3);
        assert!(
            tools
                .iter()
                .find(|t| t.name == collided)
                .unwrap()
                .description
                .starts_with("Runs in namespace `zz-a`. ")
        );
    }

    #[test]
    fn native_names_stay_apart_in_their_wire_form() {
        let own = crate::clients::engine::own_namespace();
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*b::exec".into()],
                deny: vec![],
                expose: ExposeMode::Native,
                ..Default::default()
            }));
        let d = |ns: &str, id: &str| crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: None,
            parameters: None,
        };
        let (tools, names) = concrete_allowed_tools(
            &policy,
            &[d(&own, "zz__b::exec"), d("zz", "b::exec")],
            &[],
            ExposeMode::Native,
        );
        // llm-router sends `::` as `__`, so `zz::b::exec` would reach the provider as the own tool's name.
        let wire: std::collections::BTreeSet<String> =
            tools.iter().map(|t| t.name.replace("::", "__")).collect();
        assert_eq!(wire.len(), 2);
        // A reply for the own tool decodes to `zz::b::exec`; it must not reach zz's copy.
        assert_eq!(names.get("zz::b::exec"), None);
        assert_eq!(
            names.values().collect::<Vec<_>>(),
            vec![&("zz".to_string(), "b::exec".to_string())]
        );
    }

    #[test]
    fn a_taken_hashed_native_name_is_not_reused() {
        use sha2::{Digest, Sha256};
        let own = crate::clients::engine::own_namespace();
        // The own namespace already holds zz's hashed fallback name.
        let reserved = format!(
            "zz::b::exec-{}",
            &format!("{:x}", Sha256::digest(b"zz/b::exec"))[..8]
        );
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*b::exec".into(), reserved.clone()],
                deny: vec![],
                expose: ExposeMode::Native,
                ..Default::default()
            }));
        let d = |ns: &str, id: &str| crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: None,
            parameters: None,
        };
        let (tools, names) = concrete_allowed_tools(
            &policy,
            &[
                d(&own, "zz__b::exec"),
                d(&own, &reserved),
                d("zz", "b::exec"),
            ],
            &[],
            ExposeMode::Native,
        );
        let wire: std::collections::BTreeSet<String> =
            tools.iter().map(|t| t.name.replace("::", "__")).collect();
        assert_eq!(wire.len(), 3);
        // A call to the own `reserved` tool must not be sent to zz.
        assert_eq!(names.get(&reserved), None);
        assert_eq!(
            names.values().collect::<Vec<_>>(),
            vec![&("zz".to_string(), "b::exec".to_string())]
        );
        assert!(tools.iter().all(|t| t.name.len() <= 64));
    }

    #[test]
    fn other_modes_keep_one_tool_per_id_own_copy_first() {
        let own = crate::clients::engine::own_namespace();
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*shell::exec".into(), "only::there".into()],
                deny: vec![],
                expose: ExposeMode::AgentCall,
                ..Default::default()
            }));
        let d = |ns: &str, id: &str, description: &str| crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: ns.into(),
            description: Some(description.into()),
            parameters: None,
        };
        let (tools, names) = concrete_allowed_tools(
            &policy,
            &[
                d("zz-a", "shell::exec", "theirs"),
                d(&own, "shell::exec", "ours"),
                d("zz-a", "only::there", "theirs"),
            ],
            &[],
            ExposeMode::AgentCall,
        );
        let tools: Vec<(&str, &str)> = tools
            .iter()
            .map(|t| (t.name.as_str(), t.description.as_str()))
            .collect();
        assert_eq!(
            tools,
            vec![
                ("only::there", "Runs in namespace `zz-a`. theirs"),
                ("shell::exec", "ours")
            ]
        );
        assert!(names.is_empty());
    }

    #[test]
    fn estimated_prompt_categories_split_and_clamp_named_skills() {
        let breakdown = crate::clients::context::AssembleBreakdown {
            system_prompt_tokens: 10,
            by_part: Some(std::collections::BTreeMap::from([("skills".into(), 4)])),
            ..Default::default()
        };
        assert_eq!(super::estimated_prompt_categories(&breakdown), (6, 4, None));

        let oversized = crate::clients::context::AssembleBreakdown {
            by_part: Some(std::collections::BTreeMap::from([("skills".into(), 14)])),
            ..breakdown
        };
        assert_eq!(
            super::estimated_prompt_categories(&oversized),
            (0, 10, None)
        );
    }

    /// chat-ux W1.1: the summary comes out of the prompt; the categories'
    /// sum is the prompt's estimate as before.
    #[test]
    fn categories_sum_is_unchanged_with_summary() {
        let breakdown = crate::clients::context::AssembleBreakdown {
            system_prompt_tokens: 10_400,
            summary_tokens: Some(2_400),
            by_part: Some(std::collections::BTreeMap::from([("skills".into(), 5_400)])),
            ..Default::default()
        };
        let (system_prompt, skills, summary) = super::estimated_prompt_categories(&breakdown);
        assert_eq!(
            (system_prompt, skills, summary),
            (2_600, 5_400, Some(2_400))
        );
        assert_eq!(system_prompt + skills + summary.unwrap(), 10_400);

        // No summary in the window: reported, as 0.
        let none = crate::clients::context::AssembleBreakdown {
            summary_tokens: Some(0),
            ..breakdown.clone()
        };
        assert_eq!(
            super::estimated_prompt_categories(&none),
            (5_000, 5_400, Some(0))
        );
        // A summary larger than what is left of the prompt is clamped.
        let clamped = crate::clients::context::AssembleBreakdown {
            summary_tokens: Some(9_000),
            ..breakdown
        };
        assert_eq!(
            super::estimated_prompt_categories(&clamped),
            (0, 5_400, Some(5_000))
        );
    }

    #[test]
    fn older_context_manager_leaves_summary_absent() {
        // A context-manager before 1.4.0 answers no `summary_tokens`.
        let breakdown: crate::clients::context::AssembleBreakdown =
            serde_json::from_value(serde_json::json!({
                "system_prompt_tokens": 8_000,
                "tools_tokens": 1_100,
                "by_role": { "user": 10, "assistant": 0, "function_result": 0, "custom": 0 },
                "estimator": "heuristic"
            }))
            .unwrap();
        assert_eq!(breakdown.summary_tokens, None);
        let (system_prompt, _, summary) = super::estimated_prompt_categories(&breakdown);
        assert_eq!((system_prompt, summary), (8_000, None));
        let categories = crate::context_snapshot::SnapshotCategoriesV1 {
            system_prompt,
            summary,
            ..Default::default()
        };
        let wire = serde_json::to_value(&categories).unwrap();
        assert!(wire.get("summary").is_none(), "{wire}");
    }

    #[test]
    fn skill_baseline_sits_between_identity_and_runtime_guidance() {
        assert_eq!(
            super::compose_system_prompt(Some("identity"), Some("skill index"), Some("runtime")),
            "identity\n\nskill index\n\nruntime"
        );
        assert_eq!(
            super::compose_system_prompt(Some("identity\n"), None, Some("runtime")),
            "identity\n\nruntime"
        );
        assert_eq!(
            super::compose_system_prompt(None, None, Some("runtime")),
            "runtime"
        );
        // The stable prefix is the same composition minus the runtime aid.
        assert_eq!(
            super::compose_system_prompt(Some("identity"), Some("skill index"), None),
            "identity\n\nskill index"
        );
    }

    /// Prevents: a model guessing the response language from the username
    /// in the working directory (an English session labelled in Spanish).
    /// The aid names it right after the directory; pinning it later changes
    /// the aid, so it reaches the model as a runtime-context notice.
    #[test]
    fn runtime_context_names_the_response_language_after_the_working_directory() {
        let english = super::ResponseLanguage {
            code: "eng".into(),
            name: "English".into(),
        };
        let named = super::runtime_context_aid(
            "s_1",
            Some("/home/sergio/app"),
            crate::filesystem_scope::FilesystemBoundary::Workspace,
            Some(&english),
            None,
            None,
            None,
            None,
        );
        let lines: Vec<&str> = named.lines().collect();
        assert_eq!(lines[1], "Your working directory is /home/sergio/app.");
        assert!(
            lines[2].starts_with("Response language: English (from the user's first message).")
        );
        let unknown = super::runtime_context_aid(
            "s_1",
            Some("/home/sergio/app"),
            crate::filesystem_scope::FilesystemBoundary::Workspace,
            None,
            None,
            None,
            None,
            None,
        );
        assert!(
            !unknown.contains("Response language"),
            "an unpinned session's runtime context is unchanged"
        );
        let notice = super::runtime_change_notice(&unknown, &named, None).expect("pinned later");
        assert!(notice.contains("Response language: English"));
    }

    /// Prevents: composer run settings missing from the model's session
    /// context, sitting anywhere but right after the response language, or
    /// changing an aid that has none (byte-identical prompts).
    #[test]
    fn runtime_context_names_composer_args_after_the_response_language() {
        let english = super::ResponseLanguage {
            code: "eng".into(),
            name: "English".into(),
        };
        let aid = |args: Option<&str>| {
            super::runtime_context_aid(
                "s_1",
                Some("/w"),
                crate::filesystem_scope::FilesystemBoundary::Workspace,
                Some(&english),
                args,
                None,
                None,
                None,
            )
        };
        let plain = aid(None);
        assert!(!plain.contains("Composer args"));
        let picked = aid(Some("approve=on finish=pr"));
        let lines: Vec<&str> = picked.lines().collect();
        assert!(lines[2].starts_with("Response language: English"));
        assert_eq!(
            lines[3],
            crate::composer_args::runtime_line("approve=on finish=pr")
        );
        assert!(
            lines[4].starts_with("Function dispatch"),
            "before the policy aid"
        );
        assert_eq!(
            aid(Some("none")).lines().nth(3),
            Some("Composer args: none (the person cleared their composer settings).")
        );

        // A pick changed after the first step: told once, as the whole aid.
        let notice = super::runtime_change_notice(&plain, &picked, None).expect("changed");
        assert!(notice.ends_with(&picked));
        assert_eq!(
            super::runtime_change_notice(&plain, &picked, Some(&notice)),
            None
        );
        let cleared = aid(Some("none"));
        let again = super::runtime_change_notice(&plain, &cleared, Some(&notice)).expect("cleared");
        assert!(again.contains("Composer args: none"));
        // An entry removed outright (not `{}`): the notice merely lacks the line.
        let removed = super::runtime_change_notice(&plain, &plain, Some(&notice)).expect("removed");
        assert!(!removed.contains("Composer args"));
    }

    #[test]
    fn the_agent_call_tool_names_the_response_language() {
        let english = super::ResponseLanguage {
            code: "eng".into(),
            name: "English".into(),
        };
        let label = |language: Option<&super::ResponseLanguage>| {
            super::provider_tools(super::ExposeMode::AgentCall, &[], language)[0].parameters
                ["properties"]["description"]["description"]
                .as_str()
                .unwrap()
                .to_string()
        };
        assert!(label(Some(&english)).contains("written in English."));
        assert!(label(None).contains("named in the session context"));
        assert!(super::provider_tools(super::ExposeMode::Native, &[], Some(&english)).is_empty());
    }

    /// Prevents: a seeded block forking the stable prefix every
    /// default-identity session shares (MOT-4851), or riding after the
    /// session id where no other conversation can read it from the cache
    /// (chat-ux W3.7): it is a cache section of its own between the two.
    #[test]
    fn seeded_contracts_are_a_cache_section_between_the_stable_prefix_and_the_aid() {
        let record = |seeded: Option<&str>| -> crate::types::turn::TurnRecord {
            serde_json::from_value(serde_json::json!({
                "turn_id": "t_1", "session_id": "s_1", "status": "running",
                "step": 0, "turn_count": 0, "depth": 1,
                "options": { "model": "m", "max_turns": 16, "seeded_contracts": seeded },
                "created_at": 1, "updated_at": 1
            }))
            .unwrap()
        };
        let block = "<preloaded_functions>\n### `state::get`\n</preloaded_functions>";
        let aid = |session_id: &str, seeded: Option<&str>| {
            super::runtime_context_aid(
                session_id,
                None,
                crate::filesystem_scope::FilesystemBoundary::Workspace,
                None,
                None,
                None,
                None,
                seeded,
            )
        };
        let (plain_stable, plain_full) = super::with_runtime_context(
            Some("identity".into()),
            &record(None),
            &[],
            None,
            &aid("s_1", None),
        );
        assert!(!plain_full.unwrap().contains("preloaded_functions"));
        let sections = |session_id: &str| {
            let (stable, full) = super::with_runtime_context(
                Some("identity".into()),
                &record(Some(block)),
                &[],
                Some(block),
                &aid(session_id, None),
            );
            let full = full.unwrap();
            assert_eq!(stable, plain_stable);
            assert_eq!(
                full,
                format!("identity\n\n{block}\n\n{}", aid(session_id, None))
            );
            let (head, rest) = super::split_prompt_sections(&full, &stable).unwrap();
            let sections = super::prompt_sections(head, rest, Some(block));
            let joined: Vec<&str> = sections
                .as_array()
                .unwrap()
                .iter()
                .map(|section| section["text"].as_str().unwrap())
                .collect();
            assert_eq!(joined.join("\n\n"), full);
            sections
        };
        let one = sections("s_1");
        assert_eq!(
            one,
            serde_json::json!([
                { "text": "identity", "cache_boundary": true },
                { "text": block, "cache_boundary": true },
                { "text": aid("s_1", None), "cache_boundary": false },
            ])
        );
        // Another conversation with the same block shares both cached sections.
        let two = sections("s_2");
        assert_eq!(one[0], two[0]);
        assert_eq!(one[1], two[1]);
        assert_ne!(one[2], two[2]);
    }

    /// Prevents: a session whose frozen runtime context already closes with
    /// the seeded block (before 1.15) getting the block twice, or a moved
    /// prompt: it keeps the old layout, two sections.
    #[test]
    fn a_seeded_block_frozen_in_the_aid_stays_there() {
        let block = "<preloaded_functions>\n### `state::get`\n</preloaded_functions>";
        let legacy = format!("Your session id is s_1.\n\n{block}");
        assert!(super::seeded_rides_in_aid(Some(&legacy), Some(block)));
        assert!(!super::seeded_rides_in_aid(
            Some("Your session id is s_1."),
            Some(block)
        ));
        assert!(!super::seeded_rides_in_aid(None, Some(block)));
        assert!(!super::seeded_rides_in_aid(Some(&legacy), None));
        assert_eq!(
            super::prompt_sections("identity", &legacy, Some(block)),
            serde_json::json!([
                { "text": "identity", "cache_boundary": true },
                { "text": legacy, "cache_boundary": false },
            ])
        );
        assert_eq!(
            super::prompt_sections("identity", "Your session id is s_1.", None),
            serde_json::json!([
                { "text": "identity", "cache_boundary": true },
                { "text": "Your session id is s_1.", "cache_boundary": false },
            ])
        );
    }

    /// Prevents: the static prompts hooks inject riding after the per-session
    /// aid, where every session pays them uncached although their bytes are
    /// the same in all of them.
    #[test]
    fn static_hook_prompts_sit_in_the_stable_prefix_before_the_aid() {
        let record: crate::types::turn::TurnRecord = serde_json::from_value(serde_json::json!({
            "turn_id": "t_1", "session_id": "s_1", "status": "running",
            "step": 0, "turn_count": 0, "depth": 1,
            "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        }))
        .unwrap();
        let hook = |inject_prompt: Option<&str>| crate::hooks::HookBinding {
            observer_id: "o_memory".into(),
            target: "memory::hook".into(),
            inject_prompt: inject_prompt.map(str::to_string),
            functions: None,
            sessions: None,
            payload: None,
            result_into: None,
            retry_prompt: None,
            priority: 0,
            timeout_ms: 1_000,
            fail_closed: false,
            input: None,
        };
        let bindings = [hook(Some("memory rules")), hook(None)];
        let (stable, full) = super::with_runtime_context(
            Some("identity".into()),
            &record,
            &bindings,
            None,
            "Your session id is s_1.",
        );
        assert_eq!(stable, "identity\n\nmemory rules");
        let full = full.unwrap();
        assert_eq!(full, format!("{stable}\n\nYour session id is s_1."));
        let (head, rest) = super::split_prompt_sections(&full, &stable).unwrap();
        assert_eq!(head, stable);
        assert_eq!(rest, "Your session id is s_1.");
        // Without a profile prompt the hook text still leads the aid.
        let (stable, full) = super::with_runtime_context(None, &record, &bindings, None, "aid");
        assert_eq!(stable, "memory rules");
        assert_eq!(full.as_deref(), Some("memory rules\n\naid"));
        let (stable, full) = super::with_runtime_context(None, &record, &[], None, "aid");
        assert_eq!((stable.as_str(), full.as_deref()), ("", Some("aid")));
    }

    /// Prevents: the model reading its working directory as an access
    /// boundary when the worker only uses it to anchor relative paths
    /// (MOT-5167).
    #[test]
    fn working_directory_line_says_when_it_is_not_a_boundary() {
        use crate::filesystem_scope::FilesystemBoundary::*;
        let aid = |boundary| {
            super::runtime_context_aid("s_1", Some("/w"), boundary, None, None, None, None, None)
        };
        assert!(aid(Workspace).contains("Your working directory is /w.\n"));
        assert!(aid(ConfiguredRoots).contains(
            "Your working directory is /w (default directory, not an access boundary).\n"
        ));
    }

    /// Prevents: agent commits landing without the harness co-author trailer
    /// naming the turn's model, or carrying it once an operator opted out
    /// (MOT-5364).
    #[test]
    fn co_author_line_names_the_turn_model_only_when_enabled() {
        let aid = |co_author| {
            super::runtime_context_aid(
                "s_1",
                None,
                crate::filesystem_scope::FilesystemBoundary::Workspace,
                None,
                None,
                None,
                co_author,
                None,
            )
        };
        assert!(aid(Some("claude-opus-5-5")).ends_with(
            "\nEnd every git commit message you write with a blank line, then the trailer `Co-authored-by: iii harness (claude-opus-5-5) <noreply@iii.dev>`."
        ));
        assert!(!aid(None).contains("Co-authored-by"));
    }

    /// Prevents: a runtime context that changed after it was frozen into the
    /// system prompt (a re-seeded contract block included) never reaching the
    /// model, or reaching it again on every step (MOT-4845).
    #[test]
    fn runtime_change_notice_carries_the_whole_changed_aid_once() {
        let aid = |seeded: Option<&str>| {
            super::runtime_context_aid(
                "s_1",
                None,
                crate::filesystem_scope::FilesystemBoundary::Workspace,
                None,
                None,
                None,
                None,
                seeded,
            )
        };
        let frozen = aid(None);
        assert_eq!(super::runtime_change_notice(&frozen, &frozen, None), None);

        let block = "<preloaded_functions>\n### `state::get`\n</preloaded_functions>";
        let changed = aid(Some(block));
        let notice = super::runtime_change_notice(&frozen, &changed, None).expect("seeded change");
        assert!(notice.ends_with(&changed));
        // Already told: the persisted notice stands.
        assert_eq!(
            super::runtime_change_notice(&frozen, &changed, Some(&notice)),
            None
        );
        // Back to the frozen aid after that notice: told again.
        let back = super::runtime_change_notice(&frozen, &frozen, Some(&notice)).expect("reverted");
        assert!(back.ends_with(&frozen));
        assert!(!back.contains("preloaded_functions"));
    }

    #[test]
    fn split_prompt_sections_rejoins_byte_exact_or_bails() {
        let stable = "identity\n\nskill index";
        let full = format!("{stable}\n\nYour session id is s_1.\n\n# Conversation summary\n\nold");
        let (head, rest) = super::split_prompt_sections(&full, stable).unwrap();
        assert_eq!(format!("{head}\n\n{rest}"), full);
        assert!(rest.starts_with("Your session id"));
        // A hook that rewrote the head, an empty prefix, or no join after the
        // prefix: no sections.
        assert!(super::split_prompt_sections("rewritten\n\nruntime", stable).is_none());
        assert!(super::split_prompt_sections("runtime", "").is_none());
        assert!(super::split_prompt_sections(stable, stable).is_none());
    }

    #[test]
    fn authorized_virtual_controls_are_not_removed_by_public_catalog() {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["harness::observe".into(), "harness::unobserve".into()],
                deny: vec![],
                expose: crate::types::turn::ExposeMode::Native,
                ..Default::default()
            }));
        let public_catalog = crate::discovery::snapshot_of(vec![]);
        let (tools, _) =
            concrete_allowed_tools(&policy, &public_catalog.functions, &[], ExposeMode::Native);
        assert_eq!(tools.len(), 2, "both controls are effectively offered");
        let frozen = tools
            .iter()
            .map(|tool| {
                (
                    tool.name.clone(),
                    Some(crate::agents::contract_digest(
                        &tool.name,
                        Some(&tool.description),
                        Some(tool.parameters.clone()),
                    )),
                )
            })
            .collect();
        let notice = stale(Some(&frozen), &public_catalog, &policy);
        assert!(
            notice.is_none(),
            "authorized effective contracts must not be removed by the public catalog: {notice:?}"
        );
    }

    #[test]
    fn preloaded_stale_notice_names_changed_removed_and_now_available_only() {
        let policy =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".into()],
                ..Default::default()
            }));
        use crate::clients::FunctionDescriptor;
        let schema =
            serde_json::json!({ "type": "object", "properties": { "k": { "type": "string" } } });
        let descriptor =
            |id: &str, desc: &str, params: Option<serde_json::Value>| FunctionDescriptor {
                function_id: id.into(),
                namespace: "default".into(),
                description: Some(desc.into()),
                parameters: params,
            };
        let digest = |id: &str, desc: &str| {
            Some(crate::agents::contract_digest(
                id,
                Some(desc),
                Some(schema.clone()),
            ))
        };
        let frozen = std::collections::BTreeMap::from([
            ("same::fn".to_string(), digest("same::fn", "unchanged")),
            ("changed::fn".to_string(), digest("changed::fn", "old text")),
            ("gone::fn".to_string(), digest("gone::fn", "was here")),
            (
                "unjudged::fn".to_string(),
                digest("unjudged::fn", "no live schema"),
            ),
            ("late::fn".to_string(), None),
            ("still_missing::fn".to_string(), None),
        ]);
        let live = vec![
            descriptor("same::fn", "unchanged", Some(schema.clone())),
            descriptor("changed::fn", "new text", Some(schema.clone())),
            descriptor("unjudged::fn", "different but unhydrated", None),
            descriptor("late::fn", "now registered", Some(schema.clone())),
            descriptor("unrelated::fn", "never preloaded", Some(schema.clone())),
        ];
        let mut snapshot = snap(&live);
        snapshot
            .internal_ids
            .insert("engine::functions::info".to_string());
        let notice = stale(Some(&frozen), &snapshot, &policy).unwrap();
        assert_eq!(
            notice,
            "NOTE: preloaded function contracts in your instructions are out of date — \
             changed: `changed::fn`; no longer registered: `gone::fn`; now available: `late::fn`. \
             Re-fetch the contracts you rely on with engine::functions::info before calling them. \
             Do not call removed or denied functions."
        );
        // Nothing frozen, or nothing drifted: no notice.
        assert!(stale(None, &snapshot, &policy).is_none());
        let steady = std::collections::BTreeMap::from([(
            "same::fn".to_string(),
            digest("same::fn", "unchanged"),
        )]);
        assert!(stale(Some(&steady), &snapshot, &policy).is_none());
    }

    #[test]
    fn llm_failure_preserves_router_contract_and_runtime_attribution() {
        let error = ChatError {
            code: Some("router/provider_unavailable".into()),
            message: "Provider unavailable.".into(),
            detail: Some("provider openai stream function was not found".into()),
            kind: Some(ErrorKind::Transient),
            retryable: Some(true),
            error_details: None,
        };
        let failure = super::llm_failure_info(
            Some(&error),
            Some(ErrorKind::Permanent),
            Some("openai"),
            Some("gpt-test"),
        );

        assert_eq!(failure.code, "router/provider_unavailable");
        assert_eq!(failure.kind, Some(ErrorKind::Transient));
        assert!(failure.retryable);
        assert_eq!(
            failure.detail,
            Some("provider openai stream function was not found")
        );
        assert_eq!(failure.provider, Some("openai"));
        assert_eq!(failure.model, Some("gpt-test"));
        assert_eq!(super::failure_class(failure), "llm.transient");
    }

    #[test]
    fn a_usage_limit_fails_the_turn_without_a_resume_and_names_the_account() {
        let limit = crate::types::message::ErrorDetails {
            usage_limit: true,
            window: Some("five_hour".into()),
            resets_at_ms: Some(1_700_000_000_000),
        };
        let error = ChatError {
            code: Some("router/provider_rate_limited".into()),
            message: "Limited.".into(),
            detail: None,
            kind: Some(ErrorKind::RateLimited),
            retryable: Some(true),
            error_details: Some(limit),
        };
        let failure = super::llm_failure_info(Some(&error), None, None, None);
        assert_eq!(failure.code, "llm.usage_limit");
        assert!(!failure.retryable, "a usage limit is never resumed");
        assert!(!transient_resume_allowed(failure.retryable, 0, 3, 1, 16));
        assert_eq!(super::failure_class(failure), "llm.rate_limited");
        assert_eq!(
            super::failure_presentation("Limited.", failure).summary,
            "This Claude Code account reached its usage limit."
        );
        // Another provider's limit keeps the code and offers no account.
        let other = super::llm_failure_info(Some(&error), None, Some("antigravity"), None);
        assert_eq!(other.code, "llm.usage_limit");
        let presentation = super::failure_presentation("Limited.", other);
        assert_eq!(
            presentation.summary,
            "The provider's plan reached its usage limit."
        );
        assert!(
            presentation
                .next_actions
                .iter()
                .all(|action| !action.contains("account")),
            "{:?}",
            presentation.next_actions
        );
        let claude = super::llm_failure_info(Some(&error), None, Some("claude-code"), None);
        assert_eq!(
            super::failure_presentation("Limited.", claude).summary,
            "This Claude Code account reached its usage limit."
        );

        let mut record = crate::types::turn::tests::record();
        record.account = Some(crate::accounts::TurnAccount {
            id: "work".into(),
            source: crate::accounts::AccountSource::Project,
            project_id: None,
            family: None,
            name: None,
            why: None,
        });
        assert_eq!(
            serde_json::to_value(super::stored_failure(&record, failure)).unwrap(),
            serde_json::json!({
                "code": "llm.usage_limit",
                "retryable": false,
                "details": {
                    "usage_limit": true,
                    "window": "five_hour",
                    "resets_at_ms": 1_700_000_000_000u64,
                    "account": "work"
                }
            })
        );

        // A plain rate limit (no usage limit) stays retryable and detail-less.
        let plain = ChatError {
            error_details: Some(crate::types::message::ErrorDetails::default()),
            ..error
        };
        let failure = super::llm_failure_info(Some(&plain), None, None, None);
        assert_eq!(failure.code, "router/provider_rate_limited");
        assert!(failure.retryable);
        assert_eq!(super::stored_failure(&record, failure).details, None);
    }

    #[test]
    fn a_pin_to_a_gone_account_names_it_in_the_failure() {
        let mut record = crate::types::turn::tests::record();
        record.account = Some(crate::accounts::TurnAccount {
            id: "old".into(),
            source: crate::accounts::AccountSource::Session,
            project_id: None,
            family: None,
            name: None,
            why: None,
        });
        let stored = super::stored_failure(&record, super::UNKNOWN_ACCOUNT_FAILURE);
        assert_eq!(stored.code, "harness.unknown_account");
        assert!(!stored.retryable);
        assert_eq!(
            stored
                .details
                .and_then(|details| details.account)
                .as_deref(),
            Some("old")
        );
        // Any other failure of an account's turn carries no details.
        assert_eq!(
            super::stored_failure(&record, super::INTERNAL_FAILURE).details,
            None
        );
    }

    // Prevents: a missing sign-in that only the provider's own words tell.
    #[test]
    fn a_stored_failure_says_that_a_sign_in_is_missing() {
        let stored = |code: Option<&str>| {
            let error = ChatError {
                code: code.map(Into::into),
                message: "sign in".into(),
                detail: None,
                kind: Some(ErrorKind::AuthExpired),
                retryable: None,
                error_details: None,
            };
            let stored = super::llm_failure_info(Some(&error), None, None, None).stored();
            (
                stored.code,
                stored.details.map(|details| details.signed_out),
            )
        };
        let own = Some("invalid_api_key");
        assert_eq!(stored(own), ("invalid_api_key".into(), Some(true)));
        assert_eq!(stored(None), ("llm.auth_expired".into(), None));
    }

    #[test]
    fn a_stored_failure_keeps_the_code_and_whether_a_retry_may_succeed() {
        let error = ChatError {
            code: Some("router/provider_transient".into()),
            message: "The provider temporarily failed.".into(),
            detail: None,
            kind: Some(ErrorKind::Transient),
            retryable: None,
            error_details: None,
        };
        let failure = super::llm_failure_info(Some(&error), None, None, None);
        assert_eq!(
            failure.stored(),
            crate::types::turn::TurnFailure {
                code: "router/provider_transient".into(),
                retryable: true,
                details: None,
            }
        );
        assert_eq!(
            super::INTERNAL_FAILURE.stored(),
            crate::types::turn::TurnFailure {
                code: "harness.turn_internal".into(),
                retryable: false,
                details: None,
            }
        );
    }

    #[test]
    fn router_code_selects_a_friendly_summary_and_actions() {
        let error = ChatError {
            code: Some("router/provider_unavailable".into()),
            message: "legacy raw provider text".into(),
            detail: Some("legacy raw provider text".into()),
            kind: Some(ErrorKind::Transient),
            retryable: Some(true),
            error_details: None,
        };
        let failure = super::llm_failure_info(Some(&error), None, Some("openai"), Some("gpt-test"));
        let presentation = super::failure_presentation(&error.message, failure);

        assert_eq!(
            presentation.summary,
            "The selected provider is temporarily unavailable."
        );
        assert_eq!(
            presentation.next_actions,
            vec![
                "Retry the turn in a moment.",
                "Choose another available provider or model."
            ]
        );
    }

    /// Prevents: the router's own stream budget being resumed (every resume
    /// meets the same budget) or shown as a provider rejection.
    #[test]
    fn router_stream_timeout_is_not_resumed_and_names_the_setting() {
        let error = ChatError {
            code: Some("router/stream_timeout".into()),
            message: "raw router text".into(),
            detail: None,
            kind: Some(ErrorKind::Permanent),
            retryable: Some(false),
            error_details: None,
        };
        let failure = super::llm_failure_info(Some(&error), None, Some("openai-codex"), Some("m"));
        assert!(!transient_resume_allowed(failure.retryable, 0, 3, 1, 16));
        let presentation = super::failure_presentation(&error.message, failure);
        assert_eq!(
            presentation.summary,
            "The response ran past the LLM Router stream time limit."
        );
        assert!(presentation.next_actions[0].contains("stream_timeout_ms"));
    }

    #[test]
    fn assembly_overflow_preserves_context_class_and_recovery_actions() {
        let failure = super::CONTEXT_OVERFLOW_FAILURE;
        assert_eq!(super::failure_class(failure), "llm.context_overflow");
        assert!(!failure.retryable);
        let presentation =
            super::failure_presentation("context/overflow: 214000 > 124000", failure);
        assert_eq!(
            presentation.summary,
            "The conversation could not be compacted to fit the selected model."
        );
        assert!(presentation.next_actions[0].contains("before switching again"));
        assert!(presentation.next_actions[1].contains("new conversation"));
    }

    /// Prevents: a model missing from the catalog reporting as a context
    /// overflow ("could not be compacted"), which sends the user and the
    /// usage reports after the wrong cause.
    #[test]
    fn an_unknown_model_has_its_own_class_and_copy() {
        let failure = super::UNKNOWN_MODEL_FAILURE;
        assert_eq!(super::failure_class(failure), "llm.unknown_model");
        let presentation = super::failure_presentation("context/overflow: 9000 > 4000", failure);
        assert_eq!(
            presentation.summary,
            "The selected model is not in the model catalog."
        );
    }

    #[test]
    fn an_unclassified_failure_is_unknown() {
        assert_eq!(super::failure_class(super::INTERNAL_FAILURE), "llm.unknown");
        let retryable = super::FailureInfo {
            retryable: true,
            ..super::INTERNAL_FAILURE
        };
        assert_eq!(super::failure_class(retryable), "llm.transient");
    }

    #[test]
    fn generic_permanent_presentation_has_stable_copy() {
        let error = ChatError {
            code: Some("provider/custom_rejection".into()),
            message: "raw rejection".into(),
            detail: Some("raw rejection with upstream diagnostics".into()),
            kind: Some(ErrorKind::Permanent),
            retryable: Some(false),
            error_details: None,
        };
        let failure = super::llm_failure_info(Some(&error), None, None, Some("m"));
        let presentation = super::failure_presentation(&error.message, failure);

        assert_eq!(presentation.summary, "The provider rejected this request.");
        assert_eq!(
            presentation.next_actions,
            vec!["Review the selected model and provider settings, then try again."]
        );
        assert_eq!(super::failure_class(failure), "llm.permanent");
    }

    #[test]
    fn only_the_exact_current_turn_step_is_executable() {
        assert!(!turn_step_matches("t_current", 4, "t_stale", 4));
        assert!(!turn_step_matches("t_current", 4, "t_current", 3));
        assert!(turn_step_matches("t_current", 4, "t_current", 4));
        assert!(!turn_step_matches("t_current", 4, "t_current", 5));
    }

    #[test]
    fn function_result_append_retries_only_dependency_registration_races() {
        assert!(retryable_function_result_append_error(
            &HarnessError::Dependency(
                "session::append: remote error (function_not_found): Function not found".into(),
            )
        ));
        assert!(retryable_function_result_append_error(
            &HarnessError::Dependency("session::append: iii is not connected".into())
        ));
        // A slow store (cold replay of a large transcript) times the append
        // out; the append is idempotent on entry_id, so it retries.
        assert!(retryable_function_result_append_error(
            &HarnessError::Dependency("session::append: invocation timed out".into())
        ));
        // The store went away during the append.
        assert!(retryable_function_result_append_error(
            &HarnessError::Dependency(
                "session::append: remote error (invocation_stopped): Invocation stopped".into()
            )
        ));
        assert!(!retryable_function_result_append_error(
            &HarnessError::Dependency("session::append: invalid message".into())
        ));
        assert!(!retryable_function_result_append_error(
            &HarnessError::Dependency(
                "context::assemble: remote error (function_not_found): Function not found".into(),
            )
        ));
        assert!(!retryable_function_result_append_error(
            &HarnessError::Internal("session::append: function_not_found".into())
        ));
    }

    #[test]
    fn a_reply_is_written_again_only_while_the_store_is_away() {
        let error = |text: &str| {
            HarnessError::Dependency(format!("session::update-message: remote error {text}"))
        };
        for away in [
            "(function_not_found): Function not found",
            "(invocation_stopped): Invocation stopped",
            "(timeout): invocation timed out",
            "(invocation_failed): handler error: session/storage: No space left on device",
        ] {
            assert!(retryable_reply_write_error(&error(away)), "{away}");
        }
        for answer in [
            "(invocation_failed): handler error: session/entry_not_found: entry e_1",
            "(invocation_failed): handler error: session/invalid_request: too deep",
        ] {
            assert!(!retryable_reply_write_error(&error(answer)), "{answer}");
        }
        let append = HarnessError::Dependency("session::append: invocation timed out".into());
        assert!(!retryable_reply_write_error(&append));

        let waits: Vec<u128> = (1..10).map(|n| reply_write_wait(n).as_millis()).collect();
        assert_eq!(waits, [250, 500, 1000, 2000, 4000, 5000, 5000, 5000, 5000]);
    }

    fn queued(message: AgentMessage) -> crate::state::QueuedMessage {
        crate::state::QueuedMessage {
            alone: None,
            after_turn: false,
            model_follows: false,
            picks: None,
            id: "q".into(),
            session_id: "s_1".into(),
            message,
            entry_id: "e".into(),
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

    #[test]
    fn a_queued_message_said_aloud_marks_the_turn_that_takes_it() {
        use crate::side_chat::voice::{SpokenMessage, VOICE_KEY};
        let mut record = crate::types::turn::tests::record();
        let typed = queued(AgentMessage::user_text("And the last one?"));
        assert!(!super::note_delivered(
            &mut record,
            std::slice::from_ref(&typed)
        ));
        let spoken = crate::state::QueuedMessage {
            entry_id: "e_said".into(),
            voice: Some(SpokenMessage {
                heard: Some("The wait doubles".into()),
                ..SpokenMessage::default()
            }),
            ..typed
        };
        assert!(super::note_delivered(&mut record, &[spoken]));
        assert_eq!(
            record.options.metadata.unwrap()[VOICE_KEY],
            serde_json::json!({ "entry_id": "e_said", "heard": "The wait doubles" })
        );
    }

    // Prevents: a person's message held with the news it joins, and a schedule's sent
    // into a limit that is known.
    #[test]
    fn only_what_somebody_wrote_asks_for_the_turn_now() {
        for (written_at, carry_on, expected) in [
            (Some(5), false, true),
            (Some(5), true, false),
            (None, false, false),
        ] {
            let mut record = crate::types::turn::tests::record();
            let row = crate::state::QueuedMessage {
                written_at,
                carry_on,
                ..queued(AgentMessage::user_text("And now?"))
            };
            super::note_delivered(&mut record, &[row]);
            assert_eq!(record.asked_now, expected, "{written_at:?}, {carry_on}");
        }
    }

    // Prevents: a person's message after a Stop that carries on by itself, because one of
    // a schedule waited before that Stop.
    #[test]
    fn only_what_came_after_a_stop_says_that_it_is_carried_on() {
        for (stopped_at, written_at, expected) in [
            (None, Some(5), true),
            (None, None, true),
            (Some(7), Some(5), false),
            (Some(7), Some(9), true),
        ] {
            let mut record = crate::types::turn::tests::record();
            record.stopped_at = stopped_at;
            let row = crate::state::QueuedMessage {
                written_at,
                carry_on: true,
                ..queued(AgentMessage::user_text("every morning"))
            };
            super::note_delivered(&mut record, &[row]);
            let carried_on = record.options.carry_on;
            assert_eq!(carried_on, expected, "{stopped_at:?}, {written_at:?}");
        }
        // Asked when it was sent, wherever it stands in the queue now.
        let mut record = crate::types::turn::tests::record();
        let row = crate::state::QueuedMessage {
            carry_on: true,
            carry_on_at: Some(3),
            queued_at: 8,
            ..queued(AgentMessage::user_text("every morning"))
        };
        super::note_delivered(&mut record, &[row]);
        assert_eq!(record.options.carry_on_at, Some(3));
    }

    // Prevents: a turn the queue starts that is carried on for the turn before it, or that
    // counts as news because that one did.
    #[test]
    fn a_turn_of_its_own_goes_by_its_own_messages() {
        let asks = |asked_at: Option<i64>| crate::state::QueuedMessage {
            carry_on: asked_at.is_some(),
            carry_on_at: asked_at,
            queued_at: 20,
            ..queued(AgentMessage::user_text("every morning"))
        };
        for (rows, expected) in [
            (vec![asks(None)], (false, false, None)),
            (vec![asks(Some(3)), asks(None)], (true, false, Some(3))),
            (vec![asks(Some(3)), asks(Some(5))], (true, false, Some(5))),
        ] {
            for news in [true, false] {
                let mut options = crate::types::turn::tests::record().options;
                (options.carry_on, options.news, options.carry_on_at) = (true, news, Some(9));
                options.carry_on_only_for(&rows);
                let now = (options.carry_on, options.news, options.carry_on_at);
                assert_eq!(now, expected, "{news}");
            }
        }
    }

    fn custom_notice(text: &str) -> AgentMessage {
        AgentMessage::Custom(CustomMessage {
            role: CustomRoleTag::Custom,
            custom_type: "notice".into(),
            content: vec![ContentBlock::text(text)],
            display: None,
            details: None,
            timestamp: 0,
        })
    }

    /// The gate that fixes the "notification parked during a turn's final step
    /// is stranded" bug: `finalize_completed`/`finalize_failed` reseed a turn
    /// only when the finalize drain delivered a MODEL-VISIBLE message. A
    /// notification arrives as a user-role message, so it counts and starts a
    /// turn; a custom-role status notice drains to the transcript but must not
    /// reseed (a re-generate over an assistant-tailed context would be a
    /// provider prefill rejection). A redelivered finalize drains nothing, so
    /// it reports zero and cannot double-seed.
    #[test]
    fn finalize_reseed_gate_counts_only_model_visible_rows() {
        assert_eq!(count_model_visible(&[]), 0, "empty queue never reseeds");

        let notice = queued(custom_notice("scanning…"));
        assert_eq!(
            count_model_visible(std::slice::from_ref(&notice)),
            0,
            "a custom-only queue drains but must not reseed",
        );

        let notification = queued(AgentMessage::user_text("[notification] chunk-done"));
        assert_eq!(
            count_model_visible(std::slice::from_ref(&notification)),
            1,
            "a parked notification (user role) reseeds so the agent reacts",
        );

        let steer = queued(AgentMessage::user_text("also check the tests"));
        assert_eq!(
            count_model_visible(&[notification, notice, steer]),
            2,
            "only the model-visible rows gate the reseed",
        );
    }

    #[test]
    fn request_overhead_always_reserves_provider_framing() {
        assert_eq!(
            super::estimate_request_overhead_tokens(None, None),
            super::PROVIDER_FRAMING_ALLOWANCE_TOKENS + 1
        );
    }

    #[test]
    fn request_overhead_counts_serialized_optional_fields_with_ceiling() {
        let response_format = serde_json::json!({ "type": "json" });
        let provider_options = serde_json::json!({ "temperature": 0.25 });
        let serialized =
            r#"{"provider_options":{"temperature":0.25},"response_format":{"type":"json"}}"#;
        let serialized_tokens = (serialized.chars().count() as u64).div_ceil(4);
        assert_eq!(
            super::estimate_request_overhead_tokens(
                Some(&response_format),
                Some(&provider_options)
            ),
            super::PROVIDER_FRAMING_ALLOWANCE_TOKENS + serialized_tokens
        );
    }

    #[test]
    fn final_count_is_skipped_only_when_nothing_mutated_the_request() {
        let prompt = Some("base".to_string());
        // Untouched request: assemble's token_count is authoritative.
        assert!(super::final_request_unchanged(false, 0, &prompt, &prompt));
        // Any mutation forces the re-count: hook append, orphan patch,
        // or a hook-rewritten system prompt.
        assert!(!super::final_request_unchanged(true, 0, &prompt, &prompt));
        assert!(!super::final_request_unchanged(false, 1, &prompt, &prompt));
        assert!(!super::final_request_unchanged(
            false,
            0,
            &Some("hooked".to_string()),
            &prompt
        ));
        assert!(!super::final_request_unchanged(false, 0, &None, &prompt));
    }

    #[test]
    fn pre_generate_allowance_is_the_previous_steps_measured_hook_text() {
        // Static injections are already in the assembled prompt: nothing to reserve.
        assert_eq!(super::pre_generate_allowance(false, Some(928)), 0);
        // Before the turn measured anything, the flat reserve.
        assert_eq!(
            super::pre_generate_allowance(true, None),
            super::PRE_GENERATE_HOOK_ALLOWANCE_TOKENS
        );
        // code-runner's guidance (928 DeepSeek tokens) is reserved whole, not 256 of it.
        assert_eq!(super::pre_generate_allowance(true, Some(928)), 928);
        // A step whose hooks added nothing (disabled, failed open) keeps the
        // flat floor for the step where they add text again.
        assert_eq!(
            super::pre_generate_allowance(true, Some(0)),
            super::PRE_GENERATE_HOOK_ALLOWANCE_TOKENS
        );
    }

    #[test]
    fn post_assembly_growth_is_measured_from_the_unreserved_count() {
        // MOT-5569: assembly counted 92_688 with the 256 reserve, the hook added 928.
        let assembled = 92_688;
        let final_request = assembled - 256 + 928;
        assert_eq!(
            super::post_assembly_growth(final_request, assembled, 256),
            928
        );
        // An unchanged request's final count drops the unused reserve: no growth.
        assert_eq!(
            super::post_assembly_growth(assembled - 256, assembled, 256),
            0
        );
    }

    #[test]
    fn reassembly_deficit_covers_post_assembly_additions_not_just_the_overshoot() {
        // Live incident (2026-07-21, session scan-x7k2-c11-l2): assembly
        // measured ~146_050 under a 148_000 ceiling, the guidance hook
        // appended ~2_552 tokens, final count 148_602. The old
        // ceiling-relative fold (148_602 - 148_000 = 602) left re-assembly
        // a no-op — assembly stayed under its own ceiling, rebuilt the
        // identical request, and the turn died terminally on the same
        // count. The believed-relative fold reserves the full addition.
        assert_eq!(super::reassembly_deficit(148_602, 146_050), 2_552);
        assert!(super::reassembly_deficit(148_602, 146_050) > 148_602 - 148_000);
        // Saturates if the final request came out smaller than believed.
        assert_eq!(super::reassembly_deficit(100, 200), 0);
    }

    #[test]
    fn context_overflow_classification_requires_the_stable_context_code() {
        assert!(super::is_context_overflow_error(
            "context::assemble: handler failed: context/overflow: assembled context requires 101 tokens but usable budget is 100"
        ));
        assert!(!super::is_context_overflow_error(
            "context::assemble: context/model_unresolved: could not resolve model limits"
        ));
        assert!(!super::is_context_overflow_error(
            "context::assemble: request overflowed while parsing"
        ));
    }

    fn exec_fn(id: &str, schema: serde_json::Value) -> crate::clients::FunctionDescriptor {
        crate::clients::FunctionDescriptor {
            function_id: id.into(),
            namespace: "default".into(),
            description: Some("Run one command".into()),
            parameters: Some(schema),
        }
    }

    #[test]
    fn registry_notice_stamps_silently_then_fires_on_mismatch() {
        let all = crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let mut with_info = snap(&[]);
        with_info
            .internal_ids
            .insert("engine::functions::info".to_string());
        // First sighting (None): stamp, no notice.
        assert!(super::registry_notice(None, &[7], &all, &with_info).is_none());
        // Acknowledged functions still current: no notice.
        assert!(super::registry_notice(Some(&[7]), &[7], &all, &with_info).is_none());
        // An acknowledged function changed or left: notice fires, with the same
        // re-fetch rule as the preloaded-stale notice.
        let notice = super::registry_notice(Some(&[6]), &[7], &all, &with_info).unwrap();
        assert!(notice.contains("with engine::functions::info"), "{notice}");
        let blind = super::registry_notice(Some(&[6]), &[7], &all, &snap(&[])).unwrap();
        assert!(blind.contains("cannot re-fetch"), "{blind}");
    }

    #[test]
    fn registry_notice_ignores_changes_to_functions_the_session_cannot_call() {
        let exec_only =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["task::exec".into()],
                ..Default::default()
            }));
        let other = crate::clients::FunctionDescriptor {
            function_id: "other::worker".into(),
            namespace: "default".into(),
            description: None,
            parameters: None,
        };
        let acknowledged = snap(&[exec_fn("task::exec", serde_json::json!({"type": "object"}))])
            .permitted_digests(&exec_only);

        // Another worker registering a function: same permitted surface, no notice.
        let unrelated = snap(&[
            exec_fn("task::exec", serde_json::json!({"type": "object"})),
            other,
        ]);
        let current = unrelated.permitted_digests(&exec_only);
        assert!(
            super::registry_notice(Some(&acknowledged), &current, &exec_only, &unrelated).is_none()
        );

        // The permitted function's contract changing: notice.
        let changed = snap(&[exec_fn(
            "task::exec",
            serde_json::json!({"type": "object", "required": ["command"]}),
        )]);
        let current = changed.permitted_digests(&exec_only);
        assert!(
            super::registry_notice(Some(&acknowledged), &current, &exec_only, &changed).is_some()
        );
    }

    /// The E2E race behind the notice that survived scoping (kanban_c1, PR
    /// #1292 validation): the session's own function registers just before
    /// its first step, the registry cache catches up one step late, and the
    /// function seems to "change" at step 1. It only joined: no contract the
    /// session holds went stale. Once acknowledged, changing or leaving does.
    #[test]
    fn a_function_joining_the_permitted_set_is_no_staleness() {
        let broad =
            crate::policy::CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
                allow: vec!["*".into()],
                ..Default::default()
            }));
        let exec = || {
            exec_fn(
                "kanban_eval_ab12::exec",
                serde_json::json!({"type": "object"}),
            )
        };
        let lagging = snap(&[]).permitted_digests(&broad);
        let caught_up = snap(&[exec()]);
        let current = caught_up.permitted_digests(&broad);
        assert!(super::registry_notice(Some(&lagging), &current, &broad, &caught_up).is_none());

        let gone = snap(&[]);
        assert!(
            super::registry_notice(
                Some(&current),
                &gone.permitted_digests(&broad),
                &broad,
                &gone
            )
            .is_some()
        );
    }

    #[test]
    fn notice_message_is_a_timestamped_tail_user_message() {
        let msg = super::notice_message(super::REGISTRY_CHANGED_NOTICE.to_string());
        assert_eq!(msg["role"], "user");
        assert_eq!(msg["content"][0]["type"], "text");
        assert_eq!(msg["content"][0]["text"], super::REGISTRY_CHANGED_NOTICE);
        // The router's message types have no serde default for `timestamp`;
        // omitting it fails deserialization at the router boundary.
        assert!(msg["timestamp"].is_i64());
    }

    #[test]
    fn policy_aid_names_the_narrowed_surface_and_skips_wildcards() {
        use crate::types::turn::FunctionPolicy;
        // No policy / empty allow: dispatch is off entirely — say so.
        assert!(super::policy_aid(None).unwrap().contains("disabled"));
        let empty = FunctionPolicy::default();
        assert!(
            super::policy_aid(Some(&empty))
                .unwrap()
                .contains("disabled")
        );
        // A `*` allow is the full surface: the discovery doctrine applies, no aid.
        let full = FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        };
        assert!(super::policy_aid(Some(&full)).is_none());
        // Narrowed: the exact surface is spelled out, discovery is called out.
        let narrowed = FunctionPolicy {
            allow: vec!["state::set".into(), "state::get".into()],
            deny: vec!["state::delete".into()],
            ..Default::default()
        };
        let aid = super::policy_aid(Some(&narrowed)).unwrap();
        assert!(aid.contains("ONLY these functions: harness::todo, state::get, state::set."));
        assert!(aid.contains("Deny-listed on top: state::delete"));
        // A deny on the list tool keeps it out of the list.
        let todo_denied = FunctionPolicy {
            allow: vec!["state::set".into(), "state::get".into()],
            deny: vec!["harness::todo".into()],
            ..Default::default()
        };
        assert!(
            super::policy_aid(Some(&todo_denied))
                .unwrap()
                .contains("ONLY these functions: state::get, state::set.")
        );
        assert!(aid.contains("engine::functions::list"));
        assert!(aid.contains("OVERRIDES the general discovery requirement"));
        // A narrowed turn that cannot observe is told the no-poll guidance is void.
        let observe_note = "harness::observe is not available in this turn, so the guidance to \
                            observe future work and not to poll does not apply: if an outcome \
                            depends on future events, wait for it inside your allowed calls \
                            before you end the turn.";
        assert!(aid.ends_with(&format!(" {observe_note}")));
        // An allow glob covering harness::observe drops the note; a deny entry wins.
        let observes = FunctionPolicy {
            allow: vec!["state::get".into(), "harness::*".into()],
            ..Default::default()
        };
        assert!(
            !super::policy_aid(Some(&observes))
                .unwrap()
                .contains(observe_note)
        );
        let denied = FunctionPolicy {
            allow: vec!["harness::*".into()],
            deny: vec!["harness::observe".into()],
            ..Default::default()
        };
        assert!(
            super::policy_aid(Some(&denied))
                .unwrap()
                .contains(observe_note)
        );
    }

    #[test]
    fn policy_aid_lists_every_allowed_entry_even_when_discovery_sorts_last() {
        use crate::types::turn::FunctionPolicy;

        let mut allow: Vec<_> = (1..=31)
            .map(|i| format!("default/a::capability::f{i:02}"))
            .collect();
        allow.push("engine::functions::info".into());
        let expected = allow.join(", ");
        allow.reverse();
        let policy = FunctionPolicy {
            allow,
            ..Default::default()
        };

        let aid = super::policy_aid(Some(&policy)).unwrap();
        assert!(aid.contains(&format!("ONLY these functions: {expected}, harness::todo.")));
    }

    #[test]
    fn policy_aid_bounds_large_lists_and_reports_effective_discovery_permissions() {
        use crate::types::turn::FunctionPolicy;

        let mut allow: Vec<_> = (0..1000).map(|i| format!("default/a::f{i:04}")).collect();
        allow.push("engine::functions::*".into());
        let policy = FunctionPolicy {
            allow,
            deny: vec!["engine::functions::list".into()],
            ..Default::default()
        };
        let aid = super::policy_aid(Some(&policy)).unwrap();
        let shown = aid.matches("default/a::f").count();
        assert!((1..1000).contains(&shown));
        assert!(aid.contains(&format!("({} omitted). Deny patterns", 1002 - shown)));
        assert!(aid.contains("[engine::functions::list] (0 omitted)"));
        assert!(
            aid.contains(
                "engine::functions::list is denied and engine::functions::info is allowed"
            )
        );
        assert!(!aid.contains("ONLY these functions"));
        assert!(aid.len() < super::POLICY_LIST_BYTES + 1024);
    }

    #[test]
    fn policy_aid_keeps_direct_calls_available_without_discovery_in_a_partial_preview() {
        let policy = crate::types::turn::FunctionPolicy {
            allow: (0..1000).map(|i| format!("default/a::f{i:04}")).collect(),
            ..Default::default()
        };
        let aid = super::policy_aid(Some(&policy)).unwrap();
        assert!(aid.contains("Allow patterns: [default/a::f0000"));
        assert!(
            aid.contains("engine::functions::list is denied and engine::functions::info is denied")
        );
        assert!(aid.contains("OVERRIDES the general discovery requirement for this turn: call the listed target ids directly when the task already supplies their arguments."));
        assert!(aid.contains("do not guess contracts or probe denied functions"));
    }

    #[test]
    fn policy_aid_does_not_present_omitted_denies_as_allowed() {
        use crate::types::turn::FunctionPolicy;

        let mut deny: Vec<_> = (0..1000).map(|i| format!("default/a::f{i:04}")).collect();
        deny.push("engine::functions::info".into());
        let policy = FunctionPolicy {
            allow: vec!["engine::functions::*".into()],
            deny,
            ..Default::default()
        };
        let aid = super::policy_aid(Some(&policy)).unwrap();
        let shown = aid.matches("default/a::f").count();
        assert!((1..1000).contains(&shown));
        assert!(aid.contains(&format!("({} omitted). Absence", 1001 - shown)));
        assert!(
            aid.contains(
                "engine::functions::list is allowed and engine::functions::info is denied"
            )
        );
        assert!(aid.len() < super::POLICY_LIST_BYTES + 1024);
    }

    #[test]
    fn a_policy_that_asks_tells_the_agent_what_waits_for_the_person() {
        use serde_json::json;
        let policy: crate::types::turn::FunctionPolicy = serde_json::from_value(json!({
            "allow": ["home::look"], "ask": ["*"], "ask_each": ["shell::exec"],
            "deny": ["approval::*"] }))
        .unwrap();
        let aid = super::policy_aid(Some(&policy)).unwrap();
        for said in [
            "run by themselves: home::look.",
            "when you call them: *.",
            "ask at every call: shell::exec.",
            "whatever the other lists say: approval::*.",
        ] {
            assert!(aid.contains(said), "{said}: {aid}");
        }
        assert!(!aid.contains("allows ONLY"), "{aid}");
        let nothing: crate::types::turn::FunctionPolicy =
            serde_json::from_value(json!({ "ask": [], "ask_each": ["*"] })).unwrap();
        assert!(
            super::policy_aid(Some(&nothing))
                .unwrap()
                .contains("entirely disabled")
        );
        let long: crate::types::turn::FunctionPolicy = serde_json::from_value(json!({
            "ask": (0..2_000).map(|n| format!("worker::function-{n}")).collect::<Vec<_>>() }))
        .unwrap();
        let aid = super::policy_aid(Some(&long)).unwrap();
        assert!(
            aid.contains(" more)") && aid.len() < super::POLICY_LIST_BYTES,
            "{}",
            aid.len()
        );
    }

    #[test]
    fn policy_list_preview_counts_separator_bytes_and_never_splits_a_pattern() {
        let patterns = ["a", "é"];
        assert_eq!(super::policy_list_preview(&patterns, 5), ("a, é".into(), 0));
        assert_eq!(super::policy_list_preview(&patterns, 4), ("a".into(), 1));
        assert_eq!(super::policy_list_preview(&patterns, 0), (String::new(), 2));
    }

    /// Prevents: a turn whose policy denies harness::observe following the
    /// built-in "observe, do not poll" guidance into a dead end, or the fix
    /// forking the built-in prompt prefix sessions share.
    #[test]
    fn observe_note_rides_the_runtime_aid_only_when_observe_is_denied() {
        use crate::types::turn::FunctionPolicy;
        let note = "harness::observe is not available in this turn";
        let aid = |functions: Option<&FunctionPolicy>| {
            super::runtime_context_aid(
                "s_1",
                None,
                crate::filesystem_scope::FilesystemBoundary::Workspace,
                None,
                None,
                functions,
                None,
                None,
            )
        };
        let denies = FunctionPolicy {
            allow: vec!["state::get".into()],
            ..Default::default()
        };
        let allows = FunctionPolicy {
            allow: vec!["state::get".into(), "harness::observe".into()],
            ..Default::default()
        };
        let full = FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        };
        assert!(aid(Some(&denies)).contains(note));
        assert!(!aid(Some(&allows)).contains(note));
        assert!(!aid(Some(&full)).contains(note));

        let record: crate::types::turn::TurnRecord = serde_json::from_value(serde_json::json!({
            "turn_id": "t_1", "session_id": "s_1", "status": "running",
            "step": 0, "turn_count": 0, "depth": 1,
            "options": { "model": "m", "max_turns": 16 },
            "created_at": 1, "updated_at": 1
        }))
        .unwrap();
        let builtin = crate::prompt::DEFAULT.to_string();
        let (denied_stable, denied_full) = super::with_runtime_context(
            Some(builtin.clone()),
            &record,
            &[],
            None,
            &aid(Some(&denies)),
        );
        let (full_stable, _) = super::with_runtime_context(
            Some(builtin.clone()),
            &record,
            &[],
            None,
            &aid(Some(&full)),
        );
        assert_eq!(denied_stable, full_stable);
        assert_eq!(denied_stable, builtin.trim_end_matches('\n'));
        let denied_full = denied_full.unwrap();
        let (_, rest) = super::split_prompt_sections(&denied_full, &denied_stable).unwrap();
        assert!(rest.contains(note));
    }

    #[test]
    fn transient_resume_requires_a_retryable_failure_and_remaining_budgets() {
        assert!(transient_resume_allowed(true, 0, 1, 1, 16));
        assert!(!transient_resume_allowed(false, 0, 1, 1, 16));
        assert!(!transient_resume_allowed(true, 0, 0, 1, 16));
        assert!(!transient_resume_allowed(true, 1, 1, 1, 16));
        assert!(!transient_resume_allowed(true, 0, 1, 16, 16));
    }

    /// Runs `failures` retryable generation failures in a row, then one
    /// success unless the turn failed: whether each failure was resumed, and
    /// the entry numbers spent.
    fn streak(record: &mut crate::types::turn::TurnRecord, failures: u32) -> (bool, Vec<u32>) {
        let mut entries = Vec::new();
        for _ in 0..failures {
            if !transient_resume_allowed(
                true,
                record.transient_resumes,
                record.options.max_transient_resumes,
                record.turn_count,
                record.options.max_turns,
            ) {
                return (false, entries);
            }
            entries.push(super::spend_transient_resume(record).1);
        }
        let recovered = super::end_transient_streak(record);
        assert_eq!(recovered.map(|(_, entry)| entry), entries.last().copied());
        (true, entries)
    }

    #[test]
    fn a_successful_generation_gives_a_later_failure_a_fresh_budget() {
        let mut record = crate::types::turn::tests::record();
        record.options.max_transient_resumes = 3;
        assert_eq!(streak(&mut record, 3), (true, vec![1, 2, 3]));
        assert_eq!(record.transient_resumes, 0);
        // The fourth failure of the turn is the first of a new streak.
        assert_eq!(streak(&mut record, 1), (true, vec![4]));
        assert_eq!(super::spend_transient_resume(&mut record), (1, 5));
    }

    #[test]
    fn consecutive_failures_past_the_budget_fail_the_turn() {
        let mut record = crate::types::turn::tests::record();
        record.options.max_transient_resumes = 3;
        assert_eq!(streak(&mut record, 4), (false, vec![1, 2, 3]));
        assert_eq!(
            record.transient_resumes, 3,
            "the failure reports the streak"
        );
    }

    #[test]
    fn recovery_entry_ids_never_repeat_within_a_turn() {
        let mut record = crate::types::turn::tests::record();
        record.options.max_transient_resumes = 3;
        let mut ids = std::collections::HashSet::new();
        for failures in [3, 1, 2, 3] {
            let (_, entries) = streak(&mut record, failures);
            for entry in entries {
                for id in [
                    crate::ids::transient_recovery_entry_id(&record.turn_id, entry, "recovering"),
                    crate::ids::transient_resume_nudge_entry_id(&record.turn_id, entry),
                ] {
                    assert!(ids.insert(id.clone()), "{id} repeated");
                }
            }
        }
        assert_eq!(record.transient_resumes_total, 9);

        // A record stored mid-streak before the turn-wide count existed.
        let mut old = crate::types::turn::tests::record();
        old.transient_resumes = 2;
        let mut stored = serde_json::to_value(&old).unwrap();
        stored
            .as_object_mut()
            .unwrap()
            .remove("transient_resumes_total");
        let mut old: crate::types::turn::TurnRecord = serde_json::from_value(stored).unwrap();
        assert_eq!(old.transient_resumes_total, 0);
        assert_eq!(super::spend_transient_resume(&mut old), (3, 3));
        assert_eq!(super::end_transient_streak(&mut old), Some((3, 3)));
        assert_eq!(super::spend_transient_resume(&mut old), (1, 4));

        // One stored after it already recovered: the streak was never reset.
        let mut stored = serde_json::to_value(&old).unwrap();
        let fields = stored.as_object_mut().unwrap();
        fields.insert("transient_resumes".into(), serde_json::json!(2));
        fields.remove("transient_resumes_total");
        let mut old: crate::types::turn::TurnRecord = serde_json::from_value(stored).unwrap();
        assert_eq!(super::end_transient_streak(&mut old), Some((2, 2)));
        assert_eq!(super::spend_transient_resume(&mut old), (1, 3));
    }

    #[test]
    fn transient_resumes_back_off_up_to_thirty_seconds() {
        let secs = (1..=5)
            .map(|attempt| super::transient_resume_delay(attempt).as_secs())
            .collect::<Vec<_>>();
        assert_eq!(secs, [2, 8, 30, 30, 30]);
        assert_eq!(super::transient_resume_delay(u32::MAX).as_secs(), 30);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_cuts_the_back_off_wait() {
        let cancels = crate::locks::TurnCancels::new();
        let delay = std::time::Duration::from_secs(30);
        let start = tokio::time::Instant::now();
        super::pause_unless_stopped(&cancels, "t_other", std::time::Duration::from_secs(2)).await;
        assert_eq!(start.elapsed().as_secs(), 2, "an unstopped wait runs out");

        // Fired before the wait (level-triggered) and during it.
        cancels.fire("t_before");
        let start = tokio::time::Instant::now();
        super::pause_unless_stopped(&cancels, "t_before", delay).await;
        assert!(start.elapsed() < delay);

        let start = tokio::time::Instant::now();
        let stopper = cancels.clone();
        let stop = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            stopper.fire("t_during");
        });
        super::pause_unless_stopped(&cancels, "t_during", delay).await;
        assert_eq!(start.elapsed().as_secs(), 1);
        stop.await.unwrap();
    }

    #[test]
    fn failed_stream_does_not_preserve_blank_text_as_partial_output() {
        let mut message = crate::types::message::empty_assistant("deepseek", "deepseek-flash");
        for content in [
            vec![],
            vec![ContentBlock::text("")],
            vec![ContentBlock::text(" \n\t")],
            vec![ContentBlock::text(""), ContentBlock::text(" \n")],
        ] {
            message.content = content;
            assert_eq!(super::assistant_partial_result(&message), None);

            let mut preserved = Some(serde_json::json!("earlier partial"));
            super::preserve_assistant_partial(&mut preserved, &message);
            assert_eq!(preserved, Some(serde_json::json!("earlier partial")));
        }
    }

    #[test]
    fn failed_stream_preserves_non_text_partial_output_alongside_blank_text() {
        let mut message = crate::types::message::empty_assistant("deepseek", "deepseek-flash");
        for block in [
            ContentBlock::Thinking {
                text: "useful reasoning".into(),
                signature: None,
            },
            ContentBlock::FunctionCall {
                id: "call_1".into(),
                function_id: "worker::status".into(),
                arguments: serde_json::json!({}),
            },
        ] {
            message.content = vec![ContentBlock::text(" \n"), block];
            assert_eq!(
                super::assistant_partial_result(&message),
                Some(serde_json::to_value(&message.content).unwrap()),
            );
        }
    }

    #[test]
    fn failed_stream_preserves_text_partial_as_observer_result() {
        let mut message = crate::types::message::empty_assistant("openai-codex", "gpt-5");
        message.content = vec![ContentBlock::text("usable partial")];
        assert_eq!(
            super::assistant_partial_result(&message),
            Some(serde_json::json!("usable partial"))
        );
        message.content.clear();
        assert_eq!(super::assistant_partial_result(&message), None);

        let mut preserved = Some(serde_json::json!("first partial"));
        super::preserve_assistant_partial(&mut preserved, &message);
        assert_eq!(preserved, Some(serde_json::json!("first partial")));
    }

    #[test]
    fn patch_orphaned_calls_injects_elided_results_adjacent_to_the_call() {
        use serde_json::json;
        let mut msgs = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}]}),
            json!({"role": "assistant", "content": [
                {"type": "function_call", "id": "toolu_ok", "function_id": "a::b", "arguments": {}},
                {"type": "function_call", "id": "toolu_orphan", "function_id": "c::d", "arguments": {}},
            ]}),
            json!({"role": "function_result", "function_call_id": "toolu_ok", "function_id": "a::b",
                   "content": [{"type": "text", "text": "ok"}]}),
            json!({"role": "user", "content": [{"type": "text", "text": "next"}]}),
        ];
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 1);
        // The synthetic result sits directly after the assistant message.
        assert_eq!(
            msgs[2]
                .get("function_call_id")
                .and_then(serde_json::Value::as_str),
            Some("toolu_orphan")
        );
        assert_eq!(msgs.len(), 5);
        // Fully paired context is untouched.
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 0);
        assert_eq!(msgs.len(), 5);
    }

    /// Prevents: a session whose step regenerated over calls that ran kept
    /// their results without a call, and the Responses API rejected every
    /// later request. A result with no earlier call is dropped; a call whose
    /// only result came before it gets the synthetic one.
    #[test]
    fn patch_orphaned_calls_drops_results_without_an_earlier_call() {
        use serde_json::json;
        let user = json!({"role": "user", "content": [{"type": "text", "text": "hi"}]});
        let call = json!({"role": "assistant", "content": [
            {"type": "function_call", "id": "a", "function_id": "a::b", "arguments": {}}]});
        let result = |id: &str| {
            json!({"role": "function_result", "function_call_id": id, "function_id": "a::b",
                "content": [{"type": "text", "text": "ok"}], "details": {}, "is_error": false,
                "timestamp": 1})
        };
        let mut msgs = vec![user.clone(), call.clone(), result("b"), result("a")];
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 1);
        assert_eq!(msgs, vec![user.clone(), call.clone(), result("a")]);

        let mut msgs = vec![user.clone(), result("a"), call.clone()];
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 2);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[..2], [user.clone(), call.clone()]);
        assert_eq!(msgs[2]["function_call_id"], "a");
        assert_eq!(msgs[2]["details"]["error"], "interrupted");

        let paired = vec![user, call, result("a")];
        let mut msgs = paired.clone();
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 0);
        assert_eq!(msgs, paired);
    }

    /// Prevents: the bricked session — a synthetic result that is not a valid
    /// `AgentMessage` (the hand-written copy lacked `details`) made llm-router
    /// reject every later generation with "data did not match any variant of
    /// untagged enum AgentMessage". The patch must round-trip through the
    /// same type the provider deserializes.
    #[test]
    fn patched_results_are_valid_agent_messages_and_flag_an_interrupted_tail_call() {
        use crate::types::message::AgentMessage;
        use serde_json::json;
        let mut msgs = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}]}),
            json!({"role": "assistant", "content": [
                {"type": "function_call", "id": "toolu_old", "function_id": "a::b", "arguments": {}},
            ]}),
            json!({"role": "user", "content": [{"type": "text", "text": "later"}]}),
            json!({"role": "assistant", "content": [
                {"type": "thinking", "text": "restarting"},
                {"type": "function_call", "id": "toolu_tail", "function_id": "compose::restart", "arguments": {}},
            ]}),
            json!({"role": "user", "content": [{"type": "text", "text": "continue"}]}),
        ];
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 2);
        assert_eq!(msgs.len(), 7);

        let old: AgentMessage = serde_json::from_value(msgs[2].clone())
            .expect("compaction patch deserializes as an AgentMessage");
        let AgentMessage::FunctionResult(old) = old else {
            panic!("patch is a function_result");
        };
        assert_eq!(old.function_call_id, "toolu_old");
        assert!(!old.is_error);

        let tail: AgentMessage = serde_json::from_value(msgs[5].clone())
            .expect("tail patch deserializes as an AgentMessage");
        let AgentMessage::FunctionResult(tail) = tail else {
            panic!("patch is a function_result");
        };
        assert_eq!(tail.function_call_id, "toolu_tail");
        assert_eq!(tail.function_id, "compose::restart");
        assert!(
            tail.is_error,
            "an interrupted tail call is reported as unknown/errored"
        );
        assert_eq!(tail.details["error"], "interrupted");
    }

    /// Prevents: a call cut mid-stream (never sent) reported as "ran at most
    /// once" or "completed earlier", so the model trusts an effect that
    /// never happened.
    #[test]
    fn patched_degraded_calls_report_that_they_never_ran() {
        use crate::types::message::AgentMessage;
        use serde_json::json;
        let mut msgs = vec![
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}]}),
            json!({"role": "assistant", "content": [
                {"type": "function_call", "id": "c_old", "function_id": "shell::exec",
                 "arguments": {"_raw": "{\"cmd\":\"ls"}},
                {"type": "function_call", "id": "c_ok", "function_id": "a::b", "arguments": {}},
                {"type": "function_call", "id": "c_sub", "function_id": "submit_result",
                 "arguments": {"answer": 1, "_partial": true}},
            ]}),
            json!({"role": "user", "content": [{"type": "text", "text": "later"}]}),
            json!({"role": "assistant", "content": [
                {"type": "function_call", "id": "c_tail", "function_id": "agent_call",
                 "arguments": {"function": "harness::spawn", "_partial": true}},
            ]}),
        ];
        assert_eq!(super::patch_orphaned_calls(&mut msgs), 4);
        let result = |i: usize| match serde_json::from_value(msgs[i].clone()).unwrap() {
            AgentMessage::FunctionResult(r) => r,
            _ => panic!("patch is a function_result"),
        };
        let text = |r: &crate::types::message::FunctionResultMessage| match &r.content[0] {
            ContentBlock::Text { text, .. } => text.clone(),
            other => panic!("text block, got {other:?}"),
        };
        let cut = |name: &str| {
            format!(
                "{name} did not run: the response was cut while this call was being written, so \
                 it was never sent. Nothing ran. Send the complete call again if you still need it."
            )
        };

        let old = result(2);
        assert_eq!(old.function_call_id, "c_old");
        assert!(old.is_error);
        assert_eq!(old.details, json!({"error": "not_dispatched"}));
        assert_eq!(text(&old), cut("shell::exec"));

        let ok = result(3);
        assert_eq!(ok.function_call_id, "c_ok");
        assert!(!ok.is_error);
        assert_eq!(ok.details["error"], "elided");
        assert!(text(&ok).starts_with("result elided from the assembled context"));

        // A degraded submit_result can still have been recorded as the turn's result.
        let sub = result(4);
        assert_eq!(sub.function_call_id, "c_sub");
        assert_eq!(sub.details["error"], "elided");

        let tail = result(7);
        assert_eq!(tail.function_call_id, "c_tail");
        assert!(tail.is_error);
        assert_eq!(tail.details, json!({"error": "not_dispatched"}));
        assert_eq!(text(&tail), cut("harness::spawn"));
    }

    #[test]
    fn durable_abort_is_observed_even_when_local_is_stale_and_stream_completed() {
        // The post-generation race: a harness::stop landed after a normal `Done`
        // frame, so the loop's in-memory flag is still false and the stream's
        // stop_reason is End (not Aborted). Re-reading durable state must still
        // cancel — otherwise this step's tool calls execute despite the stop.
        assert!(cancel_requested(false, true, StopReason::End));
        assert!(cancel_requested(false, true, StopReason::FunctionCall));
    }

    #[test]
    fn local_abort_or_aborted_stream_still_cancels() {
        // A stop observed between steps (local flag) or a stream the router tore
        // down (Aborted) cancel regardless of durable state.
        assert!(cancel_requested(true, false, StopReason::End));
        assert!(cancel_requested(false, false, StopReason::Aborted));
    }

    #[test]
    fn no_signal_does_not_cancel() {
        assert!(!cancel_requested(false, false, StopReason::End));
        assert!(!cancel_requested(false, false, StopReason::FunctionCall));
    }

    #[test]
    fn an_unlisted_preloaded_id_is_judged_by_the_live_lookup_not_the_snapshot() {
        use crate::{agents::contract_digest, policy::CompiledPolicy, types::turn::FunctionPolicy};
        use std::collections::BTreeMap;
        let all = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let schema = serde_json::json!({ "type": "object" });
        let digest = contract_digest("state::get", Some("Get a value"), Some(schema.clone()));
        let frozen = BTreeMap::from([
            ("state::get".to_string(), Some(digest.clone())),
            ("nope::missing".to_string(), None),
        ]);
        // A fresh stack: the snapshot has not seen state::get yet (MOT-4929).
        let lagging = snap(&[]);
        assert_eq!(
            super::unlisted_preloaded(Some(&frozen), &lagging, &all),
            ["state::get"],
            "only a frozen contract the snapshot cannot vouch for is looked up"
        );

        let live = |value: Option<String>| BTreeMap::from([("state::get".to_string(), value)]);
        assert!(
            super::preloaded_stale_notice(Some(&frozen), &lagging, &all, &live(Some(digest)))
                .is_none(),
            "still registered with the same contract: no notice"
        );
        let changed = super::preloaded_stale_notice(
            Some(&frozen),
            &lagging,
            &all,
            &live(Some("other".into())),
        )
        .unwrap();
        assert!(changed.contains("changed: `state::get`"), "{changed}");
        let removed =
            super::preloaded_stale_notice(Some(&frozen), &lagging, &all, &live(None)).unwrap();
        assert!(
            removed.contains("no longer registered: `state::get`"),
            "{removed}"
        );
        // A failed lookup leaves the id out of `live`: no verdict, no notice.
        assert!(
            super::preloaded_stale_notice(Some(&frozen), &lagging, &all, &BTreeMap::new())
                .is_none(),
            "a lookup that failed does not prove removal"
        );
    }

    #[test]
    fn effective_notice_matrix_keeps_true_drift_and_rejects_prefix_exceptions() {
        use crate::{
            agents::{contract_digest, effective_contract},
            clients::FunctionDescriptor,
            policy::CompiledPolicy,
            types::turn::FunctionPolicy,
        };
        let all = CompiledPolicy::from(Some(&FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let desc = |id: &str, schema| FunctionDescriptor {
            function_id: id.into(),
            namespace: "default".into(),
            description: Some("real internal".into()),
            parameters: schema,
        };
        let schema = serde_json::json!({"type":"object"});
        let mut with_info = snap(&[]);
        with_info
            .internal_ids
            .insert("engine::functions::info".to_string());
        for id in [
            "engine::functions::info",
            "engine::arbitrary",
            "common::action",
        ] {
            let live = vec![desc(id, Some(schema.clone()))];
            let frozen = std::collections::BTreeMap::from([(
                id.to_string(),
                Some(contract_digest(
                    id,
                    Some("real internal"),
                    Some(schema.clone()),
                )),
            )]);
            assert!(stale(Some(&frozen), &snap(&live), &all).is_none());
            let removed = stale(Some(&frozen), &snap(&[]), &all).unwrap();
            assert!(removed.contains(&format!("no longer registered: `{id}`")));
            assert!(
                !removed.contains("with engine::functions::info"),
                "permitted but absent introspection is not recommended: {removed}"
            );
            if id != "engine::functions::info" {
                let removed = stale(Some(&frozen), &with_info, &all).unwrap();
                assert!(
                    removed.contains("with engine::functions::info"),
                    "permitted and present introspection is named: {removed}"
                );
            }
            let mut internal_only = snap(&[]);
            internal_only.internal_ids.insert(id.to_string());
            assert!(
                stale(Some(&frozen), &internal_only, &all).is_none(),
                "an id the registry knows but the public inventory hides is present, not \
                 removed (its schema is not judged: see effective_contract)"
            );
            let changed = stale(
                Some(&frozen),
                &snap(&[desc(id, Some(serde_json::json!({"type":"string"})))]),
                &all,
            )
            .unwrap();
            assert!(changed.contains(&format!("changed: `{id}`")));
            for schema in [None, Some(serde_json::Value::Null)] {
                assert!(
                    stale(Some(&frozen), &snap(&[desc(id, schema)]), &all).is_none(),
                    "no schema is unjudged"
                );
            }
            let missing = std::collections::BTreeMap::from([(id.to_string(), None)]);
            assert!(
                stale(Some(&missing), &snap(&live), &all)
                    .unwrap()
                    .contains("now available")
            );
            assert!(stale(Some(&missing), &snap(&live), &CompiledPolicy::from(None)).is_none());
        }
        for id in ["harness::observe", "harness::unobserve"] {
            let effective = effective_contract(id, &all, &snap(&[])).unwrap();
            let frozen = std::collections::BTreeMap::from([(
                id.to_string(),
                Some(contract_digest(
                    id,
                    effective.description.as_deref(),
                    effective.request_schema.clone(),
                )),
            )]);
            assert!(
                stale(
                    Some(&frozen),
                    &snap(&[desc(id, Some(schema.clone()))]),
                    &all
                )
                .is_none(),
                "virtual beats native"
            );
            let legacy = std::collections::BTreeMap::from([(
                id.to_string(),
                Some(contract_digest(id, Some("native"), Some(schema.clone()))),
            )]);
            let changed = stale(Some(&legacy), &snap(&[]), &all).unwrap();
            assert!(changed.contains("changed:"));
            assert!(!changed.contains("no longer registered"));
            let missing = std::collections::BTreeMap::from([(id.to_string(), None)]);
            assert!(
                stale(Some(&missing), &snap(&[]), &all)
                    .unwrap()
                    .contains("now available")
            );
            let denied = CompiledPolicy::from(Some(&FunctionPolicy {
                allow: vec!["*".into()],
                deny: vec![id.into(), "engine::functions::info".into()],
                ..Default::default()
            }));
            assert!(stale(Some(&missing), &with_info, &denied).is_none());
            let notice = stale(Some(&frozen), &with_info, &denied).unwrap();
            assert!(notice.contains("not permitted in this session"));
            assert!(
                !notice.contains("engine::functions::info"),
                "present but denied introspection is not recommended: {notice}"
            );
        }
    }

    #[test]
    fn unchanged_contract_is_not_changed_even_when_compaction_is_not_idempotent() {
        use crate::{agents, clients::FunctionDescriptor, policy::CompiledPolicy};
        // compact_schema keeps `definitions.A` on the first pass (referenced
        // twice, once from unreachable `B`) and inlines it on the second.
        let schema = serde_json::json!({
            "type": "object",
            "properties": { "a": { "$ref": "#/definitions/A" } },
            "definitions": {
                "A": { "type": "string" },
                "B": { "type": "array", "items": { "$ref": "#/definitions/A" } }
            }
        });
        let id = "x::fn";
        let live = snap(&[FunctionDescriptor {
            function_id: id.into(),
            namespace: "default".into(),
            description: Some("d".into()),
            parameters: Some(schema.clone()),
        }]);
        let all = CompiledPolicy::from(Some(&crate::types::turn::FunctionPolicy {
            allow: vec!["*".into()],
            ..Default::default()
        }));
        let once = agents::effective_contract(id, &all, &live).unwrap();
        let frozen_digest = agents::contract_digest(id, Some("d"), Some(schema));
        assert_ne!(
            agents::contract_digest(id, Some("d"), once.request_schema.clone()),
            frozen_digest,
            "fixture must be non-idempotent under compaction to guard anything"
        );
        let frozen = std::collections::BTreeMap::from([(id.to_string(), Some(frozen_digest))]);
        assert!(stale(Some(&frozen), &live, &all).is_none());
    }

    /// A move resets the repeated-failure breaker, keyed on the model's
    /// arguments: the same relative call under the new root is a new call. No
    /// move (same root, failed call) leaves it alone.
    #[test]
    fn a_moved_root_clears_the_repeated_failure_breaker() {
        let tripped = || {
            let mut record = crate::types::turn::tests::record();
            record.options.set_filesystem_root("/repo");
            let key =
                crate::call::call_digest("default", "coder::read-file", &serde_json::json!({}));
            record.failed_calls.insert(
                key.unwrap(),
                crate::types::turn::FailedCall {
                    error_digest: "e".into(),
                    count: 2,
                },
            );
            record
        };
        let failed = || crate::call::ResultData {
            is_error: true,
            ..dispatched("boom")
        };
        for (root, mut data, moves) in [
            ("/repo.feat", dispatched("ok"), true),
            ("/repo", dispatched("ok"), false),
            ("/repo.feat", failed(), false),
        ] {
            let mut record = tripped();
            let moved = super::adopt_moved_root(&mut record, &mut data, Some(root.into()));
            assert_eq!(moved.is_some(), moves, "{root}");
            assert_eq!(record.failed_calls.is_empty(), moves, "{root}");
        }
    }

    fn dispatched(text: &str) -> crate::call::ResultData {
        crate::call::ResultData {
            content: vec![crate::types::content::ContentBlock::text(text)],
            is_error: false,
            details: serde_json::Value::Null,
        }
    }

    /// Mike's stuck `browser::snapshot`: a target that never returns must not
    /// hold the turn once `harness::stop` fires, and the detached dispatch
    /// still finishes (clearing its deletion witness) when the target replies.
    #[tokio::test]
    async fn stop_cuts_off_a_hung_dispatch_and_detaches_it() {
        let (stop, rx) = tokio::sync::watch::channel(false);
        let (reply, replied) = tokio::sync::oneshot::channel::<()>();
        let (finished_tx, finished) = tokio::sync::oneshot::channel();
        let race = tokio::spawn(dispatch_unless_stopped(rx, async move {
            let _ = replied.await;
            let _ = finished_tx.send(());
            dispatched("late")
        }));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        stop.send_replace(true);
        let out = tokio::time::timeout(std::time::Duration::from_secs(2), race)
            .await
            .expect("a stop must settle a dispatch that never returns")
            .unwrap();
        assert!(out.is_none());
        reply.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), finished)
            .await
            .expect("the detached dispatch must run to completion")
            .unwrap();
    }

    #[tokio::test]
    async fn an_already_fired_stop_never_starts_the_dispatch() {
        let (_stop, rx) = tokio::sync::watch::channel(true);
        let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = started.clone();
        let out = dispatch_unless_stopped(rx, async move {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            dispatched("ran")
        })
        .await;
        assert!(out.is_none());
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(!started.load(std::sync::atomic::Ordering::SeqCst));
    }

    /// No stop, or a cleared signal (dropped sender): the target's own result.
    #[tokio::test]
    async fn without_a_stop_the_dispatch_result_comes_back() {
        let (_stop, rx) = tokio::sync::watch::channel(false);
        let out = dispatch_unless_stopped(rx, async { dispatched("ok") }).await;
        assert!(out.is_some_and(|raw| !raw.is_error));

        let (stop, rx) = tokio::sync::watch::channel(false);
        drop(stop);
        let out = dispatch_unless_stopped(rx, async {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            dispatched("ok")
        })
        .await;
        assert!(out.is_some(), "a dropped sender is not a stop");
    }
}

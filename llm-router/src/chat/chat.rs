//! `router::chat` orchestration: validate → decide → gates → budget → attempt
//! loop (relay + invisible pre-first-frame retries) → exactly one terminal.
//! Each attempt invokes the provider's `provider::<id>::stream` iii function
//! via `iii.call` with a fresh router-owned iii channel.
//!
//! Engine-backed coverage: tests/integration.rs (happy path, cancellation,
//! abort, retry).
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::types::errors::{RouterCode, RouterError};
use crate::types::events::{AssistantMessageEvent, ErrorKind, StopReason};
use crate::types::model::SpeechModality;
use crate::types::router::{
    ChatResponse, ErrorShape, PromptCacheIntent, PromptSection, ToolChoice,
};
use iii_helpers::observability::opentelemetry::trace::FutureExt as _;
use iii_sdk::errors::Error;
use iii_sdk::protocol::StreamChannelRef;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::catalog::queries::{effective_model_ref, model_supports, models_get};
use crate::catalog::store::CatalogStore;
use crate::channels::create_router_channel;
use crate::config::state::{ConfigCell, snapshot};
use crate::embed::require_local;
use crate::events::RouterEvents;
use crate::registry::resolve::{provider_locality, unresolved_reference};
use crate::registry::store::RegistryStore;
use crate::routing::{DecideInput, decide};
use crate::secrets::SecretCache;
use crate::settings::RouterSettings;

use super::inflight::InflightMap;
use super::output_tokens::resolve_max_output_tokens;
use super::relay::{FrameSink, NoTerminalReason, RelayOpts, RelayResult, relay_frames};
use super::retry::backoff_ms;
use super::synthesize::{synthesize_aborted, synthesize_error};

/// ChatRequest minus writer_ref (the sink arrives separately — the function
/// handler wraps the looked-up writer, complete wraps its own).
///
/// `messages` / `tools` / `response_format` / `thinking_level` /
/// `provider_options` stay `Value`: they are forwarded to the provider verbatim,
/// so the router does not re-validate their full types (`messages` only gets
/// the shape check in `message_shape_problem`). `tool_choice` is typed: the
/// router checks it against the names in `tools` before dispatch. The struct
/// still derives `JsonSchema` so the SDK emits a real request schema (the
/// freeform sub-fields surface as permissive sub-schemas).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatCall {
    #[serde(default)]
    pub request_id: Option<String>,
    /// Stable conversation identity, forwarded separately from the per-turn request id.
    #[serde(default)]
    pub session_id: Option<String>,
    pub model: String,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub system_prompt: Option<String>,
    #[serde(default)]
    pub system_sections: Option<Vec<PromptSection>>,
    #[serde(default)]
    pub cache_intent: Option<PromptCacheIntent>,
    pub messages: Value, // forwarded verbatim after message_shape_problem
    #[serde(default)]
    pub tools: Option<Value>,
    /// Whether the model may, must or must not call one of `tools`. Omitted
    /// leaves the choice to the model.
    #[serde(default)]
    pub tool_choice: Option<ToolChoice>,
    #[serde(default)]
    pub response_format: Option<Value>,
    #[serde(default)]
    pub thinking_level: Option<Value>,
    #[serde(default)]
    pub max_output_tokens: Option<u64>,
    /// Maximum retries after the first provider attempt. Omitted uses the router's
    /// configured limit; zero disables retries. Can only reduce that limit.
    #[serde(default)]
    pub retry_max: Option<u32>,
    /// Only call a provider whose locality is `local`, and have it refuse an
    /// endpoint that is not on this machine when it sends. A router or
    /// provider from before this field ignores it.
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub provider_options: Option<Value>,
    #[allow(dead_code)]
    #[serde(default)]
    pub metadata: Option<Value>,
}

/// Input of the `router::chat` iii function: a [`ChatCall`] plus the caller's
/// write channel. The handler relays assistant frames to `writer_ref` and also
/// returns the terminal [`ChatResponse`].
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChatFnInput {
    /// The caller's write channel (direction "write"); frames are relayed here.
    pub writer_ref: StreamChannelRef,
    #[serde(flatten)]
    pub call: ChatCall,
}

pub struct ChatPipeline {
    pub iii: IIIClient,
    pub registry: Arc<RegistryStore>,
    pub catalog: Arc<CatalogStore>,
    pub inflight: Arc<InflightMap>,
    pub config: ConfigCell,
    pub secrets: Arc<SecretCache>,
    pub events: Arc<RouterEvents>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

use crate::types::errors::is_function_not_found;

fn is_router_coded(err: &Error) -> bool {
    matches!(err, Error::Remote { code, .. } if code.starts_with("router/"))
}

/// Dispatch failures that already carry a stable pre-stream error contract.
///
/// Provider typed-handler deserialization happens before the provider handler
/// can open its stream channel. Retrying `provider/invalid_request` cannot
/// succeed, and replacing it with a synthetic transient EOF error hides the
/// actionable cause from the caller.
fn terminal_dispatch_error(err: &Error) -> Option<(&str, ErrorKind)> {
    let Error::Remote { code, message, .. } = err else {
        return None;
    };
    if is_router_coded(err) {
        let kind = if code == RouterCode::ProviderUnavailable.as_str() {
            ErrorKind::Transient
        } else {
            ErrorKind::Permanent
        };
        return Some((message, kind));
    }
    (code == "provider/invalid_request").then_some((message, ErrorKind::Permanent))
}

/// The shape every message variant has shared since the first router: an
/// object with a string `role`, an integer `timestamp`, and a `content` array
/// of blocks tagged by a string `type`. Only these invariants are checked
/// here; the full types stay with the provider, which may be newer than this
/// router. Names the first offending field so a malformed request fails as a
/// request error instead of a provider round trip.
fn message_shape_problem(messages: &Value) -> Option<String> {
    fn found(value: Option<&Value>) -> &'static str {
        match value {
            None => "missing",
            Some(Value::Null) => "null",
            Some(Value::Bool(_)) => "a boolean",
            Some(Value::Number(_)) => "a number",
            Some(Value::String(_)) => "a string",
            Some(Value::Array(_)) => "an array",
            Some(Value::Object(_)) => "an object",
        }
    }
    let Some(messages) = messages.as_array() else {
        return Some(format!(
            "messages must be an array, got {}",
            found(Some(messages))
        ));
    };
    for (i, message) in messages.iter().enumerate() {
        let Some(fields) = message.as_object() else {
            return Some(format!(
                "messages[{i}] must be an object, got {}",
                found(Some(message))
            ));
        };
        let role = fields.get("role");
        if !role.is_some_and(Value::is_string) {
            return Some(format!(
                "messages[{i}].role must be a string, got {}",
                found(role)
            ));
        }
        let content = fields.get("content");
        let Some(blocks) = content.and_then(Value::as_array) else {
            return Some(format!(
                "messages[{i}].content must be an array of content blocks such as [{{\"type\": \"text\", \"text\": \"...\"}}], got {}",
                found(content)
            ));
        };
        if let Some(j) = blocks
            .iter()
            .position(|block| !block.get("type").is_some_and(Value::is_string))
        {
            return Some(format!(
                "messages[{i}].content[{j}] must be an object with a string type, got {}",
                found(Some(&blocks[j]))
            ));
        }
        let timestamp = fields.get("timestamp");
        if !timestamp.is_some_and(Value::is_i64) {
            return Some(format!(
                "messages[{i}].timestamp must be an integer in milliseconds, got {}",
                found(timestamp)
            ));
        }
    }
    None
}

/// The names of the call's tools as a provider decodes them
/// (`AgentFunction`, which also takes a tool written as an array), so a check
/// on the names sees what the provider will send.
fn tool_names(call: &ChatCall) -> Vec<String> {
    call.tools
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            serde_json::from_value::<crate::types::model::AgentFunction>(tool.clone())
                .ok()
                .map(|function| function.name)
        })
        .collect()
}

/// The refusal `router::chat` and `router::count_tokens` both make before
/// dispatch: the `tool_choice` cannot be sent to `provider`, the turn's
/// resolved provider, as `records` declare it ([`ToolChoice::unsupported_by`]).
/// `None` for a provider not among `records`: routing reports that itself.
pub(crate) fn tool_choice_refusal(
    choice: Option<&ToolChoice>,
    has_tools: bool,
    records: &[crate::registry::store::ProviderRecord],
    provider: &str,
) -> Option<String> {
    let record = records
        .iter()
        .find(|record| record.declaration.id == provider)?;
    choice?.unsupported_by(&record.declaration, has_tools)
}

const FUNCTIONS_INFO_ID: &str = "engine::functions::info";

/// Whether the implementation the engine serves as `function_id` right now
/// takes `tool_choice`, read from the request schema it registered. The
/// provider's declaration says what its worker supported when it declared;
/// the engine routes each call to the worker serving the function now, which
/// may be an older build that ignores the field. A function the engine does
/// not know is `true`: the call reports it as not found. A worker replaced in
/// the moment between this answer and the call is not caught.
pub(crate) async fn serving_function_takes_tool_choice(
    iii: &iii_sdk::IIIClient,
    function_id: &str,
) -> Result<bool, Error> {
    let unreadable = |reason: String| -> Error {
        RouterError::new(
            RouterCode::ProviderUnavailable,
            format!("{FUNCTIONS_INFO_ID} could not describe {function_id}: {reason}"),
        )
        .into()
    };
    let response = iii
        .call(CallRequest {
            function_id: FUNCTIONS_INFO_ID.into(),
            // A bare lookup prefers default, but the provider call inherits
            // this worker's namespace.
            payload: serde_json::json!({
                "function_ids": [function_id],
                "namespace": iii.namespace().unwrap_or_else(|| "default".into()),
            }),
            action: None,
            // Paid before the first token of every such attempt: kept short.
            timeout_ms: Some(5_000),
        })
        .await
        .map_err(|e| unreadable(e.to_string()))?;
    takes_tool_choice(&response, function_id).map_err(unreadable)
}

/// [`serving_function_takes_tool_choice`]'s reading of an
/// `engine::functions::info` answer: only the engine's `not_found` marker
/// leaves the call to report the function missing; any other marker
/// (`forbidden`, say) or a missing entry is no answer.
fn takes_tool_choice(response: &Value, function_id: &str) -> Result<bool, String> {
    let entry = response
        .get("functions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|item| item.get("function_id").and_then(Value::as_str) == Some(function_id))
        .ok_or("the answer has no entry for it")?;
    if let Some(error) = entry.get("error") {
        return if error.as_str() == Some("not_found") {
            Ok(true)
        } else {
            Err(format!("the engine answered {error}"))
        };
    }
    Ok(entry
        .get("request_schema")
        .or_else(|| entry.get("request_format"))
        .and_then(|schema| schema.get("properties"))
        .and_then(Value::as_object)
        .is_some_and(|properties| properties.contains_key("tool_choice")))
}

/// Whether a choice must be checked against the worker serving each call: any
/// choice but `auto` sent to a provider that declares `supports_tool_choice`,
/// `none` with no client tools included, since a provider may still use tools
/// of its own then (xAI's Agent Tools). A provider that does not declare it is
/// refused every choice that changes something at admission.
pub(crate) fn binds_to_serving_worker(
    choice: Option<&ToolChoice>,
    records: &[crate::registry::store::ProviderRecord],
    provider: &str,
) -> bool {
    choice.is_some_and(|choice| *choice != ToolChoice::AUTO)
        && records.iter().any(|record| {
            record.declaration.id == provider
                && record.declaration.supports_tool_choice == Some(true)
        })
}

/// Checked before dispatch so a forced call the turn cannot honour (no
/// `tools`, or a function outside them) fails as a request error naming
/// `tool_choice`, not as a provider rejection.
fn tool_choice_problem(call: &ChatCall) -> Option<String> {
    call.tool_choice
        .as_ref()?
        .problem(tool_names(call).iter().map(String::as_str))
}

type ProviderCallOutcome = Result<Value, Error>;
const MAX_PROVIDER_CALLS: usize = 64;

fn provider_call_slots() -> Arc<tokio::sync::Semaphore> {
    static SLOTS: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    Arc::clone(SLOTS.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(MAX_PROVIDER_CALLS))))
}

enum ProviderCallAdmission {
    Admitted(tokio::sync::OwnedSemaphorePermit),
    Aborted,
    Saturated,
}

fn try_acquire_provider_call_slot(
    slots: Arc<tokio::sync::Semaphore>,
    aborted: &std::sync::atomic::AtomicBool,
) -> ProviderCallAdmission {
    if aborted.load(Ordering::SeqCst) {
        return ProviderCallAdmission::Aborted;
    }

    match slots.try_acquire_owned() {
        Ok(permit) => {
            if aborted.load(Ordering::SeqCst) {
                ProviderCallAdmission::Aborted
            } else {
                ProviderCallAdmission::Admitted(permit)
            }
        }
        Err(tokio::sync::TryAcquireError::NoPermits) if aborted.load(Ordering::SeqCst) => {
            ProviderCallAdmission::Aborted
        }
        Err(tokio::sync::TryAcquireError::NoPermits) => ProviderCallAdmission::Saturated,
        Err(tokio::sync::TryAcquireError::Closed) => {
            panic!("provider call semaphore is never closed")
        }
    }
}

/// A retried attempt reaches the caller as nothing but the usage it reported
/// (`retried_usage` on the response).
/// Only a bare rate-limit refusal is known to have spent nothing: before any
/// other retry the router pings the caller, which a budgeting caller (the
/// harness) reads as "the provider may have taken the request".
fn retried_attempt_may_have_spent(error: &crate::types::messages::AssistantMessage) -> bool {
    error.error_kind != Some(ErrorKind::RateLimited) || reported_usage(error).is_some()
}

/// The usage an error terminal reports. An empty one reports nothing: the
/// Anthropic and Claude Code providers put `usage: {}` on every refusal.
fn reported_usage(
    error: &crate::types::messages::AssistantMessage,
) -> Option<&crate::types::events::Usage> {
    error
        .usage
        .as_ref()
        .filter(|usage| **usage != crate::types::events::Usage::default())
}

fn pre_stream_error_kind(code: RouterCode) -> ErrorKind {
    match code {
        RouterCode::ProviderUnavailable => ErrorKind::Transient,
        _ => ErrorKind::Permanent,
    }
}

fn error_shape(
    code: RouterCode,
    kind: ErrorKind,
    message: String,
    detail: Option<String>,
) -> ErrorShape {
    ErrorShape {
        code: code.as_str().to_string(),
        message,
        kind: Some(kind),
        retryable: Some(kind.is_retryable()),
        detail,
        error_details: None,
    }
}

/// The `ErrorShape` of a provider's error terminal. An account's usage limit
/// keeps the `rate_limited` kind and code (D147), is not retryable, says what
/// happened, and passes the provider's `error_details` through.
fn provider_error_shape(
    error: &crate::types::messages::AssistantMessage,
    provider: &str,
    model: &str,
) -> ErrorShape {
    let kind = error.error_kind.unwrap_or(ErrorKind::Transient);
    let detail = error
        .error_message
        .clone()
        .unwrap_or_else(|| "provider returned an error without details".into());
    let (code, message) = if error.is_usage_limit() {
        (
            RouterCode::ProviderRateLimited,
            format!(
                "Provider \"{provider}\" reached the usage limit of its account. Try again after the limit resets."
            ),
        )
    } else {
        provider_error_presentation(kind, provider, model)
    };
    ErrorShape {
        code: code.as_str().to_string(),
        message,
        kind: Some(kind),
        retryable: Some(kind.is_retryable() && !error.is_usage_limit()),
        detail: Some(detail),
        error_details: error.error_details.clone(),
    }
}

fn provider_error_presentation(
    kind: ErrorKind,
    provider: &str,
    model: &str,
) -> (RouterCode, String) {
    match kind {
        ErrorKind::AuthExpired => (
            RouterCode::ProviderAuthExpired,
            format!(
                "Authentication for provider \"{provider}\" needs attention. Update its credentials, then try again."
            ),
        ),
        ErrorKind::RateLimited => (
            RouterCode::ProviderRateLimited,
            format!("Provider \"{provider}\" is busy right now. Try again shortly."),
        ),
        ErrorKind::ContextOverflow => (
            RouterCode::ContextOverflow,
            format!(
                "This conversation is too large for model \"{model}\". Compact it, shorten the input, or choose a model with a larger context window."
            ),
        ),
        ErrorKind::Transient => (
            RouterCode::ProviderTransient,
            format!(
                "Provider \"{provider}\" temporarily failed while generating a response. Try again."
            ),
        ),
        ErrorKind::Permanent => (
            RouterCode::ProviderRejected,
            format!(
                "Provider \"{provider}\" rejected this request. Review the selected model and provider settings, then try again."
            ),
        ),
    }
}

fn take_provider_outcome(
    outcome_rx: &mut tokio::sync::oneshot::Receiver<ProviderCallOutcome>,
) -> Option<ProviderCallOutcome> {
    outcome_rx.try_recv().ok()
}

/// Release foreground ownership of a provider RPC once the relay has reached a
/// definitive result.
///
/// The RPC outcome is published before its error path closes the relay reader,
/// so a pre-stream dispatch failure remains available for classification. If
/// the RPC is still running, a reaper awaits it in the background instead of
/// aborting its `IIIClient::call` future: that future owns the SDK timeout
/// which removes the invocation from the SDK pending map. Thus Done, Error,
/// Idle, and Abort return immediately while cleanup remains bounded by the
/// `timeout_ms` passed to the call. The task itself owns an admission permit
/// acquired before the call is spawned, so the same process-wide bound
/// covers both foreground RPCs and background reapers.
///
/// This cannot repair the SDK's separate synchronous `send_message` failure
/// path, where `call` returns after inserting a pending invocation. That
/// cleanup belongs in `iii-sdk` itself.
async fn finish_provider_call(
    call_task: tokio::task::JoinHandle<()>,
    mut outcome_rx: tokio::sync::oneshot::Receiver<ProviderCallOutcome>,
) -> Option<ProviderCallOutcome> {
    let published = take_provider_outcome(&mut outcome_rx);
    if call_task.is_finished() {
        let joined = call_task.await;
        return published
            .or_else(|| take_provider_outcome(&mut outcome_rx))
            .or_else(|| {
                joined
                    .err()
                    .filter(|err| err.is_panic())
                    .map(|_| Err(Error::Handler("provider task panicked".into())))
            });
    }

    tokio::spawn(async move {
        if call_task.await.as_ref().is_err_and(|err| err.is_panic()) {
            eprintln!("[llm-router] provider stream task panicked after relay completion");
        }
    });
    published
}

#[allow(clippy::too_many_arguments)]
fn send_error_terminal(
    sink: &dyn FrameSink,
    partial: Option<&crate::types::messages::AssistantMessage>,
    model: &str,
    provider: &str,
    message: &str,
    error_kind: ErrorKind,
    usage: Option<crate::types::events::Usage>,
) -> AssistantMessageEvent {
    let frame = synthesize_error(
        partial,
        model,
        provider,
        message,
        error_kind,
        usage,
        now_ms(),
    );
    let _ = sink.send(&serde_json::to_string(&frame).expect("serializable frame"));
    frame
}

#[allow(clippy::too_many_arguments)]
fn fail_with_terminal(
    sink: &dyn FrameSink,
    partial: Option<&crate::types::messages::AssistantMessage>,
    model: &str,
    provider: &str,
    code: RouterCode,
    message: String,
    error_kind: ErrorKind,
    usage: Option<crate::types::events::Usage>,
) -> Error {
    send_error_terminal(sink, partial, model, provider, &message, error_kind, usage);
    RouterError::new(code, message).into()
}

fn provider_call_saturated_response(
    sink: &dyn FrameSink,
    partial: Option<&crate::types::messages::AssistantMessage>,
    model: &str,
    provider: &str,
    usage: Option<crate::types::events::Usage>,
) -> ChatResponse {
    let detail = format!("provider {provider} call capacity is saturated");
    let message = format!(
        "Provider \"{provider}\" is handling too many requests right now. Wait a moment and try again."
    );
    let terminal = send_error_terminal(
        sink,
        partial,
        model,
        provider,
        &message,
        ErrorKind::Transient,
        usage,
    );
    let AssistantMessageEvent::Error { error } = terminal else {
        unreachable!()
    };
    ChatResponse {
        ok: false,
        provider: provider.to_string(),
        model: model.to_string(),
        stop_reason: Some(StopReason::Error),
        usage: error.usage,
        error: Some(error_shape(
            RouterCode::CapacityExceeded,
            ErrorKind::Transient,
            message,
            Some(detail),
        )),
        retried_usage: None,
    }
}

impl ChatPipeline {
    pub async fn run(
        &self,
        mut call: ChatCall,
        sink: Arc<dyn FrameSink>,
    ) -> Result<ChatResponse, Error> {
        // Composite `provider::model` ids — the console's display form —
        // resolve in models::get/budget; dispatch must agree. Split once, up
        // front, when the prefix names a registered or catalog provider, so
        // routing, the structured-output gate, the output budget, and the
        // provider payload all see the id the provider actually serves —
        // exactly as if the caller had passed the pair. Unknown prefixes stay
        // literal: an id may contain `::` without naming a provider.
        let registered_providers = self.registry.ids().await;
        let catalog_ids = self.catalog.model_ids().await;
        {
            let (provider, model) =
                effective_model_ref(call.provider.as_deref(), &call.model, |p| {
                    registered_providers.iter().any(|r| r == p)
                        || catalog_ids.iter().any(|(owner, _)| owner == p)
                });
            let (provider, model) = (provider.map(str::to_owned), model.to_owned());
            call.provider = provider;
            call.model = model;
        }
        if let Err(message) = normalize_prompt_sections(&mut call) {
            return Err(fail_with_terminal(
                sink.as_ref(),
                None,
                &call.model,
                "",
                RouterCode::InvalidRequest,
                message,
                pre_stream_error_kind(RouterCode::InvalidRequest),
                None,
            ));
        }
        let call = call; // frozen: nothing below mutates the normalized pair

        // Speech models live in the same catalog so callers can list and
        // pick them, but they answer router::transcribe / router::speak, not
        // chat. Refuse before routing so the message names the right door
        // instead of a provider stream failing on an unknown model.
        if let Some(modality) = models_get(&self.catalog, call.provider.as_deref(), &call.model)
            .await
            .and_then(|meta| meta.speech_modality())
        {
            let door = match modality {
                SpeechModality::Stt => "router::transcribe",
                SpeechModality::Tts => "router::speak",
            };
            return Err(fail_with_terminal(
                sink.as_ref(),
                None,
                &call.model,
                "",
                RouterCode::InvalidRequest,
                format!(
                    "Model \"{}\" is a speech model; call {door} instead of chat.",
                    call.model
                ),
                pre_stream_error_kind(RouterCode::InvalidRequest),
                None,
            ));
        }

        // A pre-stream failure must still leave exactly one terminal frame on
        // the sink. Without it, `router::complete`'s drain blocks for its full
        // reader budget and `router::chat` consumers never see a terminal.
        // (Regression: pre_stream_routing_failure_emits_one_error_terminal_frame.)
        let fail_pre_stream = |provider: &str, code: RouterCode, message: String| -> Error {
            // Most routing/validation decisions are permanent. Availability is
            // topology state and may recover without changing the request.
            fail_with_terminal(
                sink.as_ref(),
                None,
                &call.model,
                provider,
                code,
                message,
                pre_stream_error_kind(code),
                None,
            )
        };

        // ── validate (pre-stream typed throws) ──
        if call.model.is_empty() {
            return Err(fail_pre_stream(
                "",
                RouterCode::InvalidRequest,
                "Select a model before sending the request.".into(),
            ));
        }
        if let Some(problem) = message_shape_problem(&call.messages) {
            return Err(fail_pre_stream(
                "",
                RouterCode::InvalidRequest,
                format!("The chat history is invalid: {problem}."),
            ));
        }
        // No serving mapping for audio, video or document blocks is agreed
        // yet, so none is sent to any provider: refused here, before routing,
        // dispatch, retries or fallback can reach one.
        if let Some(refusal) =
            crate::provider_scaffold::inputs::undeclared_media(&call.messages, &[])
        {
            return Err(fail_pre_stream(
                "",
                RouterCode::InvalidRequest,
                format!("The chat history is invalid: {refusal}."),
            ));
        }
        if let Some(problem) = tool_choice_problem(&call) {
            return Err(fail_pre_stream(
                "",
                RouterCode::InvalidRequest,
                format!("The tool choice is invalid: {problem}."),
            ));
        }

        let config = snapshot(&self.config);
        let settings = config.settings().clone();
        let provider_records = self.registry.list().await;
        let candidates = decide(&DecideInput {
            model: call.model.clone(),
            provider: call.provider.clone(),
            registered_providers,
            available_providers: provider_records
                .iter()
                .filter(|record| record.available)
                .map(|record| record.declaration.id.clone())
                .collect(),
            catalog: catalog_ids,
            heuristics: settings.routing_heuristics.clone(),
            default_provider: settings.default_provider.clone(),
        })
        .map_err(|e| fail_pre_stream("", e.code, e.message))?;
        let provider = candidates[0].clone(); // MVP consumes candidates[0]
        let has_tools = call
            .tools
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|tools| !tools.is_empty());
        let bound_choice =
            binds_to_serving_worker(call.tool_choice.as_ref(), &provider_records, &provider);
        if let Some(problem) = tool_choice_refusal(
            call.tool_choice.as_ref(),
            has_tools,
            &provider_records,
            &provider,
        ) {
            return Err(fail_pre_stream(
                &provider,
                RouterCode::InvalidRequest,
                format!("The tool choice is invalid: {problem}."),
            ));
        }
        let record = match provider_records
            .into_iter()
            .find(|record| record.declaration.id == provider)
        {
            Some(record) => record,
            None => {
                return Err(fail_pre_stream(
                    &provider,
                    RouterCode::UnknownProvider,
                    format!(
                        "Provider \"{provider}\" is not registered. Choose a configured provider and try again."
                    ),
                ));
            }
        };

        if call.local_only
            && let Err(error) =
                require_local(&provider, provider_locality(&config, &record.declaration))
        {
            // The code goes beside the message here, not in front of it.
            let message = match error {
                Error::Handler(message) => match message.split_once(": ") {
                    Some((_, reason)) => reason.to_string(),
                    None => message,
                },
                other => other.to_string(),
            };
            return Err(fail_pre_stream(&provider, RouterCode::NotLocal, message));
        }

        // A `secret://` credential reference that does not resolve fails here
        // with the actionable reason (missing secret, not a consumer, secrets
        // worker down) rather than as the provider's generic "not
        // configured" — and never falls back to an env key on either side.
        // Resolving it now also warms the cache the provider resolves from.
        if let Some(reason) = unresolved_reference(&config, &provider, &self.secrets).await {
            return Err(fail_pre_stream(
                &provider,
                RouterCode::NotConfigured,
                format!("Provider \"{provider}\" is not configured: {reason}."),
            ));
        }

        // Structured-output gate: known model without the flag throws; unknown
        // model fails open — the provider is the final arbiter.
        let model_meta = self.catalog.get(&provider, &call.model).await;
        if call.response_format.is_some()
            && let Some(meta) = &model_meta
            && !model_supports(meta, "structured_output")
        {
            return Err(fail_pre_stream(
                &provider,
                RouterCode::StructuredOutputUnsupported,
                format!(
                    "Model \"{}\" does not support structured output. Choose a compatible model or disable structured output.",
                    call.model
                ),
            ));
        }

        let max_output_tokens = resolve_max_output_tokens(
            call.max_output_tokens,
            config
                .provider_slice(&provider)
                .and_then(|slice| slice.get("max_tokens"))
                .and_then(Value::as_u64),
            model_meta.as_ref().map(|m| m.max_output_tokens),
            record
                .declaration
                .defaults
                .as_ref()
                .and_then(|d| d.max_tokens)
                .unwrap_or(8192),
            settings.output_token_max,
        );
        let provider_generation = record.generation;

        let request_id = call
            .request_id
            .clone()
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let Some(entry_handle) = self.inflight.reserve(&request_id) else {
            return Err(fail_pre_stream(
                &provider,
                RouterCode::RequestInProgress,
                "This request is already running. Wait for it to finish or stop it before trying again."
                    .into(),
            ));
        };
        let mut retried_usage = None;
        let mut result = self
            .attempts(
                &call,
                &provider,
                provider_generation,
                bound_choice,
                model_meta.as_ref(),
                max_output_tokens,
                &settings,
                &entry_handle,
                &request_id,
                sink,
                &mut retried_usage,
            )
            .await;
        if let Ok(resp) = &mut result {
            resp.retried_usage = retried_usage;
        }
        // Stamp token usage + cost onto the active `execute router::chat`
        // span. Every terminal outcome of the attempt loop funnels into the
        // ChatResponse, which carries the cost-filled usage.
        if let Ok(resp) = &result {
            super::telemetry::record_llm_call(
                &provider,
                &call.model,
                resp.stop_reason,
                resp.usage.as_ref(),
                resp.error.as_ref(),
            );
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    async fn attempts(
        &self,
        call: &ChatCall,
        provider: &str,
        provider_generation: u64,
        bound_choice: bool,
        model_meta: Option<&crate::types::model::Model>,
        max_output_tokens: Option<u64>,
        settings: &RouterSettings,
        inflight: &super::inflight::InflightEntry,
        request_id: &str,
        sink: Arc<dyn FrameSink>,
        retried_usage: &mut Option<crate::types::events::Usage>,
    ) -> Result<ChatResponse, Error> {
        let pricing = model_meta.and_then(|m| m.pricing.clone());
        let mut last_partial = None;
        let mut last_usage = None;

        let send_frame = |frame: &AssistantMessageEvent| {
            let _ = sink.send(&serde_json::to_string(frame).expect("serializable frame"));
        };
        let respond_err = |stop: StopReason,
                           code: RouterCode,
                           kind: ErrorKind,
                           message: String,
                           detail: Option<String>,
                           usage| ChatResponse {
            ok: false,
            provider: provider.to_string(),
            model: call.model.clone(),
            stop_reason: Some(stop),
            usage,
            error: Some(error_shape(code, kind, message, detail)),
            retried_usage: None,
        };

        // Both ceilings belong to this call. The settings snapshot was taken
        // before admission; configuration changes cannot expand an in-flight turn.
        let max_attempts = 1 + settings
            .retry_max
            .min(call.retry_max.unwrap_or(settings.retry_max));
        // A bound choice ([`binds_to_serving_worker`]) is checked against the
        // implementation that serves each attempt, not only against the
        // declaration read at admission: a provider replaced by an older build
        // while the call runs (or between retries) is refused before upstream
        // work, not sent a turn it would run without the choice.
        for attempt in 1..=max_attempts {
            if inflight.aborted.load(Ordering::SeqCst) {
                break;
            }
            if bound_choice {
                let stream_fn = format!("provider::{provider}::stream");
                let serving = serving_function_takes_tool_choice(&self.iii, &stream_fn).await;
                // An abort accepted while the engine answered ends as aborted.
                if inflight.aborted.load(Ordering::SeqCst) {
                    break;
                }
                match serving {
                    Ok(true) => {}
                    Ok(false) => {
                        return Err(fail_with_terminal(
                            sink.as_ref(),
                            last_partial.as_ref(),
                            &call.model,
                            provider,
                            RouterCode::InvalidRequest,
                            format!(
                                "The tool choice is invalid: the worker now serving provider \"{provider}\" does not take tool_choice, so it cannot be honoured; leave tool_choice out or wait for a provider that applies it."
                            ),
                            ErrorKind::Permanent,
                            last_usage,
                        ));
                    }
                    Err(error) => {
                        tracing::warn!(%error, provider, "could not read the serving stream function");
                        return Err(fail_with_terminal(
                            sink.as_ref(),
                            last_partial.as_ref(),
                            &call.model,
                            provider,
                            RouterCode::StreamSetupFailed,
                            "Whether the provider can apply the tool choice could not be confirmed. Try again.".to_string(),
                            ErrorKind::Transient,
                            last_usage,
                        ));
                    }
                }
            }
            // Admission is synchronous and happens before even allocating the
            // provider channel. Saturation cannot grow a hidden waiter queue or
            // create another SDK invocation/in-flight stream.
            let call_slot = match try_acquire_provider_call_slot(
                provider_call_slots(),
                inflight.aborted.as_ref(),
            ) {
                ProviderCallAdmission::Admitted(permit) => permit,
                ProviderCallAdmission::Aborted => break,
                ProviderCallAdmission::Saturated => {
                    return Ok(provider_call_saturated_response(
                        sink.as_ref(),
                        last_partial.as_ref(),
                        &call.model,
                        provider,
                        last_usage,
                    ));
                }
            };
            let channel = match create_router_channel(&self.iii).await {
                Ok(channel) => channel,
                Err(error) => {
                    tracing::error!(%error, provider, model = %call.model, "router channel creation failed");
                    let message =
                        "The response stream could not be started. Try again.".to_string();
                    return Err(fail_with_terminal(
                        sink.as_ref(),
                        last_partial.as_ref(),
                        &call.model,
                        provider,
                        RouterCode::StreamSetupFailed,
                        message,
                        ErrorKind::Transient,
                        last_usage,
                    ));
                }
            };
            let mut reader = channel.reader;
            if inflight.aborted.load(Ordering::SeqCst) {
                drop(call_slot);
                break;
            }
            // router::abort closes the relay AND actively cancels the
            // provider's upstream via `provider::<id>::abort` — without it the
            // provider only notices the closed channel on its next (ping)
            // write, billing tokens meanwhile. Detached + best-effort: a
            // provider without the function (or a stale request id) is a
            // harmless error/no-op.
            inflight.set_closer({
                let close = reader.closer();
                let iii = self.iii.clone();
                let provider = provider.to_string();
                let rid = request_id.to_string();
                Arc::new(move || {
                    close();
                    let iii = iii.clone();
                    let function_id = format!("provider::{}::abort", provider);
                    let payload = serde_json::json!({ "request_id": rid });
                    tokio::spawn(async move {
                        let _ = iii
                            .call(CallRequest {
                                function_id,
                                payload,
                                action: None,
                                timeout_ms: Some(10_000),
                            })
                            .await;
                    });
                })
            });

            let stream_input = build_stream_input(
                call,
                provider,
                serde_json::to_value(&channel.writer_ref).expect("serializable writer_ref"),
                max_output_tokens,
                model_meta,
                request_id,
            );

            // The provider call runs concurrently with the relay; if it throws
            // pre-stream, closing the reader unblocks the loop immediately.
            let iii = self.iii.clone();
            let function_id = format!("provider::{provider}::stream");
            let closer = reader.closer();
            let timeout = settings.stream_timeout_ms;
            // Holding the admission permit inside the call task makes the cap
            // a real bound on SDK pending stream invocations, including tasks
            // transferred to the post-terminal reaper.
            if inflight.aborted.load(Ordering::SeqCst) {
                drop(call_slot);
                break;
            }
            // Carry the caller's OTel context into the spawned task so the
            // provider stream nests under `router::chat` instead of rooting a
            // detached trace. `with_context` (not `cx.attach()`) because the
            // `ContextGuard` is `!Send` and can't cross the `.await` below.
            let parent_cx = iii_helpers::observability::opentelemetry::Context::current();
            let (outcome_tx, outcome_rx) = tokio::sync::oneshot::channel();
            let call_task = tokio::spawn(
                async move {
                    let _call_slot = call_slot;
                    let out = iii
                        .call(CallRequest {
                            function_id,
                            payload: stream_input,
                            action: None,
                            timeout_ms: Some(timeout),
                        })
                        .await;
                    let failed = out.is_err();
                    // Publish before closing: once the reader wakes on EOF the
                    // orchestration can classify function_not_found without
                    // waiting for (or racing) the provider task.
                    let _ = outcome_tx.send(out);
                    if failed {
                        closer();
                    }
                }
                .with_context(parent_cx),
            );

            let relay = relay_frames(
                &mut reader,
                sink.as_ref(),
                &RelayOpts {
                    idle: std::time::Duration::from_millis(settings.idle_timeout_ms),
                    pricing: pricing.clone(),
                    aborted: inflight.aborted.clone(),
                },
            )
            .await;
            // Relay completion owns the foreground attempt lifecycle. Closing
            // the reader propagates cancellation to a cooperative provider;
            // the reaper lets a non-cooperative call run only until its SDK
            // timeout without delaying Done/Error/Idle/Abort.
            reader.close();
            let call_outcome = finish_provider_call(call_task, outcome_rx).await;

            match relay {
                RelayResult::Done { terminal, .. } => {
                    let AssistantMessageEvent::Done { message } = terminal else {
                        unreachable!()
                    };
                    // A completed stream is definitive proof the provider is
                    // serving — heal a stale "down" flag (e.g. the boot-time
                    // reset in `RegistryStore::load`, or a past transient
                    // function_not_found) without waiting for a re-register.
                    if self
                        .registry
                        .set_availability_if_current(provider, provider_generation, true)
                        .await
                    {
                        self.events.provider_changed(provider, "available").await;
                    }
                    return Ok(ChatResponse {
                        ok: true,
                        provider: provider.to_string(),
                        model: call.model.clone(),
                        stop_reason: Some(message.stop_reason),
                        usage: message.usage,
                        error: None,
                        retried_usage: None,
                    });
                }
                RelayResult::ErrorFrame {
                    terminal,
                    forwarded,
                    terminal_forwarded,
                } => {
                    let AssistantMessageEvent::Error { error } = &terminal else {
                        unreachable!()
                    };
                    // A usage limit is `rate_limited` but never retried: every
                    // attempt would meet the same limit (D147).
                    let can_retry = !forwarded
                        && error.error_is_retryable()
                        && attempt < max_attempts
                        && !inflight.aborted.load(Ordering::SeqCst);
                    if can_retry {
                        if let Some(usage) = reported_usage(error) {
                            retried_usage.get_or_insert_default().add(usage);
                        }
                        if retried_attempt_may_have_spent(error) {
                            send_frame(&AssistantMessageEvent::Ping);
                        }
                        let delay = std::time::Duration::from_millis(backoff_ms(
                            attempt, 500, 8000, rand_unit,
                        ));
                        if inflight.wait_for_abort(delay).await {
                            break;
                        }
                        continue;
                    }
                    if !terminal_forwarded {
                        send_frame(&terminal);
                    }
                    let AssistantMessageEvent::Error { error } = terminal else {
                        unreachable!()
                    };
                    return Ok(ChatResponse {
                        ok: false,
                        provider: provider.to_string(),
                        model: call.model.clone(),
                        stop_reason: Some(StopReason::Error),
                        error: Some(provider_error_shape(&error, provider, &call.model)),
                        usage: error.usage,
                        retried_usage: None,
                    });
                }
                RelayResult::Aborted { partial, usage, .. } => {
                    last_partial = partial;
                    last_usage = usage;
                    break;
                }
                RelayResult::CallerGone { .. } => {
                    // Consumer abandoned the turn: reader-close propagation IS the cancel.
                    return Ok(ChatResponse {
                        ok: true,
                        provider: provider.to_string(),
                        model: call.model.clone(),
                        stop_reason: Some(StopReason::Aborted),
                        usage: None,
                        error: None,
                        retried_usage: None,
                    });
                }
                RelayResult::NoTerminal {
                    reason,
                    partial,
                    usage,
                    forwarded,
                } => {
                    last_partial = partial;
                    last_usage = usage.clone();
                    // Only the SDK's caller-side timer yields `Error::Timeout`
                    // here: the router's own stream budget ran out.
                    let budget_spent = matches!(call_outcome, Some(Err(Error::Timeout)));
                    if let Some(Err(err)) = call_outcome
                        && !forwarded
                    {
                        if let Some((message, kind)) = terminal_dispatch_error(&err) {
                            send_error_terminal(
                                sink.as_ref(),
                                last_partial.as_ref(),
                                &call.model,
                                provider,
                                message,
                                kind,
                                usage,
                            );
                            return Err(err);
                        }
                        if is_function_not_found(&err) {
                            let message = format!(
                                "Provider \"{provider}\" is temporarily unavailable. Try again or choose another provider."
                            );
                            let terminal_error = fail_with_terminal(
                                sink.as_ref(),
                                last_partial.as_ref(),
                                &call.model,
                                provider,
                                RouterCode::ProviderUnavailable,
                                message,
                                ErrorKind::Transient,
                                usage,
                            );
                            // Emit before availability persistence/event
                            // fan-out: neither side effect may hold the
                            // consumer's terminal frame hostage.
                            if self
                                .registry
                                .set_availability_if_current(provider, provider_generation, false)
                                .await
                            {
                                self.events.provider_changed(provider, "unavailable").await;
                            }
                            return Err(terminal_error);
                        }
                    }
                    let is_idle = matches!(reason, NoTerminalReason::Idle);
                    let can_retry = !forwarded
                        && !is_idle
                        && !budget_spent
                        && attempt < max_attempts
                        && !inflight.aborted.load(Ordering::SeqCst);
                    if can_retry {
                        // The provider closed mid-flight: it may have sent the request.
                        send_frame(&AssistantMessageEvent::Ping);
                        let delay = std::time::Duration::from_millis(backoff_ms(
                            attempt, 500, 8000, rand_unit,
                        ));
                        if inflight.wait_for_abort(delay).await {
                            break;
                        }
                        continue;
                    }
                    let (code, kind, message, detail) = if budget_spent {
                        (
                            RouterCode::StreamTimeout,
                            // Not retryable: the same request meets the same budget.
                            ErrorKind::Permanent,
                            format!(
                                "Provider \"{provider}\" did not finish the response within the router's stream time limit. Raise stream_timeout_ms in LLM Router settings to allow longer responses."
                            ),
                            format!(
                                "router stream_timeout_ms ({}ms) elapsed before provider {provider} finished",
                                settings.stream_timeout_ms
                            ),
                        )
                    } else if is_idle {
                        (
                            RouterCode::StreamIdleTimeout,
                            ErrorKind::Transient,
                            format!(
                                "Provider \"{provider}\" stopped responding before the answer completed. Try again."
                            ),
                            format!(
                                "provider {provider} stream idle past {}ms",
                                settings.idle_timeout_ms
                            ),
                        )
                    } else {
                        (
                            RouterCode::StreamIncomplete,
                            ErrorKind::Transient,
                            format!(
                                "Provider \"{provider}\" disconnected before completing the response. Try again."
                            ),
                            format!("provider {provider} stream ended without a terminal frame"),
                        )
                    };
                    let terminal = synthesize_error(
                        last_partial.as_ref(),
                        &call.model,
                        provider,
                        &message,
                        kind,
                        usage,
                        now_ms(),
                    );
                    send_frame(&terminal);
                    let AssistantMessageEvent::Error { error } = terminal else {
                        unreachable!()
                    };
                    return Ok(respond_err(
                        StopReason::Error,
                        code,
                        kind,
                        message,
                        Some(detail),
                        error.usage,
                    ));
                }
            }
        }

        // router::abort: synthesized done(aborted) carrying the partial.
        let terminal = synthesize_aborted(
            last_partial.as_ref(),
            &call.model,
            provider,
            last_usage,
            now_ms(),
        );
        send_frame(&terminal);
        let AssistantMessageEvent::Done { message } = terminal else {
            unreachable!()
        };
        Ok(ChatResponse {
            ok: true,
            provider: provider.to_string(),
            model: call.model.clone(),
            stop_reason: Some(StopReason::Aborted),
            usage: message.usage,
            error: None,
            retried_usage: None,
        })
    }
}

/// The flat prompt a sectioned request stands for.
pub fn join_sections(sections: &[PromptSection]) -> String {
    sections
        .iter()
        .map(|section| section.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Reconcile the structured and legacy prompt forms. Sections-only flattens
/// into `system_prompt` (every provider reads the string; only cache-aware
/// ones read the sections); both present must agree byte for byte. Legacy-only
/// is untouched, and nothing is synthesized when neither is present.
fn normalize_prompt_sections(call: &mut ChatCall) -> Result<(), String> {
    let Some(sections) = call.system_sections.as_deref() else {
        return Ok(());
    };
    let joined = join_sections(sections);
    match call.system_prompt.as_deref() {
        None => call.system_prompt = Some(joined),
        Some(prompt) if prompt != joined => {
            return Err("system_sections joined with \"\\n\\n\" must equal system_prompt".into());
        }
        Some(_) => {}
    }
    Ok(())
}

fn rand_unit() -> f64 {
    // uuid-derived cheap jitter: avoids pulling the rand crate for one knob
    (Uuid::new_v4().as_u128() % 1000) as f64 / 1000.0
}

/// Build the per-attempt `provider::<id>::stream` payload (the wire shape of
/// `types::router::ProviderStreamInput`). Optional fields are omitted, never
/// null — provider-side schemas reject `null` where a string or array is
/// expected. `resolution_key` is the request id: stable across retry attempts
/// within a turn, fresh per turn, so providers can dedupe per-turn credential
/// resolution. `session_id` remains stable across turns for provider affinity.
fn build_stream_input(
    call: &ChatCall,
    provider: &str,
    writer_ref: Value,
    max_output_tokens: Option<u64>,
    model_meta: Option<&crate::types::model::Model>,
    request_id: &str,
) -> Value {
    let mut input = serde_json::Map::new();
    input.insert("writer_ref".into(), writer_ref);
    input.insert("model".into(), Value::String(call.model.clone()));
    input.insert("messages".into(), call.messages.clone());
    // Omitted when the router has no budget to forward (no request, no
    // config, no soft cap, unknown model): the provider runs uncapped.
    insert_present(
        &mut input,
        "max_output_tokens",
        max_output_tokens.map(|v| json!(v)),
    );
    input.insert(
        "resolution_key".into(),
        Value::String(request_id.to_string()),
    );
    if call.local_only {
        input.insert("local_only".into(), Value::Bool(true));
    }
    insert_present(
        &mut input,
        "session_id",
        call.session_id.clone().map(Value::String),
    );
    insert_present(
        &mut input,
        "system_prompt",
        call.system_prompt.clone().map(Value::String),
    );
    insert_present(
        &mut input,
        "system_sections",
        call.system_sections
            .as_ref()
            .and_then(|sections| serde_json::to_value(sections).ok()),
    );
    insert_present(
        &mut input,
        "cache_intent",
        call.cache_intent
            .as_ref()
            .and_then(|intent| serde_json::to_value(intent).ok()),
    );
    insert_present(&mut input, "tools", call.tools.clone());
    insert_present(
        &mut input,
        "tool_choice",
        call.tool_choice
            .as_ref()
            .and_then(|choice| serde_json::to_value(choice).ok()),
    );
    insert_present(&mut input, "response_format", call.response_format.clone());
    insert_present(&mut input, "thinking_level", call.thinking_level.clone());
    insert_present(
        &mut input,
        "provider_options",
        call.provider_options
            .as_ref()
            .and_then(|o| o.get(provider))
            .cloned(),
    );
    insert_present(
        &mut input,
        "model_meta",
        model_meta.and_then(|m| serde_json::to_value(m).ok()),
    );
    Value::Object(input)
}

fn insert_present(map: &mut serde_json::Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(v) = value
        && !v.is_null()
    {
        map.insert(key.to_string(), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_shape_names_the_first_malformed_field() {
        let ok =
            json!({"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1});
        let cases = [
            (json!("hi"), "messages must be an array, got a string"),
            (
                json!([ok, "hi"]),
                "messages[1] must be an object, got a string",
            ),
            (
                json!([{"content": [], "timestamp": 1}]),
                "messages[0].role must be a string, got missing",
            ),
            (
                json!([{"role": "user", "content": "hi", "timestamp": 1}]),
                "messages[0].content must be an array of content blocks such as [{\"type\": \"text\", \"text\": \"...\"}], got a string",
            ),
            (
                json!([{"role": "user", "content": ["hi"], "timestamp": 1}]),
                "messages[0].content[0] must be an object with a string type, got a string",
            ),
            (
                json!([{"role": "user", "content": []}]),
                "messages[0].timestamp must be an integer in milliseconds, got missing",
            ),
            (
                json!([{"role": "user", "content": [], "timestamp": 1.5}]),
                "messages[0].timestamp must be an integer in milliseconds, got a number",
            ),
        ];
        for (messages, want) in cases {
            assert_eq!(
                message_shape_problem(&messages).as_deref(),
                Some(want),
                "{messages}"
            );
        }
    }

    #[test]
    fn message_shape_leaves_the_rest_to_the_provider() {
        // Roles, block types and extra fields this router does not know pass:
        // a newer provider may accept them.
        let messages = json!([
            {"role": "user", "content": [], "timestamp": 1},
            {"role": "future_role", "content": [{"type": "future_block", "x": 1}], "timestamp": 2, "extra": true},
        ]);
        assert_eq!(message_shape_problem(&messages), None);
        assert_eq!(message_shape_problem(&json!([])), None);
    }

    struct DropSignal(Option<tokio::sync::oneshot::Sender<()>>);

    impl Drop for DropSignal {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }

    fn remote(code: &str) -> Error {
        Error::Remote {
            code: code.into(),
            message: "m".into(),
            stacktrace: None,
        }
    }

    #[test]
    fn unknown_function_maps_only_the_engines_function_not_found_code() {
        assert!(is_function_not_found(&remote("function_not_found")));
        assert!(is_function_not_found(&remote("FUNCTION_NOT_FOUND")));
        // the configuration worker's missing-entry code must NOT flip availability
        assert!(!is_function_not_found(&remote("NOT_FOUND")));
        assert!(!is_function_not_found(&Error::Timeout));
        assert!(is_router_coded(&remote("router/not_configured")));
        assert!(!is_router_coded(&remote("function_not_found")));
        assert_eq!(
            terminal_dispatch_error(&remote("provider/invalid_request")).map(|(_, kind)| kind),
            Some(ErrorKind::Permanent)
        );
        assert!(terminal_dispatch_error(&remote("provider/upstream_unavailable")).is_none());
    }

    #[test]
    fn only_provider_unavailable_is_a_transient_pre_stream_decision() {
        assert_eq!(
            pre_stream_error_kind(RouterCode::ProviderUnavailable),
            ErrorKind::Transient
        );
        for code in [
            RouterCode::InvalidRequest,
            RouterCode::UnknownProvider,
            RouterCode::NoProviderForModel,
            RouterCode::AmbiguousModel,
            RouterCode::NotConfigured,
            RouterCode::StructuredOutputUnsupported,
            RouterCode::RegistrationRejected,
            RouterCode::RequestInProgress,
            RouterCode::CapacityExceeded,
            RouterCode::StreamSetupFailed,
            RouterCode::StreamIdleTimeout,
            RouterCode::StreamIncomplete,
            RouterCode::StreamTimeout,
            RouterCode::ProviderAuthExpired,
            RouterCode::ProviderRateLimited,
            RouterCode::ContextOverflow,
            RouterCode::ProviderTransient,
            RouterCode::ProviderRejected,
        ] {
            assert_eq!(
                pre_stream_error_kind(code),
                ErrorKind::Permanent,
                "{} must remain permanent",
                code.as_str()
            );
        }
    }

    #[test]
    fn provider_errors_have_stable_codes_and_actionable_public_messages() {
        let cases = [
            (
                ErrorKind::AuthExpired,
                RouterCode::ProviderAuthExpired,
                "Update its credentials",
            ),
            (
                ErrorKind::RateLimited,
                RouterCode::ProviderRateLimited,
                "Try again shortly",
            ),
            (
                ErrorKind::ContextOverflow,
                RouterCode::ContextOverflow,
                "larger context window",
            ),
            (
                ErrorKind::Transient,
                RouterCode::ProviderTransient,
                "Try again",
            ),
            (
                ErrorKind::Permanent,
                RouterCode::ProviderRejected,
                "provider settings",
            ),
        ];

        for (kind, code, action) in cases {
            let (actual_code, message) = provider_error_presentation(kind, "openai", "gpt-5");
            assert_eq!(actual_code, code);
            assert!(message.contains(action), "missing action in {message}");
            assert!(!message.contains("terminal frame"));
        }
    }

    fn provider_error(
        kind: Option<ErrorKind>,
        details: Option<crate::types::events::ErrorDetails>,
    ) -> crate::types::messages::AssistantMessage {
        let mut error = super::super::synthesize::empty_partial("m", "claude-code", 1);
        error.stop_reason = StopReason::Error;
        error.error_kind = kind;
        error.error_message = Some("upstream said no".into());
        error.error_details = details;
        error
    }

    #[test]
    fn a_usage_limit_is_rate_limited_but_never_retried_and_its_details_pass_through() {
        use crate::types::events::{ErrorDetails, UsageWindow};
        let details = ErrorDetails::usage_limit(Some(UsageWindow::Week), Some(1_800_000_000_000));
        let limited = provider_error(Some(ErrorKind::RateLimited), Some(details.clone()));
        assert!(!limited.error_is_retryable());

        let shape = provider_error_shape(&limited, "claude-code", "m");
        assert_eq!(shape.code, RouterCode::ProviderRateLimited.as_str());
        assert_eq!(shape.kind, Some(ErrorKind::RateLimited));
        assert_eq!(shape.retryable, Some(false));
        assert_eq!(shape.error_details, Some(details));
        assert_eq!(shape.detail.as_deref(), Some("upstream said no"));
        assert!(shape.message.contains("usage limit"), "{}", shape.message);
        let wire = serde_json::to_value(&shape).unwrap();
        assert_eq!(wire["error_details"]["usage_limit"], true);
        assert_eq!(wire["error_details"]["window"], "week");
    }

    #[test]
    fn an_error_shape_keeps_the_usage_limit_through_a_malformed_field() {
        let shape: ErrorShape = serde_json::from_value(serde_json::json!({
            "code": "router/provider_rate_limited",
            "message": "m",
            "error_details": { "usage_limit": true, "window": "week", "resets_at_ms": "soon" }
        }))
        .unwrap();
        assert_eq!(
            shape.error_details,
            Some(crate::types::events::ErrorDetails::usage_limit(
                Some(crate::types::events::UsageWindow::Week),
                None
            ))
        );
    }

    /// Prevents: a retried attempt that may have reached the provider
    /// leaving the caller no trace, so a budgeting caller releases a send
    /// whose earlier attempt spent tokens.
    #[test]
    fn only_a_bare_rate_limit_retry_is_silent() {
        assert!(!retried_attempt_may_have_spent(&provider_error(
            Some(ErrorKind::RateLimited),
            None
        )));
        assert!(retried_attempt_may_have_spent(&provider_error(
            Some(ErrorKind::Transient),
            None
        )));
        // Anthropic's refusals carry an empty usage: it reports nothing.
        let mut spent = provider_error(Some(ErrorKind::RateLimited), None);
        spent.usage = Some(crate::types::events::Usage::default());
        assert!(!retried_attempt_may_have_spent(&spent));
        spent.usage = Some(crate::types::events::Usage {
            input: Some(1),
            ..Default::default()
        });
        assert!(retried_attempt_may_have_spent(&spent));
    }

    #[test]
    fn a_plain_rate_limit_stays_retryable_without_details() {
        let busy = provider_error(Some(ErrorKind::RateLimited), None);
        assert!(busy.error_is_retryable());
        let shape = provider_error_shape(&busy, "claude-code", "m");
        assert_eq!(shape.retryable, Some(true));
        assert!(
            shape.message.contains("Try again shortly"),
            "{}",
            shape.message
        );
        assert!(
            serde_json::to_value(&shape)
                .unwrap()
                .get("error_details")
                .is_none()
        );

        // Details without the flag change nothing.
        let unflagged = provider_error(
            Some(ErrorKind::RateLimited),
            Some(crate::types::events::ErrorDetails::default()),
        );
        assert!(unflagged.error_is_retryable());
        // A kindless error stays the transient it always was.
        let kindless = provider_error(None, None);
        assert!(!kindless.error_is_retryable());
        assert_eq!(
            provider_error_shape(&kindless, "p", "m").retryable,
            Some(true)
        );
    }

    #[tokio::test]
    async fn provider_call_admission_slot_stays_held_while_the_rpc_is_reaped() {
        let slots = Arc::new(tokio::sync::Semaphore::new(1));
        let aborted = std::sync::atomic::AtomicBool::new(false);
        let ProviderCallAdmission::Admitted(call_slot) =
            try_acquire_provider_call_slot(slots.clone(), &aborted)
        else {
            panic!("first provider call must be admitted");
        };
        let (outcome_tx, outcome_rx) = tokio::sync::oneshot::channel::<ProviderCallOutcome>();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let (dropped_tx, mut dropped_rx) = tokio::sync::oneshot::channel();
        let call_task = tokio::spawn(async move {
            let _call_slot = call_slot;
            let _drop_signal = DropSignal(Some(dropped_tx));
            let _outcome_tx = outcome_tx;
            let _ = started_tx.send(());
            let _ = release_rx.await;
        });
        started_rx.await.unwrap();

        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            finish_provider_call(call_task, outcome_rx),
        )
        .await
        .expect("relay completion must not wait for the provider RPC timeout");

        assert!(outcome.is_none());
        assert!(
            slots.clone().try_acquire_owned().is_err(),
            "a second SDK invocation must not be admitted while the reaper owns the first"
        );
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(25), &mut dropped_rx)
                .await
                .is_err(),
            "cleanup must not abort the SDK call future"
        );

        release_tx.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(1), dropped_rx)
            .await
            .expect("the background reaper must observe bounded task completion")
            .expect("drop signal sender must remain alive until task completion");
        let permit = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            slots.clone().acquire_owned(),
        )
        .await
        .expect("the admission slot must be released after SDK task completion")
        .expect("test semaphore remains open");
        drop(permit);
    }

    #[tokio::test]
    async fn saturated_provider_call_is_rejected_transiently_then_admitted_after_release() {
        use crate::chat::relay::{ReadEvent, RelayRead};
        use crate::testkit::fake_channels::FakeChannel;
        use std::time::Duration;

        let slots = Arc::new(tokio::sync::Semaphore::new(1));
        let aborted = std::sync::atomic::AtomicBool::new(false);
        let ProviderCallAdmission::Admitted(first_slot) =
            try_acquire_provider_call_slot(slots.clone(), &aborted)
        else {
            panic!("first provider call must be admitted");
        };
        assert!(
            matches!(
                try_acquire_provider_call_slot(slots.clone(), &aborted),
                ProviderCallAdmission::Saturated
            ),
            "a full limiter must reject synchronously rather than queue"
        );

        let ch = FakeChannel::new();
        let response =
            provider_call_saturated_response(&ch.writer, None, "busy-model", "busy-provider", None);
        assert!(!response.ok);
        assert_eq!(response.stop_reason, Some(StopReason::Error));
        let error = response.error.as_ref().unwrap();
        assert_eq!(error.code, RouterCode::CapacityExceeded.as_str());
        assert_eq!(error.kind, Some(ErrorKind::Transient));
        assert_eq!(error.retryable, Some(true));
        assert!(error.message.contains("try again"));
        assert!(error.detail.as_deref().unwrap().contains("capacity"));

        let mut reader = ch.reader;
        let ReadEvent::Msg(frame) = reader.next(Duration::from_millis(50)).await else {
            panic!("saturation must emit a terminal error frame");
        };
        let AssistantMessageEvent::Error { error } =
            serde_json::from_str::<AssistantMessageEvent>(&frame).unwrap()
        else {
            panic!("saturation terminal must be an error");
        };
        assert_eq!(error.error_kind, Some(ErrorKind::Transient));
        assert!(matches!(
            reader.next(Duration::from_millis(25)).await,
            ReadEvent::Timeout
        ));

        aborted.store(true, Ordering::SeqCst);
        assert!(matches!(
            try_acquire_provider_call_slot(slots.clone(), &aborted),
            ProviderCallAdmission::Aborted
        ));
        aborted.store(false, Ordering::SeqCst);

        drop(first_slot);
        let ProviderCallAdmission::Admitted(_next_slot) =
            try_acquire_provider_call_slot(slots, &aborted)
        else {
            panic!("released capacity must admit the next provider call");
        };
    }

    #[tokio::test]
    async fn dispatch_error_published_before_reader_close_survives_task_cleanup() {
        let (outcome_tx, outcome_rx) = tokio::sync::oneshot::channel::<ProviderCallOutcome>();
        let (published_tx, published_rx) = tokio::sync::oneshot::channel();
        let call_task = tokio::spawn(async move {
            let _ = outcome_tx.send(Err(remote("function_not_found")));
            let _ = published_tx.send(());
        });
        published_rx.await.unwrap();

        let outcome = finish_provider_call(call_task, outcome_rx)
            .await
            .expect("published outcome must be retained");
        assert!(is_function_not_found(&outcome.unwrap_err()));
    }

    #[tokio::test]
    async fn provider_unavailable_failure_emits_exactly_one_terminal_error() {
        use crate::chat::relay::{ReadEvent, RelayRead};
        use crate::testkit::fake_channels::FakeChannel;
        use std::time::Duration;

        let ch = FakeChannel::new();
        let err = fail_with_terminal(
            &ch.writer,
            None,
            "ghost-model",
            "ghost",
            RouterCode::ProviderUnavailable,
            "provider ghost unavailable".into(),
            ErrorKind::Transient,
            None,
        );
        assert!(matches!(
            err,
            Error::Remote { ref code, .. } if code == "router/provider_unavailable"
        ));

        let mut reader = ch.reader;
        let ReadEvent::Msg(frame) = reader.next(Duration::from_millis(50)).await else {
            panic!("expected terminal error frame");
        };
        let event: AssistantMessageEvent = serde_json::from_str(&frame).unwrap();
        let AssistantMessageEvent::Error { error } = event else {
            panic!("provider_unavailable must emit an error terminal");
        };
        assert_eq!(error.error_kind, Some(ErrorKind::Transient));
        assert_eq!(
            error.error_message.as_deref(),
            Some("provider ghost unavailable")
        );
        assert!(matches!(
            reader.next(Duration::from_millis(25)).await,
            ReadEvent::Timeout
        ));
    }

    /// A pre-stream failure (here: a model that routes to no provider) must
    /// still emit exactly one terminal error frame to the sink. Without it,
    /// `router::complete`'s drain blocks for the full reader budget and
    /// `router::chat` streaming consumers never see a terminal.
    #[tokio::test]
    async fn pre_stream_routing_failure_emits_one_error_terminal_frame() {
        use crate::catalog::store::CatalogStore;
        use crate::chat::inflight::InflightMap;
        use crate::chat::relay::{ReadEvent, RelayRead};
        use crate::config::state::new_config_cell;
        use crate::events::RouterEvents;
        use crate::registry::store::RegistryStore;
        use crate::testkit::fake_channels::FakeChannel;
        use std::time::Duration;

        // empty registry + empty catalog → nothing routes "ghost-model".
        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        let events = RouterEvents::register(&iii);
        let pipeline = ChatPipeline {
            iii: iii.clone(),
            registry: Arc::new(RegistryStore::new(iii.clone())),
            catalog: Arc::new(CatalogStore::new(iii.clone())),
            inflight: Arc::new(InflightMap::default()),
            config: new_config_cell(Value::Null),
            secrets: Arc::new(SecretCache::new(crate::secrets::bus_fetch(iii.clone()))),
            events,
        };

        let ch = FakeChannel::new();
        let sink: Arc<dyn FrameSink> = Arc::new(ch.writer.clone());
        let call: ChatCall = serde_json::from_value(json!({
            "model": "ghost-model-routes-nowhere",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
        }))
        .unwrap();

        let result = pipeline.run(call, sink).await;
        assert!(
            result.is_err(),
            "routing failure still surfaces an error to the caller"
        );

        let mut reader = ch.reader;
        let first = reader.next(Duration::from_millis(50)).await;
        let ReadEvent::Msg(m) = first else {
            panic!("expected a terminal error frame on the channel, got {first:?}");
        };
        let ev: AssistantMessageEvent = serde_json::from_str(&m).unwrap();
        let AssistantMessageEvent::Error { error } = &ev else {
            panic!("frame must be a terminal error, got {ev:?}");
        };
        // A pre-stream failure is permanent — retrying won't fix a bad model or
        // an unrouted request. A `transient` kind would mislead a streaming
        // consumer that inspects error_kind into retrying.
        assert_eq!(
            error.error_kind,
            Some(crate::types::events::ErrorKind::Permanent),
            "pre-stream error frames must be permanent, not retryable"
        );
        let second = reader.next(Duration::from_millis(50)).await;
        assert!(
            matches!(second, ReadEvent::Eof | ReadEvent::Timeout),
            "exactly one frame expected, got a second: {second:?}"
        );
    }

    #[test]
    fn a_provider_can_declare_its_own_tools_without_a_router_change() {
        use crate::types::router::ProviderDeclaration;

        let provider = |id: &str, own: bool, supports: bool| -> ProviderDeclaration {
            serde_json::from_value(json!({
                "id": id,
                "runs_own_tools": own,
                "supports_tool_choice": supports,
            }))
            .unwrap()
        };
        let agent = provider("another-agent", true, false);
        assert!(ToolChoice::NONE.unsupported_by(&agent, false).is_some());
        assert!(ToolChoice::AUTO.unsupported_by(&agent, false).is_none());
        let capable = provider("another-agent", true, true);
        assert!(ToolChoice::NONE.unsupported_by(&capable, false).is_none());

        // An explicit declaration takes precedence over the old-build fallback.
        let plain = provider("cursor", false, false);
        assert!(ToolChoice::NONE.unsupported_by(&plain, false).is_none());
        assert!(ToolChoice::NONE.unsupported_by(&plain, true).is_some());
    }

    /// A provider that does not declare `supports_tool_choice` is refused
    /// anything but `auto`, so it never drops a forced or forbidden call.
    #[test]
    fn a_tool_choice_reaches_only_a_provider_that_applies_it() {
        // The registry as chat and count_tokens read it: one provider per
        // declaration, the one the turn routed to looked up by id.
        let records = |supports: Option<bool>| -> Vec<crate::registry::store::ProviderRecord> {
            let mut declaration = json!({ "id": "p" });
            if let Some(flag) = supports {
                declaration["supports_tool_choice"] = json!(flag);
            }
            vec![
                serde_json::from_value(json!({
                    "declaration": declaration,
                    "token_hash": "",
                    "worker_id": null,
                    "available": true,
                    "registered_at": 0,
                }))
                .unwrap(),
            ]
        };
        let choice = |value: Value| -> ToolChoice { serde_json::from_value(value).unwrap() };
        for asked in [
            json!("none"),
            json!("required"),
            json!({ "function_id": "todo::add" }),
        ] {
            for silent in [None, Some(false)] {
                let problem =
                    tool_choice_refusal(Some(&choice(asked.clone())), true, &records(silent), "p")
                        .unwrap_or_else(|| panic!("{asked} reached a provider that ignores it"));
                assert!(problem.contains("does not apply tool_choice"), "{problem}");
            }
            let honoured = tool_choice_refusal(
                Some(&choice(asked.clone())),
                true,
                &records(Some(true)),
                "p",
            );
            assert_eq!(honoured, None, "{asked}");
        }
        // auto, or no choice at all, goes to every provider
        let auto = choice(json!("auto"));
        assert_eq!(
            tool_choice_refusal(Some(&auto), true, &records(None), "p"),
            None
        );
        assert_eq!(tool_choice_refusal(None, true, &records(None), "p"), None);
        // none with no tools changes nothing, so a provider without support takes it
        let none = choice(json!("none"));
        assert_eq!(
            tool_choice_refusal(Some(&none), false, &records(None), "p"),
            None
        );
        // Cursor and older xAI workers may use tools even without client tools.
        for id in ["cursor", "xai"] {
            for support in [None, Some(false)] {
                let mut provider = records(support);
                provider[0].declaration.id = id.into();
                let problem = tool_choice_refusal(Some(&none), false, &provider, id)
                    .unwrap_or_else(|| panic!("none reached {id} without tool choice support"));
                assert!(problem.contains("does not apply tool_choice"), "{problem}");
                assert_eq!(tool_choice_refusal(None, false, &provider, id), None);
                assert_eq!(tool_choice_refusal(Some(&auto), false, &provider, id), None);
            }
        }
        // a provider routing did not find is routing's to report
        let required = choice(json!("required"));
        assert_eq!(
            tool_choice_refusal(Some(&required), true, &records(None), "q"),
            None
        );
    }

    /// A tool choice the turn cannot honour fails before routing as
    /// `router/invalid_request` naming `tool_choice`, with exactly one
    /// permanent terminal frame, like every other pre-stream failure.
    #[tokio::test]
    async fn an_impossible_tool_choice_fails_before_dispatch() {
        use crate::catalog::store::CatalogStore;
        use crate::chat::inflight::InflightMap;
        use crate::chat::relay::{ReadEvent, RelayRead};
        use crate::config::state::new_config_cell;
        use crate::events::RouterEvents;
        use crate::registry::store::RegistryStore;
        use crate::testkit::fake_channels::FakeChannel;
        use std::time::Duration;

        let iii = iii_sdk::register_worker("ws://127.0.0.1:0", iii_sdk::InitOptions::default());
        let events = RouterEvents::register(&iii);
        let pipeline = ChatPipeline {
            iii: iii.clone(),
            registry: Arc::new(RegistryStore::new(iii.clone())),
            catalog: Arc::new(CatalogStore::new(iii.clone())),
            inflight: Arc::new(InflightMap::default()),
            config: new_config_cell(Value::Null),
            secrets: Arc::new(SecretCache::new(crate::secrets::bus_fetch(iii.clone()))),
            events,
        };
        let tool = json!({ "name": "todo::list", "description": "d", "parameters": {} });
        for (extra, want) in [
            (
                json!({ "tool_choice": "required" }),
                r#"tool_choice is "required" but tools is empty"#,
            ),
            (
                json!({ "tool_choice": { "function_id": "todo::add" } }),
                "tool_choice names function \"todo::add\", which is not in tools",
            ),
            (
                json!({ "tools": [tool], "tool_choice": { "function_id": "todo::add" } }),
                "tool_choice names function \"todo::add\", which is not in tools",
            ),
        ] {
            let mut body = json!({
                // routes nowhere: only the tool choice check can fail first
                "model": "ghost-model-routes-nowhere",
                "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
            });
            body.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let call: ChatCall = serde_json::from_value(body).unwrap();
            let ch = FakeChannel::new();
            let sink: Arc<dyn FrameSink> = Arc::new(ch.writer.clone());

            let Err(Error::Remote { code, message, .. }) = pipeline.run(call, sink).await else {
                panic!("{extra}: expected a router error");
            };
            assert_eq!(code, "router/invalid_request", "{extra}");
            assert_eq!(message, format!("The tool choice is invalid: {want}."));

            let mut reader = ch.reader;
            let ReadEvent::Msg(frame) = reader.next(Duration::from_millis(50)).await else {
                panic!("{extra}: expected a terminal error frame");
            };
            let AssistantMessageEvent::Error { error } = serde_json::from_str(&frame).unwrap()
            else {
                panic!("{extra}: the frame must be a terminal error");
            };
            assert_eq!(
                error.error_kind,
                Some(crate::types::events::ErrorKind::Permanent)
            );
            assert!(matches!(
                reader.next(Duration::from_millis(50)).await,
                ReadEvent::Eof | ReadEvent::Timeout
            ));
        }
    }

    #[test]
    fn the_tool_choice_check_reads_tool_names_only() {
        let call = |body: Value| -> ChatCall { serde_json::from_value(body).unwrap() };
        let tools = json!([
            { "name": "todo::list", "description": "d", "parameters": {} },
            { "description": "no name" },
            "not an object",
        ]);
        for (choice, problem) in [
            (json!(null), false),
            (json!("auto"), false),
            (json!("none"), false),
            (json!("required"), false),
            (json!({ "function_id": "todo::list" }), false),
            (json!({ "function_id": "todo::add" }), true),
        ] {
            let with_tools = call(json!({
                "model": "m", "messages": [], "tools": tools, "tool_choice": choice,
            }));
            assert_eq!(
                tool_choice_problem(&with_tools).is_some(),
                problem,
                "{choice}"
            );
        }
        // `auto` and `none` need no tools; anything that forces a call does.
        for (choice, problem) in [
            (json!("auto"), false),
            (json!("none"), false),
            (json!("required"), true),
            (json!({ "function_id": "todo::list" }), true),
        ] {
            for tools in [json!(null), json!([]), json!("not a list")] {
                let without = call(json!({
                    "model": "m", "messages": [], "tools": tools, "tool_choice": choice,
                }));
                assert_eq!(
                    tool_choice_problem(&without).is_some(),
                    problem,
                    "{choice} with tools {tools}"
                );
            }
        }
    }

    /// The engine's answer for the serving stream function: its request
    /// schema says whether it takes `tool_choice`; a function the engine does
    /// not know is left to the call, which reports it.
    #[test]
    fn the_serving_function_takes_tool_choice_when_its_schema_lists_it() {
        let id = "provider::p::stream";
        let answer = |entry: Value| json!({ "functions": [entry] });
        assert_eq!(
            takes_tool_choice(
                &answer(json!({ "function_id": id,
                    "request_schema": { "properties": { "tool_choice": {}, "model": {} } } })),
                id
            ),
            Ok(true)
        );
        assert_eq!(
            takes_tool_choice(
                &answer(json!({ "function_id": id,
                    "request_schema": { "properties": { "model": {} } } })),
                id
            ),
            Ok(false)
        );
        assert_eq!(
            takes_tool_choice(&answer(json!({ "function_id": id })), id),
            Ok(false)
        );
        // Only the engine's not_found marker is left to the call.
        assert_eq!(
            takes_tool_choice(
                &answer(json!({ "function_id": id, "error": "not_found" })),
                id
            ),
            Ok(true)
        );
        assert!(
            takes_tool_choice(
                &answer(json!({ "function_id": id, "error": "forbidden" })),
                id
            )
            .is_err()
        );
        assert!(takes_tool_choice(&json!({ "functions": [] }), id).is_err());
    }

    #[test]
    fn a_malformed_tool_choice_is_a_request_error_naming_the_field() {
        let err = serde_json::from_value::<ChatFnInput>(json!({
            "writer_ref": { "channel_id": "c", "access_key": "k", "direction": "write" },
            "model": "m", "messages": [], "tool_choice": "any",
        }))
        .unwrap_err();
        let Error::Remote { code, message, .. } =
            crate::types::errors::invalid_request_from_serde(err)
        else {
            panic!("expected a router error");
        };
        assert_eq!(code, "router/invalid_request");
        assert!(message.starts_with("tool_choice must be"), "{message}");
    }

    /// A tool written as an array is named as a provider decodes it, so a
    /// named choice cannot slip past the collision check with one.
    #[test]
    fn a_tool_written_as_an_array_is_named_as_a_provider_reads_it() {
        let call: ChatCall = serde_json::from_value(json!({
            "model": "m",
            "messages": [],
            "tools": [
                { "name": "todo::add", "description": "d", "parameters": {} },
                ["todo__add", "other", {}, null, null],
            ],
            "tool_choice": { "function_id": "todo::add" },
        }))
        .unwrap();
        assert_eq!(tool_names(&call), ["todo::add", "todo__add"]);
        assert!(
            tool_choice_problem(&call).is_some_and(|problem| problem.contains("same tool name")),
            "{:?}",
            tool_choice_problem(&call)
        );
    }

    #[test]
    fn stream_input_forwards_the_tool_choice_verbatim() {
        let writer_ref = json!({ "channel_id": "c", "access_key": "k", "direction": "write" });
        for choice in [
            json!("auto"),
            json!("none"),
            json!("required"),
            json!({ "function_id": "todo::add" }),
        ] {
            let call: ChatCall = serde_json::from_value(json!({
                "model": "m",
                "messages": [],
                "tools": [{ "name": "todo::add", "description": "d", "parameters": {} }],
                "tool_choice": choice,
            }))
            .unwrap();
            let input = build_stream_input(&call, "anthropic", writer_ref.clone(), None, None, "r");
            assert_eq!(input["tool_choice"], choice);
            // and the provider reads back the same choice
            let typed: crate::types::router::ProviderStreamInput =
                serde_json::from_value(input).unwrap();
            assert_eq!(
                serde_json::to_value(typed.tool_choice.unwrap()).unwrap(),
                choice
            );
        }
        // Absent (or null) stays absent: the payload is what it was before.
        for body in [
            json!({ "model": "m", "messages": [] }),
            json!({ "model": "m", "messages": [], "tool_choice": null }),
        ] {
            let call: ChatCall = serde_json::from_value(body).unwrap();
            let input = build_stream_input(&call, "anthropic", writer_ref.clone(), None, None, "r");
            assert!(input.get("tool_choice").is_none(), "{input}");
        }
    }

    /// Provider-side schemas reject `null` where a string or array is
    /// expected, so absent options must be omitted keys, never null values.
    /// `resolution_key` must always be present and stable across the retry
    /// attempts of one request.
    #[test]
    fn stream_input_omits_absent_options_and_carries_resolution_key() {
        let call: ChatCall = serde_json::from_value(json!({
            "model": "claude-test",
            "messages": [],
            "retry_max": 1,
        }))
        .unwrap();
        let writer_ref = json!({ "channel_id": "c", "access_key": "k", "direction": "write" });

        let attempt1 = build_stream_input(
            &call,
            "anthropic",
            writer_ref.clone(),
            Some(32_000),
            None,
            "req-1",
        );
        let attempt2 = build_stream_input(
            &call,
            "anthropic",
            writer_ref.clone(),
            Some(32_000),
            None,
            "req-1",
        );

        let obj = attempt1.as_object().unwrap();
        assert!(
            !obj.contains_key("retry_max"),
            "the caller's retry ceiling belongs to the router, not the provider payload"
        );
        for absent in [
            "system_prompt",
            "system_sections",
            "cache_intent",
            "tools",
            "tool_choice",
            "response_format",
            "thinking_level",
            "provider_options",
            "model_meta",
            "session_id",
            "local_only",
        ] {
            assert!(
                !obj.contains_key(absent),
                "{absent} must be omitted, not null"
            );
        }
        assert!(
            obj.values().all(|v| !v.is_null()),
            "no null values on the wire"
        );
        assert_eq!(obj["resolution_key"], json!("req-1"));
        assert_eq!(obj["max_output_tokens"], json!(32_000));
        assert_eq!(
            attempt1["resolution_key"], attempt2["resolution_key"],
            "resolution_key is stable across attempts of one request"
        );

        // No budget to forward: the key is omitted, never null or 0.
        let uncapped =
            build_stream_input(&call, "anthropic", writer_ref.clone(), None, None, "req-1");
        assert!(
            !uncapped
                .as_object()
                .unwrap()
                .contains_key("max_output_tokens"),
            "uncapped requests omit max_output_tokens"
        );

        // Present options ride through, and provider_options narrows to this
        // provider's slice.
        let call: ChatCall = serde_json::from_value(json!({
            "model": "claude-test",
            "messages": [],
            "system_prompt": "be brief",
            "tools": [{ "name": "t", "description": "d", "parameters": {} }],
            "thinking_level": "high",
            "session_id": "s_1",
            "provider_options": { "anthropic": { "beta": true }, "openai": { "x": 1 } },
        }))
        .unwrap();
        let input = build_stream_input(&call, "anthropic", writer_ref, Some(8192), None, "req-2");
        assert_eq!(input["system_prompt"], json!("be brief"));
        assert_eq!(input["thinking_level"], json!("high"));
        assert_eq!(input["session_id"], json!("s_1"));
        assert_eq!(input["provider_options"], json!({ "beta": true }));
    }

    #[test]
    fn stream_input_forwards_system_sections_and_cache_intent() {
        let call: ChatCall = serde_json::from_value(json!({
            "model": "claude-test",
            "messages": [],
            "system_prompt": "stable\n\ndynamic",
            "system_sections": [
                { "text": "stable", "cache_boundary": true },
                { "text": "dynamic" }
            ],
            "cache_intent": { "surface_digest": "sha256:abc" },
        }))
        .unwrap();
        let writer_ref = json!({ "channel_id": "c", "access_key": "k", "direction": "write" });
        let input = build_stream_input(&call, "anthropic", writer_ref, None, None, "req-3");
        assert_eq!(input["system_prompt"], json!("stable\n\ndynamic"));
        assert_eq!(
            input["system_sections"],
            json!([
                { "text": "stable", "cache_boundary": true },
                { "text": "dynamic", "cache_boundary": false }
            ])
        );
        assert_eq!(
            input["cache_intent"],
            json!({ "surface_digest": "sha256:abc" })
        );
    }

    /// Sections-only flattens into the legacy string; both forms present must
    /// agree; legacy-only and neither are left alone.
    #[test]
    fn prompt_sections_normalize_or_reject() {
        let call = |body: Value| -> ChatCall { serde_json::from_value(body).unwrap() };
        let mut only_sections = call(json!({
            "model": "m", "messages": [],
            "system_sections": [{ "text": "a", "cache_boundary": true }, { "text": "b" }],
        }));
        assert!(normalize_prompt_sections(&mut only_sections).is_ok());
        assert_eq!(only_sections.system_prompt.as_deref(), Some("a\n\nb"));

        let mut agreeing = call(json!({
            "model": "m", "messages": [], "system_prompt": "a\n\nb",
            "system_sections": [{ "text": "a" }, { "text": "b" }],
        }));
        assert!(normalize_prompt_sections(&mut agreeing).is_ok());

        let mut lying = call(json!({
            "model": "m", "messages": [], "system_prompt": "a\n\nc",
            "system_sections": [{ "text": "a" }, { "text": "b" }],
        }));
        assert!(
            normalize_prompt_sections(&mut lying)
                .unwrap_err()
                .contains("system_sections")
        );

        let mut legacy = call(json!({ "model": "m", "messages": [], "system_prompt": "a" }));
        assert!(normalize_prompt_sections(&mut legacy).is_ok());
        assert_eq!(legacy.system_prompt.as_deref(), Some("a"));
        let mut neither = call(json!({ "model": "m", "messages": [] }));
        assert!(normalize_prompt_sections(&mut neither).is_ok());
        assert!(neither.system_prompt.is_none());
    }
}

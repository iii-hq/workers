//! `llm-router` client: stream a completion (`router::chat`), abort one
//! (`router::abort`), and read model capabilities (`router::models::get` /
//! `router::models::supports`).
//!
//! `chat` opens a harness-owned channel, hands the router its write end, and
//! reads `AssistantMessageEvent` frames off the read end while the call is
//! held open. Intermediate partials are forwarded to a [`StreamSink`]
//! (coalesced by `coalesce_ms`); the final assembled message comes from the
//! terminal `done` / `error` frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use iii_helpers::observability::opentelemetry::trace::FutureExt as _;
use iii_sdk::IIIClient;
use iii_sdk::Pipe;
use iii_sdk::protocol::CallRequest;
use iii_sdk::protocol::ChannelItem;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::sync::{Notify, watch};

#[path = "generation_capture.rs"]
pub(crate) mod generation_capture;

use crate::error::HarnessError;
use crate::types::event::{
    AssistantMessageEvent, ErrorKind, FunctionCallArgumentsPreview, StopReason,
};
use crate::types::message::{AssistantMessage, ErrorDetails, empty_assistant};
use crate::types::model::{AgentFunction, Model, ProviderDefaults, ThinkingLevel};

/// Rewrite every attachment reference in a router-bound message list (wire
/// JSON form of `AgentMessage`) for the model: each `{"type":"file"}` block
/// becomes, in place, its `<attachment>` text block naming
/// `session::read-attachment` for `session_id`, and `{"type":"image"}` blocks
/// lose their `attachment_id` link (the inline bytes stay), recursing into
/// `function_result` blocks. What a person sent also loses its blank text,
/// and gets the names of its files for their tokens. The `Value` twin of
/// [`crate::types::message::AgentMessage::strip_file_blocks`]: both produce
/// the same blocks, file for file.
pub(crate) fn strip_file_blocks(messages: &mut [Value], session_id: Option<&str>) {
    for message in messages.iter_mut() {
        let from_user = message["role"] == "user";
        let sent = from_user || message["role"] == "custom";
        if let Some(content) = message.get_mut("content") {
            if sent {
                drop_blank_text(content);
            }
            if from_user
                && let Some(placed) =
                    crate::types::attachment_names::place_wire(content, session_id)
            {
                *content = placed;
            }
            let mut twins = std::collections::HashSet::new();
            collect_image_twins(content, &mut twins);
            strip_file_blocks_in_content(content, session_id, &twins);
        }
    }
}

/// The `Value` twin of
/// [`crate::types::content::ContentBlock::drop_blank_text`].
fn drop_blank_text(content: &mut Value) {
    let Some(blocks) = content.as_array_mut() else {
        return;
    };
    let blank =
        |b: &Value| b["type"] == "text" && b["text"].as_str().is_some_and(|t| t.trim().is_empty());
    if blocks.iter().any(|b| !blank(b)) {
        blocks.retain(|b| !blank(b));
    }
}

/// The `attachment_id` of every linked image in `content` (recursing into
/// `function_result`): the files whose picture the message already carries.
fn collect_image_twins(content: &Value, twins: &mut std::collections::HashSet<String>) {
    let Some(blocks) = content.as_array() else {
        return;
    };
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("image") => {
                if let Some(id) = block.get("attachment_id").and_then(Value::as_str) {
                    twins.insert(id.to_string());
                }
            }
            Some("function_result") => {
                if let Some(nested) = block.get("content") {
                    collect_image_twins(nested, twins);
                }
            }
            _ => {}
        }
    }
}

fn strip_file_blocks_in_content(
    content: &mut Value,
    session_id: Option<&str>,
    twins: &std::collections::HashSet<String>,
) {
    let Some(blocks) = content.as_array_mut() else {
        return;
    };
    for block in blocks.iter_mut() {
        match block.get("type").and_then(Value::as_str) {
            Some("file") => {
                let field = |key: &str| block.get(key).and_then(Value::as_str).unwrap_or_default();
                let attachment_id = field("attachment_id");
                let text = crate::types::content::attachment_text(
                    attachment_id,
                    field("name"),
                    field("mime"),
                    block.get("size").and_then(Value::as_u64).unwrap_or(0),
                    session_id,
                    twins.contains(attachment_id),
                );
                *block = json!({ "type": "text", "text": text });
            }
            Some("function_result") => {
                if let Some(nested) = block.get_mut("content") {
                    strip_file_blocks_in_content(nested, session_id, twins);
                }
            }
            // The link only serves lazy transcript readers; providers get
            // the inline bytes and must not see session-manager ids.
            Some("image") => {
                if let Some(obj) = block.as_object_mut() {
                    obj.remove("attachment_id");
                }
            }
            _ => {}
        }
    }
}

/// Receives coalesced partial assistant messages as a stream progresses.
#[async_trait]
pub trait StreamSink: Send + Sync {
    async fn on_update(&self, message: &AssistantMessage);
}

/// Inputs for one `router::chat` turn.
pub struct ChatParams {
    /// Internal sidecar, never serialized into the provider request.
    pub(crate) source_hints: generation_capture::SourceHints,
    pub turn_id: String,
    pub step: u64,
    pub request_id: String,
    pub session_id: String,
    pub model: String,
    pub provider: Option<String>,
    pub system_prompt: Option<String>,
    pub messages: Vec<Value>,
    pub tools: Vec<AgentFunction>,
    pub response_format: Option<Value>,
    pub max_output_tokens: Option<u64>,
    pub thinking_level: Option<ThinkingLevel>,
    pub provider_options: Option<Value>,
    /// Ordered `{text, cache_boundary}` sections behind `system_prompt`
    /// (stable prefix first); the flat string stays the sections joined with
    /// "\n\n" so legacy readers see the same prompt.
    pub system_sections: Option<Value>,
    /// `{surface_digest}` naming the stable prefix for provider cache routing.
    pub cache_intent: Option<Value>,
}

/// Structured failure returned by `router::chat`.
///
/// `message` is safe public copy. `detail` retains provider/transport context
/// for the durable operator record without making it the user-facing summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatError {
    pub code: Option<String>,
    pub message: String,
    pub detail: Option<String>,
    pub kind: Option<ErrorKind>,
    pub retryable: Option<bool>,
    /// The error's details beyond its kind (D147): a usage limit, its window
    /// and its reset.
    pub error_details: Option<ErrorDetails>,
}

impl ChatError {
    fn with_terminal_fallback(
        mut self,
        terminal_detail: Option<&str>,
        terminal_kind: Option<ErrorKind>,
        terminal_details: Option<&ErrorDetails>,
    ) -> Self {
        if self.detail.is_none() {
            self.detail = terminal_detail.map(str::to_string);
        }
        if self.kind.is_none() {
            self.kind = terminal_kind;
        }
        if self.error_details.is_none() {
            self.error_details = terminal_details.cloned();
        }
        if self.retryable.is_none() {
            self.retryable = retryable(self.kind, self.error_details.as_ref());
        }
        // A usage limit stays `rate_limited` (D147), yet no retry passes it
        // before its reset, whatever the router said.
        if ErrorDetails::usage_limit(self.error_details.as_ref()).is_some() {
            self.retryable = Some(false);
        }
        self
    }
}

/// Whether an error of this kind may succeed on retry: a usage limit never
/// does, though its kind is the retryable `rate_limited`.
pub(crate) fn retryable(kind: Option<ErrorKind>, details: Option<&ErrorDetails>) -> Option<bool> {
    kind.map(|kind| kind.is_retryable() && ErrorDetails::usage_limit(details).is_none())
}

/// The assembled result of one stream.
pub struct ChatOutcome {
    /// Internal dispatch identity, absent for a replay without a new dispatch.
    pub generation_id: Option<String>,
    pub message: AssistantMessage,
    pub ok: bool,
    pub stop_reason: Option<StopReason>,
    pub error: Option<ChatError>,
    /// A frame other than the terminal one arrived (a keepalive ping
    /// included): the provider took the request and may have spent tokens.
    pub streamed: bool,
    /// What the attempts the router retried reported: spent on this send,
    /// but not part of the message's usage.
    pub retried_usage: Option<crate::types::event::Usage>,
}

/// The router's code for a provider's own permanent error event.
const PROVIDER_REJECTED: &str = "router/provider_rejected";
/// A provider's code for a request it refused before sending it.
const PROVIDER_INVALID_REQUEST: &str = "provider/invalid_request";

impl ChatOutcome {
    /// The provider refused the request before it took it: a sign-in, rate
    /// or context-size refusal that came alone, with no output and no usage
    /// (the empty `usage: {}` of an Anthropic or Claude Code refusal reports
    /// none). It spent nothing, so it releases its budget reservation instead
    /// of charging it.
    pub fn refused_before_generation(&self) -> bool {
        self.failed_with_nothing_produced()
            && matches!(
                self.error.as_ref().and_then(|error| error.kind),
                Some(ErrorKind::AuthExpired | ErrorKind::RateLimited | ErrorKind::ContextOverflow)
            )
    }

    /// The provider refused the request as invalid before producing anything:
    /// a permanent refusal that came alone, with no output and no usage, from
    /// the provider itself (its error before the stream opened, or its own
    /// refusal before sending). On a provider-native JSON step it is the
    /// schema the provider will not take. The router's own permanent errors
    /// (a stream past its time limit, which the provider may have run) carry
    /// other codes and are not refusals.
    pub fn refused_as_invalid(&self) -> bool {
        self.failed_with_nothing_produced()
            && self.error.as_ref().is_some_and(|error| {
                error.kind == Some(ErrorKind::Permanent)
                    && matches!(
                        error.code.as_deref(),
                        Some(PROVIDER_REJECTED | PROVIDER_INVALID_REQUEST)
                    )
            })
    }

    fn failed_with_nothing_produced(&self) -> bool {
        !self.ok
            && !self.streamed
            && self.retried_usage.is_none()
            && self
                .message
                .usage
                .as_ref()
                .is_none_or(|usage| *usage == crate::types::event::Usage::default())
            && self.message.content.is_empty()
    }
}

fn response_chat_error(response: &Value) -> Option<ChatError> {
    let error = response.get("error")?.as_object()?;
    Some(ChatError {
        code: error
            .get("code")
            .and_then(Value::as_str)
            .map(str::to_string),
        message: error.get("message")?.as_str()?.to_string(),
        detail: error
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_string),
        kind: error
            .get("kind")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok()),
        retryable: error.get("retryable").and_then(Value::as_bool),
        error_details: error
            .get("error_details")
            .cloned()
            .and_then(|value| serde_json::from_value(value).ok()),
    })
}

fn dispatch_chat_error(error: &iii_sdk::errors::Error) -> ChatError {
    match error {
        iii_sdk::errors::Error::Remote { code, message, .. } => {
            // A router that has more to say than `{ code, message }` sends its
            // ErrorShape as one JSON object in the message (the harness's own
            // refusal convention): its `error_details` carry a usage limit.
            let shape = serde_json::from_str::<Value>(message)
                .ok()
                .filter(Value::is_object);
            let field = |name: &str| shape.as_ref().and_then(|shape| shape.get(name)).cloned();
            let kind: Option<ErrorKind> =
                field("kind").and_then(|value| serde_json::from_value(value).ok());
            let error_details: Option<ErrorDetails> =
                field("error_details").and_then(|value| serde_json::from_value(value).ok());
            ChatError {
                code: Some(code.clone()),
                message: field("message")
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_else(|| message.clone()),
                detail: Some(error.to_string()),
                kind,
                retryable: field("retryable").and_then(|value| value.as_bool()),
                error_details,
            }
        }
        _ => ChatError {
            code: None,
            message: "The model request could not be completed.".into(),
            detail: Some(error.to_string()),
            kind: None,
            retryable: None,
            error_details: None,
        },
    }
}

/// The usage of the attempts the router retried, from the `router::chat`
/// response.
fn retried_usage(
    response: &Result<Value, iii_sdk::errors::Error>,
) -> Option<crate::types::event::Usage> {
    let usage = response.as_ref().ok()?.get("retried_usage")?;
    serde_json::from_value(usage.clone()).ok()
}

/// What one stream ended with, from its final message (when it sent one),
/// its terminal error frame's text and the `router::chat` response: whether
/// it failed, the message to keep, and the error. A usage limit's
/// `error_details` survive from whichever of them carried it.
fn settle_outcome(
    final_message: Option<AssistantMessage>,
    terminal_error: Option<String>,
    response: &Result<Value, iii_sdk::errors::Error>,
    provider: &str,
    model: &str,
) -> (bool, AssistantMessage, Option<ChatError>) {
    let terminal_kind = final_message
        .as_ref()
        .and_then(|message| message.error_kind);
    let terminal_details = final_message
        .as_ref()
        .and_then(|message| message.error_details.clone());
    let (ok, response_error) = match response {
        Ok(v) => {
            let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(true);
            (ok, response_chat_error(v))
        }
        Err(e) => (false, Some(dispatch_chat_error(e))),
    };
    let response_error = response_error.map(|error| {
        error.with_terminal_fallback(
            terminal_error.as_deref(),
            terminal_kind,
            terminal_details.as_ref(),
        )
    });

    let mut message = final_message.unwrap_or_else(|| {
        let mut m = empty_assistant(provider, model);
        m.stop_reason = StopReason::Error;
        m.error_message = response_error
            .as_ref()
            .map(|error| error.message.clone())
            .or_else(|| terminal_error.clone())
            .or_else(|| Some("The provider rejected this request.".to_string()));
        // A dispatch/ack rejection (e.g. provider unavailable) is
        // authoritative — retrying in-turn cannot help. Only a
        // frame-less-but-acked stream stays classified transient.
        m.error_kind = Some(if let Some(error) = &response_error {
            error.kind.unwrap_or_else(|| {
                if error.retryable == Some(true) {
                    ErrorKind::Transient
                } else {
                    ErrorKind::Permanent
                }
            })
        } else {
            ErrorKind::Transient
        });
        m.error_details = response_error
            .as_ref()
            .and_then(|error| error.error_details.clone());
        m
    });

    // Error terminal frames can carry raw provider/transport text. Once the
    // held-open chat response arrives, its ErrorShape message is the public
    // copy; retain the terminal text only on ChatError.detail.
    if let Some(error) = &response_error
        && message.stop_reason == StopReason::Error
    {
        message.error_message = Some(error.message.clone());
        message.error_kind = error.kind.or(message.error_kind);
        if error.error_details.is_some() {
            message.error_details = error.error_details.clone();
        }
    }

    // A frame-less-but-acked stream synthesizes an Error message above
    // with no terminal_error/response_error set — derive the outcome
    // error from it so the turn fails instead of completing "ok" around
    // an empty error-stopped message.
    let failed = !ok || message.stop_reason == StopReason::Error;
    let error = failed.then(|| {
        response_error.unwrap_or_else(|| {
            let kind = message.error_kind;
            ChatError {
                code: None,
                message: fallback_chat_message(kind).to_string(),
                detail: terminal_error.or_else(|| message.error_message.clone()),
                kind,
                retryable: retryable(kind, message.error_details.as_ref()),
                error_details: message.error_details.clone(),
            }
        })
    });
    (failed, message, error)
}

/// How reading an answer's stream ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamEnd {
    /// The writer closed it.
    Closed,
    /// A read failed: what was read may not be all of it.
    Failed(String),
    /// The harness stopped reading: a cancel, or no last frame in time.
    Stopped,
}

impl std::fmt::Display for StreamEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("closed by the router"),
            Self::Failed(error) => write!(f, "read failed: {error}"),
            Self::Stopped => f.write_str("the harness stopped reading"),
        }
    }
}

/// Forwards the text frames of an answer's stream to `tx` until it ends, and
/// tells how it ended. Returning drops `tx`, which ends the consumer.
async fn pump_frames(
    mut frames: impl futures_util::Stream<Item = Result<ChannelItem, iii_sdk::errors::Error>> + Unpin,
    tx: mpsc::UnboundedSender<String>,
    cancel: &Notify,
) -> StreamEnd {
    use futures_util::StreamExt;
    loop {
        tokio::select! {
            frame = frames.next() => match frame {
                Some(Ok(ChannelItem::Text(text))) => {
                    if tx.send(text).is_err() {
                        return StreamEnd::Stopped;
                    }
                }
                Some(Ok(ChannelItem::Binary(_))) => {}
                Some(Err(error)) => return StreamEnd::Failed(error.to_string()),
                None => return StreamEnd::Closed,
            },
            _ = cancel.notified() => return StreamEnd::Stopped,
        }
    }
}

fn fallback_chat_message(kind: Option<ErrorKind>) -> &'static str {
    match kind {
        Some(ErrorKind::AuthExpired) => "The provider needs to be configured again.",
        Some(ErrorKind::RateLimited) => {
            "The provider is rate-limiting requests. Try again shortly."
        }
        Some(ErrorKind::ContextOverflow) => "The conversation is too large for the selected model.",
        Some(ErrorKind::Transient) => "The provider was temporarily interrupted. Try again.",
        Some(ErrorKind::Permanent) | None => "The provider rejected this request.",
    }
}

/// Ceiling for `count_tokens`, independent of the generation-sized router
/// timeout. Counting is a tokenizer pass, not a model call, and it runs on the
/// path that finalizes a turn: inheriting a timeout measured in minutes would
/// let one slow counting endpoint hold `turn-completed` open for as long as a
/// whole generation. A count that has not answered by now is not worth the
/// wait — the caller keeps its estimate.
const COUNT_TOKENS_TIMEOUT_MS: u64 = 10_000;

/// Cap on [`RouterClient::model_listed`], a diagnostic lookup on a turn that
/// is already failing: a stalled catalog must not hold the session for a
/// whole generation timeout. Past it the answer is unknown.
const MODEL_LISTED_TIMEOUT_MS: u64 = 5_000;

/// What the catalog says of one model, for a caller that must tell a model
/// it does not list from a lookup that failed ([`RouterClient::model_lookup`]).
#[derive(Debug, Clone)]
pub enum ModelLookup {
    /// The model's row.
    Found(Box<Model>),
    /// A provider-less id several providers serve (`models::get` answers
    /// `null` for it): every row that has it.
    Shared(Vec<Model>),
    /// The router answered: it does not list the model.
    Unlisted,
    /// No answer: the router is absent, timed out, or answered something
    /// unreadable.
    Failed(String),
}

/// The rows of a `router::models::list` page whose id is `id`, as the
/// router's provider-less lookup matches them: one is the model's, several a
/// shared id, none an unlisted one.
fn rows_serving(models: &[Value], id: &str) -> ModelLookup {
    let matching: Vec<&Value> = models
        .iter()
        .filter(|m| m.get("id").and_then(Value::as_str) == Some(id))
        .collect();
    if matching.is_empty() {
        return ModelLookup::Unlisted;
    }
    let mut rows: Vec<Model> = matching
        .into_iter()
        .filter_map(|m| serde_json::from_value(m.clone()).ok())
        .collect();
    match rows.len() {
        0 => ModelLookup::Failed(format!("unreadable catalog rows for {id}")),
        1 => ModelLookup::Found(Box::new(rows.remove(0))),
        _ => ModelLookup::Shared(rows),
    }
}

/// Takes out the models of providers that a `router::provider::list` answer
/// says are not available, or lack the key they need. One it doesn't name
/// stays, and so does one that signs in by itself.
fn drop_unavailable(models: &mut Vec<Value>, providers: &Value) {
    let unavailable: Vec<&str> = providers
        .get("providers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| {
            let is_not = |field: &str| p.get(field).and_then(Value::as_bool) == Some(false);
            let takes_a_key = p.get("credential_env_var").is_some_and(|v| !v.is_null());
            is_not("available") || (is_not("configured") && takes_a_key)
        })
        .filter_map(|p| p.get("id").and_then(Value::as_str))
        .collect();
    models.retain(|model| {
        model
            .get("provider")
            .and_then(Value::as_str)
            .is_none_or(|provider| !unavailable.contains(&provider))
    });
}

/// Whether a `router::models::list` page holds `id`, bare or as
/// `provider/model`.
fn catalog_lists(models: &[Value], id: &str) -> bool {
    models.iter().any(|m| {
        let model = m.get("id").and_then(Value::as_str);
        let owner = m.get("provider").and_then(Value::as_str);
        model == Some(id)
            || owner
                .zip(model)
                .is_some_and(|(p, m)| id == format!("{p}/{m}"))
    })
}

#[derive(Clone)]
pub struct RouterClient {
    iii: Arc<IIIClient>,
    capture_mode: generation_capture::CaptureMode,
    timeout_ms: u64,
    coalesce_ms: u64,
}

impl RouterClient {
    pub fn new(iii: Arc<IIIClient>, timeout_ms: u64, coalesce_ms: u64) -> Self {
        Self {
            iii,
            capture_mode: generation_capture::capture_mode(),
            timeout_ms,
            coalesce_ms,
        }
    }

    /// Stream one assistant turn, forwarding coalesced partials to `sink`.
    ///
    /// `abort_rx` is the harness-local cancel backstop: `router::abort` is the
    /// happy path (the router closes the stream → EOF), but it's a no-op when
    /// it races ahead of the router's stream registration or after a router
    /// restart — then only this local signal cuts the await (which otherwise
    /// blocks up to `router_timeout_ms`).
    pub async fn chat(
        &self,
        params: ChatParams,
        sink: &dyn StreamSink,
        abort_rx: watch::Receiver<bool>,
    ) -> Result<ChatOutcome, HarnessError> {
        // The capture witness exists only in capture mode.
        let mut generation =
            (self.capture_mode == generation_capture::CaptureMode::SyntheticIsolation).then(|| {
                generation_capture::GenerationEvent::new(
                    &params.session_id,
                    &params.turn_id,
                    params.step,
                )
            });
        let result = self
            .chat_dispatch(params, sink, abort_rx, generation.as_mut())
            .await;
        if let Some(generation) = generation.as_mut().filter(|g| g.phase == "request") {
            let phase = match &result {
                Ok(outcome) if outcome.stop_reason == Some(StopReason::Aborted) => "cancelled",
                Ok(outcome) if outcome.ok => "success",
                _ => "error",
            };
            generation.finish(&self.iii, phase).await;
        }
        result
    }

    async fn chat_dispatch(
        &self,
        params: ChatParams,
        sink: &dyn StreamSink,
        mut abort_rx: watch::Receiver<bool>,
        mut generation: Option<&mut generation_capture::GenerationEvent>,
    ) -> Result<ChatOutcome, HarnessError> {
        let Pipe { input, output } = self
            .iii
            .pipe()
            .await
            .map_err(|e| HarnessError::Dependency(format!("create_channel: {e}")))?;
        // The router writes to the pipe's write end; the payload carries its
        // ref (a pipe end serializes to it).
        let writer_ref = serde_json::to_value(&output)
            .map_err(|e| HarnessError::Dependency(format!("create_channel: {e}")))?;

        // A pump task forwards the read end's text frames into an async mpsc;
        // the end of the stream drops the sender and ends our consume loop.
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let cancel = Arc::new(Notify::new());
        let cancel_pump = cancel.clone();
        let pump = tokio::spawn(async move {
            let end = pump_frames(input.frames(), tx, &cancel_pump).await;
            if end == StreamEnd::Stopped {
                input.cancel().await;
            }
            end
        });
        let channel_id = writer_ref["channel_id"].as_str().map(str::to_string);

        let request_id = params.request_id.clone();
        // Last line of defense: the model never receives a raw `file`
        // attachment reference, only its `<attachment>` block (assembly
        // already rewrote the transcript; hook appends and future callers
        // are covered here).
        let mut messages = params.messages;
        strip_file_blocks(&mut messages, Some(&params.session_id));
        let mut payload = json!({
            "writer_ref": writer_ref,
            "request_id": params.request_id,
            "session_id": params.session_id,
            "model": params.model,
            "messages": messages,
            "tools": params.tools,
        });
        if let Some(p) = &params.provider {
            payload["provider"] = json!(p);
        }
        if let Some(sp) = &params.system_prompt {
            payload["system_prompt"] = json!(sp);
        }
        if let Some(sections) = &params.system_sections {
            payload["system_sections"] = sections.clone();
        }
        if let Some(intent) = &params.cache_intent {
            payload["cache_intent"] = intent.clone();
        }
        if let Some(rf) = &params.response_format {
            payload["response_format"] = rf.clone();
        }
        if let Some(max_output_tokens) = params.max_output_tokens {
            payload["max_output_tokens"] = json!(max_output_tokens);
        }
        if let Some(tl) = &params.thinking_level {
            payload["thinking_level"] = serde_json::to_value(tl).unwrap_or(Value::Null);
        }
        if let Some(options) = &params.provider_options {
            payload["provider_options"] = options.clone();
        }

        if let Some(generation) = generation.as_deref_mut() {
            generation.phase = "request".into();
            if self.iii.is_observed(generation_capture::REQUEST)
                && self.iii.is_observed(generation_capture::RESPONSE)
            {
                generation.capture(&payload);
                generation.bind_sources(&payload, &params.source_hints);
                generation
                    .emit(&self.iii, generation_capture::REQUEST)
                    .await;
            } else {
                generation.complete = false;
            }
        }
        let generation_id = generation.map(|g| g.generation_id.clone());

        // Run the held-open call concurrently with frame consumption.
        //
        // Carry the caller's OTel context into the spawned task so the SDK
        // injects the turn's traceparent and `router::chat` nests under
        // `harness::turn` instead of rooting a detached trace. `with_context`
        // (not `cx.attach()`) because the `ContextGuard` is `!Send` and can't
        // be held across the `.await` inside `tokio::spawn` — the same idiom
        // the SDK uses to attach a handler's context.
        let iii = self.iii.clone();
        let timeout_ms = self.timeout_ms;
        let parent_cx = iii_helpers::observability::opentelemetry::Context::current();
        let mut chat_call = tokio::spawn(
            async move {
                iii.call(CallRequest {
                    function_id: "router::chat".into(),
                    payload,
                    action: None,
                    timeout_ms: Some(timeout_ms),
                })
                .await
            }
            .with_context(parent_cx),
        );

        let coalesce = Duration::from_millis(self.coalesce_ms);
        let mut last_emit = Instant::now()
            .checked_sub(coalesce)
            .unwrap_or_else(Instant::now);
        let mut final_message: Option<AssistantMessage> = None;
        let mut terminal_error: Option<String> = None;
        let mut streamed = false;
        let mut frames_read = 0_u64;
        // Incremental tool-call arguments per call id. Block snapshots keep a
        // replay-safe placeholder until FunctioncallEnd; llm-router adds a
        // bounded identity preview so even an open `function`/`description`
        // string can be persisted into the coalesced assistant entry.
        let mut args_acc: std::collections::HashMap<String, StreamingArguments> =
            std::collections::HashMap::new();
        // Cumulative message across slim delta frames (boundary snapshot +
        // open-block deltas); fat frames just refresh the snapshot.
        let mut tracker = PartialTracker::default();

        // Consume frames until reader EOF — but ALSO watch the held-open
        // call: when it resolves, the router is done (ack) or the dispatch
        // failed before a writer ever attached (e.g. provider unavailable).
        // In the failure case the channel never EOFs, so waiting on frames
        // alone would hang this turn forever with the session stuck "working".
        // After the call resolves, drain already-buffered frames briefly,
        // then fall through to the outcome handling below.
        let mut response: Option<Result<Value, iii_sdk::errors::Error>> = None;
        let mut drain_deadline = Instant::now();
        // Resolves when harness::stop fires the turn's local cancel; a dropped
        // sender (registry cleared — no stop can arrive) parks forever instead
        // of busy-looping the select.
        let abort_fired = async move {
            if abort_rx.wait_for(|a| *a).await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        tokio::pin!(abort_fired);
        loop {
            let frame = if response.is_some() {
                match tokio::time::timeout(Duration::from_millis(750), rx.recv()).await {
                    Ok(f) => f,
                    // A lull after the ack means "no writer is coming" only
                    // for failed dispatches. A successful response is always
                    // followed by a terminal frame, so keep draining for it —
                    // treating the lull as EOF would synthesize a no-terminal
                    // error over an ok stream (the forwarder can lag the ack).
                    // ponytail: 10s cap; a writer lagging past it is a wedge.
                    Err(_) => {
                        let ok_ack = matches!(&response, Some(Ok(v))
                            if v.get("ok").and_then(Value::as_bool).unwrap_or(true));
                        if ok_ack && final_message.is_none() && Instant::now() < drain_deadline {
                            continue;
                        }
                        None
                    }
                }
            } else {
                tokio::select! {
                    f = rx.recv() => f,
                    // Local cancel backstop: cut the await now, return the
                    // partial as Aborted. No arm in the post-ack drain branch
                    // above — that path is bounded (≤10s) already.
                    _ = &mut abort_fired => {
                        // notify_one, not notify_waiters: it stores a permit
                        // when the pump task hasn't polled its notified() yet
                        // (a pre-fired cancel can get here before the spawned
                        // pump first runs), so the wakeup can't be lost and
                        // pump.await can't hang on next_binary().
                        cancel.notify_one();
                        let _ = pump.await;
                        // Kill the held-open router::chat task; the router's
                        // own teardown was already requested via router::abort.
                        chat_call.abort();
                        // Re-request the router abort: stop.rs's router::abort
                        // can race ahead of the router's stream registration
                        // and no-op — by now the stream is certainly
                        // registered, so this lands and the provider stops
                        // generating instead of streaming into the closed
                        // channel until its own terminal. Detached: an abort
                        // against a hung router must not block the stop path.
                        let client = self.clone();
                        let rid = request_id.clone();
                        tokio::spawn(async move {
                            client.abort(&rid).await;
                        });
                        // Prefer a terminal frame's complete message over the
                        // tracker's partial: a stop landing between a Done
                        // frame and EOF must not replace the full assistant
                        // entry with the stale pre-Done partial.
                        let mut message = final_message
                            .or_else(|| tracker.current())
                            .unwrap_or_else(|| {
                                empty_assistant(
                                    params.provider.as_deref().unwrap_or(""),
                                    &params.model,
                                )
                            });
                        message.stop_reason = StopReason::Aborted;
                        return Ok(ChatOutcome {
                            generation_id,
                            ok: false,
                            stop_reason: Some(StopReason::Aborted),
                            message,
                            error: None,
                            streamed,
                            retried_usage: None,
                        });
                    }
                    r = &mut chat_call => {
                        response = Some(r.map_err(|e| {
                            HarnessError::Internal(format!("router::chat task: {e}"))
                        })?);
                        drain_deadline = Instant::now() + Duration::from_secs(10);
                        continue;
                    }
                }
            };
            let Some(frame) = frame else { break };
            frames_read += 1;
            let Ok(event) = serde_json::from_str::<AssistantMessageEvent>(&frame) else {
                continue;
            };
            match event {
                AssistantMessageEvent::Done { message } => {
                    sink.on_update(&message).await;
                    final_message = Some(message);
                }
                AssistantMessageEvent::Error { error } => {
                    terminal_error = error
                        .error_message
                        .clone()
                        .or_else(|| Some("stream error".to_string()));
                    final_message = Some(error);
                }
                AssistantMessageEvent::Stop {
                    error_message: Some(msg),
                    ..
                } => {
                    terminal_error.get_or_insert(msg);
                }
                other => {
                    streamed = true;
                    if let AssistantMessageEvent::FunctioncallDelta {
                        partial,
                        delta,
                        id,
                        arguments_preview,
                    } = &other
                    {
                        // Pre-id producers: guess from the frame's own fat
                        // partial or, on slim frames, from the last boundary
                        // snapshot (FunctioncallStart carries the call block).
                        let id = if id.is_empty() {
                            partial
                                .as_ref()
                                .or(tracker.base.as_ref())
                                .and_then(open_call_id)
                                .map(str::to_string)
                        } else {
                            Some(id.clone())
                        };
                        if let Some(id) = id {
                            args_acc
                                .entry(id)
                                .or_default()
                                .push(delta, arguments_preview.as_ref());
                        }
                    }
                    tracker.apply(&other);
                    if other.is_content()
                        && last_emit.elapsed() >= coalesce
                        && let Some(cum) = tracker.current()
                    {
                        match enrich_streaming_args(&cum, &args_acc) {
                            Some(enriched) => sink.on_update(&enriched).await,
                            None => sink.on_update(&cum).await,
                        }
                        last_emit = Instant::now();
                    }
                }
            }
        }

        // Stream drained; stop the pump and collect the call ack.
        // notify_one: latched — safe even if the pump task hasn't polled yet.
        cancel.notify_one();
        let stream_end = pump
            .await
            .unwrap_or_else(|e| StreamEnd::Failed(format!("the reading task ended: {e}")));
        let response = match response {
            Some(r) => r,
            None => chat_call
                .await
                .map_err(|e| HarnessError::Internal(format!("router::chat task: {e}")))?,
        };
        // Every relayed answer has a last frame, a stopped one too: without it, it got
        // lost on the way here.
        let router_ok = response
            .as_ref()
            .is_ok_and(|v| v.get("ok").and_then(Value::as_bool).unwrap_or(true));
        if final_message.is_none() && (router_ok || matches!(stream_end, StreamEnd::Failed(_))) {
            tracing::warn!(
                request_id,
                session_id = %params.session_id,
                turn_id = %params.turn_id,
                step = params.step,
                channel_id = channel_id.as_deref(),
                router_ok,
                %stream_end,
                frames_read,
                "an answer's stream ended before its last frame"
            );
        }

        let (failed, message, error) = settle_outcome(
            final_message,
            terminal_error,
            &response,
            params.provider.as_deref().unwrap_or(""),
            &params.model,
        );
        Ok(ChatOutcome {
            generation_id,
            ok: !failed,
            stop_reason: Some(message.stop_reason),
            message,
            error,
            streamed,
            retried_usage: retried_usage(&response),
        })
    }

    /// Abort an in-flight stream by `request_id` (best-effort).
    pub async fn abort(&self, request_id: &str) -> bool {
        let res = self
            .iii
            .call(CallRequest {
                function_id: "router::abort".into(),
                payload: json!({ "request_id": request_id }),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await;
        match res {
            Ok(v) => v.get("aborted").and_then(Value::as_bool).unwrap_or(false),
            Err(e) => {
                tracing::warn!(request_id, error = %e, "router::abort failed");
                false
            }
        }
    }

    /// Exact token count for a request shape via the resolved provider's
    /// tokenizer (`None` when the router is absent, the provider has no
    /// counter, or the call fails — the caller falls back to its estimate).
    /// Returns `(tokens, estimator)`. Counting never runs the model and
    /// never enters the session context.
    pub async fn count_tokens(
        &self,
        model: &str,
        provider: Option<&str>,
        system_prompt: Option<&str>,
        tools: Option<&[AgentFunction]>,
        messages: &[Value],
    ) -> Option<(u64, String)> {
        let mut payload = json!({ "model": model, "messages": messages });
        if let Some(p) = provider {
            payload["provider"] = json!(p);
        }
        if let Some(sp) = system_prompt {
            payload["system_prompt"] = json!(sp);
        }
        if let Some(t) = tools {
            payload["tools"] = serde_json::to_value(t).ok()?;
        }
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "router::count_tokens".into(),
                payload,
                action: None,
                timeout_ms: Some(self.timeout_ms.min(COUNT_TOKENS_TIMEOUT_MS)),
            })
            .await
            .ok()?;
        let tokens = resp.get("tokens").and_then(Value::as_u64)?;
        let estimator = resp
            .get("estimator")
            .and_then(Value::as_str)
            .unwrap_or("provider")
            .to_string();
        Some((tokens, estimator))
    }

    /// Look up one model's capabilities (`None` when unregistered or router
    /// absent — the caller degrades).
    pub async fn models_get(&self, provider: Option<&str>, id: &str) -> Option<Model> {
        let mut payload = json!({ "id": id });
        if let Some(p) = provider {
            payload["provider"] = json!(p);
        }
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "router::models::get".into(),
                payload,
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .ok()?;
        if resp.is_null() {
            return None;
        }
        let model = resp.get("model").cloned().unwrap_or(Value::Null);
        if model.is_null() {
            return None;
        }
        serde_json::from_value::<Model>(model).ok()
    }

    /// Whether the router catalog lists this model: `Some(false)` only when
    /// the router answered that it is not registered, `None` when the lookup
    /// itself failed and the answer is unknown.
    pub async fn model_listed(&self, provider: Option<&str>, id: &str) -> Option<bool> {
        let mut payload = json!({ "id": id });
        if let Some(p) = provider {
            payload["provider"] = json!(p);
        }
        let resp = self.catalog_call("router::models::get", payload).await?;
        if resp.get("model").is_some_and(|m| !m.is_null()) {
            return Some(true);
        }
        if provider.is_some() {
            return Some(false);
        }
        // Without a provider, `models::get` is also `null` for an id two
        // providers serve: only the whole catalog says the id is absent.
        let resp = self
            .catalog_call("router::models::list", json!({ "modality": "any" }))
            .await?;
        Some(catalog_lists(resp.get("models")?.as_array()?, id))
    }

    /// [`Self::models_get`] for a caller that must tell a model the catalog
    /// does not list from a lookup that failed, and wants every row of a
    /// provider-less id several providers serve. Capped like
    /// [`Self::model_listed`]: it runs before a send's first turn.
    pub async fn model_lookup(&self, provider: Option<&str>, id: &str) -> ModelLookup {
        let mut payload = json!({ "id": id });
        if let Some(p) = provider {
            payload["provider"] = json!(p);
        }
        let resp = match self.catalog_request("router::models::get", payload).await {
            Ok(resp) => resp,
            Err(error) => return ModelLookup::Failed(error),
        };
        if let Some(model) = resp.get("model").filter(|m| !m.is_null()) {
            return match serde_json::from_value::<Model>(model.clone()) {
                Ok(model) => ModelLookup::Found(Box::new(model)),
                Err(error) => ModelLookup::Failed(format!("unreadable catalog row: {error}")),
            };
        }
        if provider.is_some() {
            return ModelLookup::Unlisted;
        }
        let resp = match self
            .catalog_request("router::models::list", json!({ "modality": "any" }))
            .await
        {
            Ok(resp) => resp,
            Err(error) => return ModelLookup::Failed(error),
        };
        match resp.get("models").and_then(Value::as_array) {
            Some(models) => rows_serving(models, id),
            None => ModelLookup::Failed("router::models::list answered no models".into()),
        }
    }

    /// The chat models of every provider that isn't known to be unavailable,
    /// as `router::models::list` rows.
    pub async fn offered_models(&self) -> Result<Vec<Value>, String> {
        let (models, providers) = tokio::join!(
            self.catalog_request("router::models::list", json!({})),
            // Says only what to leave out: the models don't wait for a slow one.
            tokio::time::timeout(
                Duration::from_secs(1),
                self.catalog_request("router::provider::list", json!({})),
            ),
        );
        let mut models = match models?.get_mut("models").map(Value::take) {
            Some(Value::Array(models)) => models,
            _ => return Err("router::models::list answered no models".into()),
        };
        let providers = providers.ok().and_then(Result::ok).unwrap_or_default();
        drop_unavailable(&mut models, &providers);
        Ok(models)
    }

    /// One `router::models::get` row, by `provider::model` or a bare id that
    /// one provider serves; `None` when the router has no such model.
    pub async fn model_row(&self, id: &str) -> Result<Option<Value>, String> {
        let mut found = self
            .catalog_request("router::models::get", json!({ "id": id }))
            .await?;
        Ok(found
            .get_mut("model")
            .map(Value::take)
            .filter(|model| !model.is_null()))
    }

    async fn catalog_call(&self, function_id: &str, payload: Value) -> Option<Value> {
        self.catalog_request(function_id, payload).await.ok()
    }

    async fn catalog_request(&self, function_id: &str, payload: Value) -> Result<Value, String> {
        self.iii
            .call(CallRequest {
                function_id: function_id.into(),
                payload,
                action: None,
                timeout_ms: Some(self.timeout_ms.min(MODEL_LISTED_TIMEOUT_MS)),
            })
            .await
            .map_err(|error| format!("{function_id}: {error}"))
    }

    /// One provider's declared starting point (`None` when the router is
    /// absent, the provider is unregistered, or it declares none — the
    /// caller keeps its old behaviour).
    pub async fn provider_defaults(&self, provider: &str) -> Option<ProviderDefaults> {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "router::provider::list".into(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .ok()?;
        let entry = resp
            .get("providers")?
            .as_array()?
            .iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(provider))?;
        serde_json::from_value::<ProviderDefaults>(entry.clone()).ok()
    }

    /// Whether `model` supports a capability (false when the router is absent
    /// or the model is unknown — the caller falls back).
    pub async fn models_supports(&self, provider: &str, id: &str, capability: &str) -> bool {
        let resp = self
            .iii
            .call(CallRequest {
                function_id: "router::models::supports".into(),
                payload: json!({ "provider": provider, "id": id, "capability": capability }),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await;
        match resp {
            Ok(v) => v.get("supported").and_then(Value::as_bool).unwrap_or(false),
            Err(_) => false,
        }
    }
}

/// A no-op sink used when a turn does not stream into a session entry.
pub struct NullSink;

#[async_trait]
impl StreamSink for NullSink {
    async fn on_update(&self, _message: &AssistantMessage) {}
}

/// A sink backed by a closure-free shared latest-partial holder (used in
/// tests).
pub struct CapturingSink {
    pub updates: Arc<Mutex<Vec<AssistantMessage>>>,
    pub closed: Arc<AtomicBool>,
}

impl Default for CapturingSink {
    fn default() -> Self {
        Self {
            updates: Arc::new(Mutex::new(Vec::new())),
            closed: Arc::new(AtomicBool::new(false)),
        }
    }
}

#[async_trait]
impl StreamSink for CapturingSink {
    async fn on_update(&self, message: &AssistantMessage) {
        if !self.closed.load(Ordering::SeqCst) {
            self.updates
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(message.clone());
        }
    }
}

/// Cumulative-message view over the streamed frames: the last
/// block-boundary snapshot plus the locally accumulated deltas of the open
/// text/thinking block. Slim delta frames carry no `partial`, so this
/// tracker is the only live view of the message between block boundaries;
/// legacy fat deltas (partial present) simply replace the snapshot, which
/// preserves the old behavior byte for byte. In-flight function-call
/// arguments intentionally stay in `args_acc` (`enrich_streaming_args`).
#[derive(Default)]
struct PartialTracker {
    base: Option<AssistantMessage>,
    open: Option<OpenBlock>,
}

enum OpenBlock {
    Text { seed: String, acc: String },
    Thinking { seed: String, acc: String },
}

impl PartialTracker {
    fn apply(&mut self, event: &AssistantMessageEvent) {
        use crate::types::content::ContentBlock;
        match event {
            // Block boundaries carry authoritative snapshots (thinking
            // signatures and finalized call args exist only here).
            AssistantMessageEvent::Start { partial }
            | AssistantMessageEvent::TextEnd { partial }
            | AssistantMessageEvent::ThinkingEnd { partial }
            | AssistantMessageEvent::FunctioncallStart { partial }
            | AssistantMessageEvent::FunctioncallEnd { partial } => {
                self.base = Some(partial.clone());
                self.open = None;
            }
            // Producers may or may not include the just-opened (empty)
            // block in the Start snapshot — pop a trailing match into the
            // seed so the merge never duplicates it.
            AssistantMessageEvent::TextStart { partial } => {
                let mut base = partial.clone();
                let seed = match base.content.last() {
                    Some(ContentBlock::Text { text }) => {
                        let text = text.clone();
                        base.content.pop();
                        text
                    }
                    _ => String::new(),
                };
                self.base = Some(base);
                self.open = Some(OpenBlock::Text {
                    seed,
                    acc: String::new(),
                });
            }
            AssistantMessageEvent::ThinkingStart { partial } => {
                let mut base = partial.clone();
                let seed = match base.content.last() {
                    Some(ContentBlock::Thinking { text, .. }) => {
                        let text = text.clone();
                        base.content.pop();
                        text
                    }
                    _ => String::new(),
                };
                self.base = Some(base);
                self.open = Some(OpenBlock::Thinking {
                    seed,
                    acc: String::new(),
                });
            }
            AssistantMessageEvent::TextDelta { partial, delta } => match partial {
                Some(p) => {
                    self.base = Some(p.clone());
                    self.open = None;
                }
                None => match &mut self.open {
                    Some(OpenBlock::Text { acc, .. }) => acc.push_str(delta),
                    // Defensive: producer skipped TextStart.
                    _ => {
                        self.open = Some(OpenBlock::Text {
                            seed: String::new(),
                            acc: delta.clone(),
                        })
                    }
                },
            },
            AssistantMessageEvent::ThinkingDelta { partial, delta } => match partial {
                Some(p) => {
                    self.base = Some(p.clone());
                    self.open = None;
                }
                None => match &mut self.open {
                    Some(OpenBlock::Thinking { acc, .. }) => acc.push_str(delta),
                    _ => {
                        self.open = Some(OpenBlock::Thinking {
                            seed: String::new(),
                            acc: delta.clone(),
                        })
                    }
                },
            },
            // Raw args accumulate in args_acc; the call block itself is
            // already in the FunctioncallStart snapshot. A fat frame
            // still refreshes the snapshot (legacy behavior).
            AssistantMessageEvent::FunctioncallDelta {
                partial: Some(p), ..
            } => {
                self.base = Some(p.clone());
                self.open = None;
            }
            AssistantMessageEvent::FunctioncallDelta { partial: None, .. } => {}
            _ => {}
        }
    }

    /// The cumulative message: snapshot + the open block's accumulated text.
    fn current(&self) -> Option<AssistantMessage> {
        use crate::types::content::ContentBlock;
        let mut out = self.base.clone()?;
        match &self.open {
            Some(OpenBlock::Text { seed, acc }) if !(seed.is_empty() && acc.is_empty()) => {
                out.content.push(ContentBlock::Text {
                    text: format!("{seed}{acc}"),
                });
            }
            Some(OpenBlock::Thinking { seed, acc }) if !(seed.is_empty() && acc.is_empty()) => {
                out.content.push(ContentBlock::Thinking {
                    text: format!("{seed}{acc}"),
                    signature: None,
                });
            }
            _ => {}
        }
        Some(out)
    }
}

/// Fallback attribution for id-less delta frames (pre-id producers): blocks
/// stream in order, so guess the last function_call block of the partial.
fn open_call_id(partial: &AssistantMessage) -> Option<&str> {
    partial.content.iter().rev().find_map(|b| match b {
        crate::types::content::ContentBlock::FunctionCall { id, .. } => Some(id.as_str()),
        _ => None,
    })
}

#[derive(Debug, Default)]
struct StreamingArguments {
    raw: String,
    preview: Option<FunctionCallArgumentsPreview>,
}

impl StreamingArguments {
    fn push(&mut self, delta: &str, preview: Option<&FunctionCallArgumentsPreview>) {
        self.raw.push_str(delta);
        if let Some(preview) = preview {
            self.preview = Some(preview.clone());
        }
    }
}

/// Inject the router-produced in-flight identity into a coalesced partial.
/// `_streaming` keeps a bounded raw tail for diagnostics and the request-pane
/// live marker; `_partial` prevents a truncated snapshot from ever looking
/// executable.
fn enrich_streaming_args(
    partial: &AssistantMessage,
    acc: &std::collections::HashMap<String, StreamingArguments>,
) -> Option<AssistantMessage> {
    use crate::types::content::ContentBlock;
    if acc.is_empty() {
        return None;
    }
    let mut out: Option<AssistantMessage> = None;
    for (i, block) in partial.content.iter().enumerate() {
        let ContentBlock::FunctionCall { id, arguments, .. } = block else {
            continue;
        };
        let Some(args) = acc.get(id) else { continue };
        if args.raw.is_empty() {
            continue;
        }
        // A closing root brace makes a strict parse worth attempting. During
        // the normal incomplete case, use the router's bounded identity
        // preview without reparsing the cumulative document in the harness.
        let complete_map = args
            .raw
            .trim_end()
            .ends_with('}')
            .then(|| serde_json::from_str::<Value>(&args.raw).ok())
            .flatten()
            .and_then(|value| value.as_object().cloned());
        let complete = complete_map.is_some();
        let mut map = complete_map.unwrap_or_else(|| match arguments {
            Value::Object(map) => map.clone(),
            _ => serde_json::Map::new(),
        });
        if !complete {
            if let Some(preview) = &args.preview {
                if let Some(function) = &preview.function {
                    map.insert("function".into(), Value::String(function.clone()));
                }
                if let Some(description) = &preview.description {
                    map.insert("description".into(), Value::String(description.clone()));
                }
            }
            map.insert("_partial".into(), Value::Bool(true));
            map.insert(
                "_streaming".into(),
                Value::String(utf8_tail(&args.raw, 1500).to_string()),
            );
        }
        let msg = out.get_or_insert_with(|| partial.clone());
        if let ContentBlock::FunctionCall { arguments, .. } = &mut msg.content[i] {
            *arguments = Value::Object(map);
        }
    }
    out
}

fn utf8_tail(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

#[cfg(test)]
mod attachment_strip_tests {
    use super::*;
    use crate::types::content::{ContentBlock, attachment_text};
    use crate::types::message::{AgentMessage, UserMessage, UserRoleTag};
    use serde_json::json;

    fn file_block() -> ContentBlock {
        ContentBlock::File {
            attachment_id: "a_3f2e".into(),
            name: "report.pdf".into(),
            mime: "application/pdf".into(),
            size: 12345,
        }
    }

    fn report_text() -> String {
        attachment_text(
            "a_3f2e",
            "report.pdf",
            "application/pdf",
            12345,
            Some("s_1"),
            false,
        )
    }

    fn user_with_attachment() -> AgentMessage {
        AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content: vec![
                ContentBlock::text("please read the attached report"),
                file_block(),
                ContentBlock::File {
                    attachment_id: "a_9c1d".into(),
                    name: "photo.png".into(),
                    mime: "image/png".into(),
                    size: 8,
                },
                ContentBlock::Image {
                    mime: "image/png".into(),
                    data: "iVBORw0KGgo=".into(),
                    attachment_id: Some("a_9c1d".into()),
                },
                ContentBlock::FunctionResult {
                    function_call_id: "c1".into(),
                    content: vec![file_block()],
                    is_error: None,
                },
            ],
            timestamp: 1,
        })
    }

    #[test]
    fn router_bound_copy_turns_file_blocks_into_attachment_text_in_place() {
        let persisted = user_with_attachment();
        let mut messages = vec![serde_json::to_value(&persisted).unwrap()];

        strip_file_blocks(&mut messages, Some("s_1"));

        let sent = messages[0]["content"].as_array().unwrap();
        assert_eq!(sent.len(), 5);
        assert_eq!(
            sent[0],
            json!({ "type": "text", "text": "please read the attached report" })
        );
        assert_eq!(sent[1], json!({ "type": "text", "text": report_text() }));
        // The photo's file block knows its picture is in the message.
        assert_eq!(
            sent[2],
            json!({ "type": "text", "text": attachment_text("a_9c1d", "photo.png", "image/png", 8, Some("s_1"), true) })
        );
        assert!(
            sent[2]["text"]
                .as_str()
                .unwrap()
                .contains("The picture is in this message")
        );
        // The inline bytes travel; the link to the stored original does not.
        assert_eq!(
            sent[3],
            json!({ "type": "image", "mime": "image/png", "data": "iVBORw0KGgo=" })
        );
        assert_eq!(
            sent[4]["content"],
            json!([{ "type": "text", "text": report_text() }])
        );
        assert!(sent.iter().all(|b| b["type"] != "file"));
        // The rewritten copy still parses as a harness message.
        let parsed: AgentMessage = serde_json::from_value(messages[0].clone()).unwrap();
        let AgentMessage::User(user) = parsed else {
            panic!("expected a user message");
        };
        assert!(!ContentBlock::contains_attachment_refs(&user.content));

        // The original (what session-manager persists) is intact.
        let AgentMessage::User(original) = &persisted else {
            panic!("expected a user message");
        };
        assert_eq!(original.content.len(), 5);
        assert_eq!(original.content[1], file_block());
        assert!(matches!(
            &original.content[3],
            ContentBlock::Image { attachment_id: Some(id), .. } if id == "a_9c1d"
        ));
    }

    #[test]
    fn linked_image_without_file_blocks_still_loses_its_link_on_the_wire() {
        let mut messages = vec![json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "what is this?" },
                { "type": "image", "mime": "image/png", "data": "AAAA", "attachment_id": "a_1" }
            ],
            "timestamp": 1
        })];
        strip_file_blocks(&mut messages, Some("s_1"));
        assert_eq!(
            messages[0]["content"],
            json!([
                { "type": "text", "text": "what is this?" },
                { "type": "image", "mime": "image/png", "data": "AAAA" }
            ])
        );
    }

    #[test]
    fn an_all_file_message_becomes_its_attachment_blocks() {
        let mut messages = vec![json!({
            "role": "user",
            "content": [serde_json::to_value(file_block()).unwrap()],
            "timestamp": 1
        })];
        strip_file_blocks(&mut messages, Some("s_1"));
        assert_eq!(
            messages[0]["content"],
            json!([{ "type": "text", "text": report_text() }])
        );
        // Without a session the call names the id alone.
        let mut messages = vec![json!({
            "role": "user",
            "content": [serde_json::to_value(file_block()).unwrap()],
            "timestamp": 1
        })];
        strip_file_blocks(&mut messages, None);
        assert!(
            messages[0]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(r#"session::read-attachment {"attachment_id":"a_3f2e"}"#)
        );
    }

    #[test]
    fn nested_function_result_content_is_rewritten_and_other_messages_untouched() {
        let assistant = json!({
            "role": "assistant",
            "content": [],
            "stop_reason": "end",
            "model": "m",
            "provider": "p",
            "timestamp": 2
        });
        let mut messages = vec![
            assistant.clone(),
            json!({
                "role": "user",
                "content": [{
                    "type": "function_result",
                    "function_call_id": "c1",
                    "content": [
                        serde_json::to_value(file_block()).unwrap(),
                        { "type": "text", "text": "ok" }
                    ]
                }],
                "timestamp": 3
            }),
        ];
        strip_file_blocks(&mut messages, Some("s_1"));
        // An already-empty assistant placeholder stays empty (no fake text).
        assert_eq!(messages[0], assistant);
        assert_eq!(
            messages[1]["content"][0]["content"],
            json!([{ "type": "text", "text": report_text() }, { "type": "text", "text": "ok" }])
        );
    }

    #[test]
    fn typed_strip_on_agent_message_matches_the_wire_strip() {
        let mut typed = user_with_attachment();
        typed.strip_file_blocks(Some("s_1"), &Default::default());
        let mut wire = vec![serde_json::to_value(user_with_attachment()).unwrap()];
        strip_file_blocks(&mut wire, Some("s_1"));
        assert_eq!(serde_json::to_value(&typed).unwrap(), wire[0]);
        // Rewriting twice changes nothing (the router re-runs it on what
        // assembly already rewrote).
        let mut again = wire.clone();
        strip_file_blocks(&mut again, Some("s_1"));
        assert_eq!(again, wire);
    }

    #[test]
    fn the_router_names_the_files_in_the_words_as_the_window_does() {
        let content = json!([
            { "type": "text", "text": "@attachment(id=\"a_9c1d\") as in @attachment(id=\"a_3f2e\") or @attachment(id=\"a_0\")" },
            { "type": "file", "attachment_id": "a_9c1d", "name": "my photo.png", "mime": "image/png", "size": 8 },
            serde_json::to_value(file_block()).unwrap(),
            { "type": "image", "mime": "image/png", "data": "AAAA" },
            { "type": "image", "mime": "image/png", "data": "BBBB", "attachment_id": "a_9c1d" }
        ]);
        let message = json!({ "role": "user", "content": content, "timestamp": 1 });
        let mut wire = vec![message.clone()];
        strip_file_blocks(&mut wire, Some("s_1"));
        let sent = &wire[0]["content"];
        assert_eq!(
            sent[0]["text"],
            "\"my photo.png\" as in report.pdf or @attachment(id=\"a_0\")"
        );
        assert!(
            sent[3]["text"]
                .as_str()
                .unwrap()
                .contains("name=\"my photo.png\"")
        );
        assert_eq!(sent[4]["data"], "BBBB");
        let mut typed: AgentMessage = serde_json::from_value(message).unwrap();
        typed.strip_file_blocks(Some("s_1"), &Default::default());
        assert_eq!(serde_json::to_value(&typed).unwrap(), wire[0]);
        let mut again = wire.clone();
        strip_file_blocks(&mut again, Some("s_1"));
        assert_eq!(again, wire);
        // Only what a person sent: a reply keeps the token it wrote.
        let reply = json!({ "role": "assistant", "content": [content[0]] });
        let mut kept = vec![reply.clone()];
        strip_file_blocks(&mut kept, Some("s_1"));
        assert_eq!(kept, [reply]);
    }

    #[test]
    fn a_picture_sent_with_no_words_reaches_the_model_without_its_blank_text() {
        let image = ContentBlock::Image {
            mime: "image/png".into(),
            data: "iVBORw0KGgo=".into(),
            attachment_id: None,
        };
        let sent = |content: Vec<ContentBlock>| {
            AgentMessage::User(UserMessage {
                role: UserRoleTag::User,
                content,
                timestamp: 1,
            })
        };
        // As a transcript written before the harness dropped it holds it.
        let stored = sent(vec![ContentBlock::text(""), image.clone()]);
        let expected = serde_json::to_value(sent(vec![image])).unwrap();
        let mut wire = vec![serde_json::to_value(&stored).unwrap()];
        strip_file_blocks(&mut wire, Some("s_1"));
        assert_eq!(wire[0], expected);
        let mut typed = stored;
        typed.strip_file_blocks(Some("s_1"), &Default::default());
        assert_eq!(serde_json::to_value(&typed).unwrap(), expected);

        // A message of nothing but blank text keeps it, and an assistant's
        // blocks are not touched.
        let blank =
            json!({"role": "user", "content": [{"type": "text", "text": " "}], "timestamp": 1});
        let reply = json!({"role": "assistant", "content": [{"type": "text", "text": ""}, {"type": "function_call", "id": "c", "function_id": "a::b", "arguments": {}}]});
        let mut kept = vec![blank.clone(), reply.clone()];
        strip_file_blocks(&mut kept, Some("s_1"));
        assert_eq!(kept, [blank, reply]);
    }
}

#[cfg(test)]
mod error_contract_tests {
    use super::*;
    use iii_sdk::errors::Error;
    use serde_json::json;

    /// What `pump_frames` handed on of `frames`, and how it says they ended.
    async fn pumped(frames: Vec<Result<ChannelItem, Error>>) -> (Vec<String>, StreamEnd) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let frames = futures_util::stream::iter(frames);
        let end = pump_frames(frames, tx, &Notify::new()).await;
        let mut read = Vec::new();
        while let Some(text) = rx.recv().await {
            read.push(text);
        }
        (read, end)
    }

    #[tokio::test]
    async fn a_broken_stream_is_not_taken_for_a_finished_one() {
        let text = |text: &str| Ok(ChannelItem::Text(text.to_string()));
        let broken = Error::StreamAborted {
            reason: "connection lost: reset".into(),
        };
        let (read, end) = pumped(vec![text("a"), text("b"), Err(broken)]).await;
        assert_eq!(read, ["a", "b"], "what came before the failure is kept");
        let why = "stream aborted: connection lost: reset";
        assert_eq!(end, StreamEnd::Failed(why.into()));

        let (read, end) = pumped(vec![text("a")]).await;
        assert_eq!(read, ["a"]);
        assert_eq!(end, StreamEnd::Closed);
    }

    #[tokio::test]
    async fn a_cancelled_stream_ends_as_stopped() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let cancel = Notify::new();
        cancel.notify_one();
        let end = pump_frames(futures_util::stream::pending(), tx, &cancel).await;
        assert_eq!(end, StreamEnd::Stopped);
    }

    #[test]
    fn response_error_preserves_the_extended_router_contract() {
        let parsed = response_chat_error(&json!({
            "ok": false,
            "error": {
                "code": "router/provider_unavailable",
                "message": "The selected provider is temporarily unavailable.",
                "detail": "provider openai stream ended without a terminal frame",
                "kind": "transient",
                "retryable": true
            }
        }))
        .expect("structured error");

        assert_eq!(parsed.code.as_deref(), Some("router/provider_unavailable"));
        assert_eq!(
            parsed.message,
            "The selected provider is temporarily unavailable."
        );
        assert_eq!(
            parsed.detail.as_deref(),
            Some("provider openai stream ended without a terminal frame")
        );
        assert_eq!(parsed.kind, Some(ErrorKind::Transient));
        assert_eq!(parsed.retryable, Some(true));
    }

    #[test]
    fn a_usage_limit_passes_through_from_the_response_or_the_terminal_message() {
        let limit = ErrorDetails {
            usage_limit: true,
            window: Some("week".into()),
            resets_at_ms: Some(1_700_000_000_000),
        };
        let parsed = response_chat_error(&json!({
            "ok": false,
            "error": {
                "code": "router/provider_rate_limited",
                "message": "This account reached its usage limit.",
                "kind": "rate_limited",
                "retryable": false,
                "error_details": {
                    "usage_limit": true,
                    "window": "week",
                    "resets_at_ms": 1_700_000_000_000u64
                }
            }
        }))
        .expect("structured error");
        assert_eq!(parsed.error_details.as_ref(), Some(&limit));

        // An older router sends no details on its ErrorShape: the terminal
        // message's own details stand in.
        let legacy = response_chat_error(&json!({
            "ok": false,
            "error": { "code": "router/provider_rate_limited", "message": "Limited." }
        }))
        .expect("legacy error")
        .with_terminal_fallback(None, Some(ErrorKind::RateLimited), Some(&limit));
        assert_eq!(legacy.error_details, Some(limit.clone()));
        assert_eq!(
            legacy.retryable,
            Some(false),
            "a usage limit is never retryable, though its kind is"
        );

        // A router that calls the limit retryable is overruled.
        let insisted = response_chat_error(&json!({
            "ok": false,
            "error": {
                "message": "Limited.",
                "kind": "rate_limited",
                "retryable": true,
                "error_details": { "usage_limit": true }
            }
        }))
        .expect("structured error")
        .with_terminal_fallback(None, None, None);
        assert_eq!(insisted.retryable, Some(false));
        assert_eq!(
            retryable(Some(ErrorKind::RateLimited), None),
            Some(true),
            "a plain rate limit stays retryable"
        );
        assert_eq!(
            retryable(Some(ErrorKind::RateLimited), Some(&limit)),
            Some(false)
        );
    }

    fn limit() -> ErrorDetails {
        ErrorDetails {
            usage_limit: true,
            window: Some("five_hour".into()),
            resets_at_ms: Some(1_800_000_000_000),
        }
    }

    fn error_message(details: Option<ErrorDetails>) -> AssistantMessage {
        let mut message = empty_assistant("claude-code", "claude-opus-4-8");
        message.stop_reason = StopReason::Error;
        message.error_message = Some("429 from the provider".into());
        message.error_kind = Some(ErrorKind::RateLimited);
        message.error_details = details;
        message
    }

    #[test]
    fn a_usage_limit_only_on_the_terminal_message_fails_the_turn_without_a_retry() {
        // The router's ErrorShape says only rate_limited.
        let response = Ok(json!({
            "ok": false,
            "error": {
                "code": "router/provider_rate_limited",
                "message": "The provider is rate-limiting requests.",
                "kind": "rate_limited"
            }
        }));
        let (failed, message, error) = settle_outcome(
            Some(error_message(Some(limit()))),
            Some("429 from the provider".into()),
            &response,
            "claude-code",
            "claude-opus-4-8",
        );
        let error = error.expect("a failed stream has an error");
        assert!(failed);
        assert_eq!(error.error_details, Some(limit()));
        assert_eq!(error.retryable, Some(false));
        assert_eq!(message.error_details, Some(limit()));
        assert_eq!(message.error_kind, Some(ErrorKind::RateLimited));
    }

    #[test]
    fn a_usage_limit_only_on_the_error_shape_reaches_the_message() {
        let response = Ok(json!({
            "ok": false,
            "error": {
                "code": "router/provider_rate_limited",
                "message": "This Claude Code account reached its usage limit.",
                "kind": "rate_limited",
                "error_details": {
                    "usage_limit": true,
                    "window": "five_hour",
                    "resets_at_ms": 1_800_000_000_000u64
                }
            }
        }));
        let (failed, message, error) = settle_outcome(
            Some(error_message(None)),
            Some("429 from the provider".into()),
            &response,
            "claude-code",
            "claude-opus-4-8",
        );
        let error = error.expect("a failed stream has an error");
        assert!(failed);
        assert_eq!(error.error_details, Some(limit()));
        assert_eq!(error.retryable, Some(false));
        assert_eq!(message.error_details, Some(limit()));
    }

    #[test]
    fn a_usage_limit_only_on_a_dispatch_error_reaches_the_message() {
        // No frame at all: the dispatch failed with the ErrorShape as JSON in
        // the remote error's message.
        let response = Err(Error::Remote {
            code: "router/provider_rate_limited".into(),
            message: json!({
                "code": "router/provider_rate_limited",
                "message": "This Claude Code account reached its usage limit.",
                "kind": "rate_limited",
                "error_details": {
                    "usage_limit": true,
                    "window": "five_hour",
                    "resets_at_ms": 1_800_000_000_000u64
                }
            })
            .to_string(),
            stacktrace: None,
        });
        let (failed, message, error) =
            settle_outcome(None, None, &response, "claude-code", "claude-opus-4-8");
        let error = error.expect("a failed dispatch has an error");
        assert!(failed);
        assert_eq!(
            error.message,
            "This Claude Code account reached its usage limit."
        );
        assert_eq!(error.kind, Some(ErrorKind::RateLimited));
        assert_eq!(error.error_details, Some(limit()));
        assert_eq!(error.retryable, Some(false));
        assert_eq!(message.error_kind, Some(ErrorKind::RateLimited));
        assert_eq!(message.error_details, Some(limit()));

        // A plain remote error keeps its text.
        let plain = dispatch_chat_error(&Error::Remote {
            code: "router/provider_unavailable".into(),
            message: "No provider serves this model.".into(),
            stacktrace: None,
        });
        assert_eq!(plain.message, "No provider serves this model.");
        assert_eq!(plain.error_details, None);
        assert_eq!(plain.kind, None);
    }

    #[test]
    fn legacy_response_keeps_code_and_message_and_uses_terminal_fallbacks() {
        let parsed = response_chat_error(&json!({
            "ok": false,
            "error": {
                "code": "router/not_configured",
                "message": "Provider setup is incomplete."
            }
        }))
        .expect("legacy structured error")
        .with_terminal_fallback(
            Some("provider credentials are not configured"),
            Some(ErrorKind::Permanent),
            None,
        );

        assert_eq!(parsed.code.as_deref(), Some("router/not_configured"));
        assert_eq!(parsed.message, "Provider setup is incomplete.");
        assert_eq!(
            parsed.detail.as_deref(),
            Some("provider credentials are not configured")
        );
        assert_eq!(parsed.kind, Some(ErrorKind::Permanent));
        assert_eq!(parsed.retryable, Some(false));
    }

    #[test]
    fn remote_dispatch_keeps_the_code_and_moves_the_raw_wrapper_to_detail() {
        let parsed = dispatch_chat_error(&Error::Remote {
            code: "router/ambiguous_model".into(),
            message: "Choose a provider for this model.".into(),
            stacktrace: None,
        });

        assert_eq!(parsed.code.as_deref(), Some("router/ambiguous_model"));
        assert_eq!(parsed.message, "Choose a provider for this model.");
        assert!(
            parsed
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("router/ambiguous_model"))
        );
    }

    #[test]
    fn permanent_fallback_copy_is_stable() {
        assert_eq!(
            fallback_chat_message(Some(ErrorKind::Permanent)),
            "The provider rejected this request."
        );
    }

    /// Prevents: a send the provider refused before taking it (signed out,
    /// usage limit, context too large) charging its worst-case reservation
    /// to the run's ceiling, while a failure that may have generated (a frame
    /// arrived first, output or usage came back) still does.
    /// A permanent refusal with nothing produced is a refusal of the request
    /// itself (a native JSON schema the provider will not take); output,
    /// usage, a frame first or another kind is not.
    #[test]
    fn only_a_lone_permanent_refusal_is_refused_as_invalid() {
        let coded =
            |code: &str, kind: ErrorKind, streamed: bool, edit: &dyn Fn(&mut AssistantMessage)| {
                let mut terminal = error_message(None);
                terminal.error_kind = Some(kind);
                edit(&mut terminal);
                let response = Ok(json!({
                    "ok": false,
                    "error": { "code": code, "message": "m" }
                }));
                let (failed, message, error) =
                    settle_outcome(Some(terminal), None, &response, "anthropic", "claude");
                ChatOutcome {
                    generation_id: None,
                    ok: !failed,
                    stop_reason: Some(message.stop_reason),
                    message,
                    error,
                    streamed,
                    retried_usage: None,
                }
            };
        let outcome = |kind: ErrorKind, streamed: bool, edit: &dyn Fn(&mut AssistantMessage)| {
            coded("router/provider_rejected", kind, streamed, edit)
        };
        let none = |_: &mut AssistantMessage| {};
        assert!(outcome(ErrorKind::Permanent, false, &none).refused_as_invalid());
        // A provider's own refusal before sending counts too.
        assert!(
            coded(
                "provider/invalid_request",
                ErrorKind::Permanent,
                false,
                &none
            )
            .refused_as_invalid()
        );
        // The router's own permanent errors do not: a stream past its time
        // limit may have run at the provider.
        for code in [
            "router/stream_timeout",
            "router/stream_incomplete",
            "router/not_configured",
        ] {
            assert!(
                !coded(code, ErrorKind::Permanent, false, &none).refused_as_invalid(),
                "{code}"
            );
        }
        assert!(!outcome(ErrorKind::Permanent, true, &none).refused_as_invalid());
        for kind in [
            ErrorKind::Transient,
            ErrorKind::AuthExpired,
            ErrorKind::RateLimited,
            ErrorKind::ContextOverflow,
        ] {
            assert!(
                !outcome(kind, false, &none).refused_as_invalid(),
                "{kind:?}"
            );
        }
        let with_text = |m: &mut AssistantMessage| {
            m.content = vec![crate::types::content::ContentBlock::Text {
                text: "partial".into(),
            }]
        };
        assert!(!outcome(ErrorKind::Permanent, false, &with_text).refused_as_invalid());
    }

    /// A provider's own refusal before sending (`refuse_unsendable`) reaches
    /// the harness as a failed dispatch carrying its code, with the router's
    /// permanent terminal frame giving the kind: a refusal as invalid.
    #[test]
    fn a_provider_refusal_on_a_failed_dispatch_is_refused_as_invalid() {
        let mut terminal = error_message(None);
        terminal.error_kind = Some(ErrorKind::Permanent);
        let response = Err(Error::Remote {
            code: "provider/invalid_request".into(),
            message: "response_format without a schema".into(),
            stacktrace: None,
        });
        let (failed, message, error) =
            settle_outcome(Some(terminal), None, &response, "anthropic", "claude");
        let outcome = ChatOutcome {
            generation_id: None,
            ok: !failed,
            stop_reason: Some(message.stop_reason),
            message,
            error,
            streamed: false,
            retried_usage: None,
        };
        assert!(outcome.refused_as_invalid());
        assert!(!outcome.refused_before_generation());
    }

    #[test]
    fn only_a_lone_refusal_is_refused_before_generation() {
        let outcome = |kind: ErrorKind, streamed: bool, edit: &dyn Fn(&mut AssistantMessage)| {
            let mut terminal = error_message(None);
            terminal.error_kind = Some(kind);
            edit(&mut terminal);
            let response = Ok(json!({
                "ok": false,
                "error": { "code": "router/provider_auth_expired", "message": "m" }
            }));
            let (failed, message, error) =
                settle_outcome(Some(terminal), None, &response, "openai-codex", "gpt-6.1");
            ChatOutcome {
                generation_id: None,
                ok: !failed,
                stop_reason: Some(message.stop_reason),
                message,
                error,
                streamed,
                retried_usage: None,
            }
        };
        let none = |_: &mut AssistantMessage| {};
        for kind in [
            ErrorKind::AuthExpired,
            ErrorKind::RateLimited,
            ErrorKind::ContextOverflow,
        ] {
            assert!(
                outcome(kind, false, &none).refused_before_generation(),
                "{kind:?}"
            );
            // A ping or a Start came first: the provider took the request.
            assert!(
                !outcome(kind, true, &none).refused_before_generation(),
                "{kind:?}"
            );
        }
        for kind in [ErrorKind::Transient, ErrorKind::Permanent] {
            assert!(
                !outcome(kind, false, &none).refused_before_generation(),
                "{kind:?}"
            );
        }
        // Anthropic and Claude Code put an empty usage on every refusal.
        let empty_usage =
            |m: &mut AssistantMessage| m.usage = serde_json::from_value(json!({})).unwrap();
        assert!(outcome(ErrorKind::AuthExpired, false, &empty_usage).refused_before_generation());
        let with_usage = |m: &mut AssistantMessage| {
            m.usage = Some(crate::types::event::Usage {
                input: Some(1),
                ..Default::default()
            })
        };
        assert!(!outcome(ErrorKind::AuthExpired, false, &with_usage).refused_before_generation());
        // An attempt the router retried reported usage: the send spent it.
        let mut retried = outcome(ErrorKind::AuthExpired, false, &none);
        retried.retried_usage = retried_usage(&Ok(json!({ "retried_usage": { "input": 7 } })));
        assert_eq!(retried.retried_usage.as_ref().unwrap().input, Some(7));
        assert!(!retried.refused_before_generation());
        let with_text = |m: &mut AssistantMessage| {
            m.content = vec![crate::types::content::ContentBlock::Text {
                text: "partial".into(),
            }]
        };
        assert!(!outcome(ErrorKind::RateLimited, false, &with_text).refused_before_generation());
    }
}

#[cfg(test)]
mod streaming_args_tests {
    use super::*;
    use crate::types::content::ContentBlock;
    use std::collections::HashMap;

    #[test]
    fn enrich_replaces_the_placeholder_with_streamed_arguments() {
        let mut m = empty_assistant("p", "m");
        m.content = vec![ContentBlock::FunctionCall {
            id: "c1".into(),
            function_id: "agent_call".into(),
            arguments: json!({ "function": "state::set" }),
        }];

        // No accumulated raw args → forwarded untouched.
        assert!(enrich_streaming_args(&m, &HashMap::new()).is_none());

        // Incomplete raw args → the live tail rides beside the salvaged
        // fields so the UI can show the command being formed.
        let mut acc = HashMap::new();
        let mut streamed = StreamingArguments::default();
        streamed.push(
            r#"{"function":"state::set","payload":{"value":"grow"#,
            Some(&FunctionCallArgumentsPreview {
                function: Some("state::set".into()),
                description: None,
            }),
        );
        acc.insert("c1".to_string(), streamed);
        let enriched = enrich_streaming_args(&m, &acc).unwrap();
        let ContentBlock::FunctionCall { arguments, .. } = &enriched.content[0] else {
            panic!("want function_call");
        };
        assert_eq!(arguments["function"], "state::set");
        assert_eq!(arguments["_partial"], true);
        assert!(arguments["_streaming"].as_str().unwrap().ends_with("grow"));

        // Complete raw args replace the provider's start-placeholder too.
        let mut complete = StreamingArguments::default();
        complete.push(r#"{"function":"state::set","payload":{}}"#, None);
        acc.insert("c1".to_string(), complete);
        let enriched = enrich_streaming_args(&m, &acc).unwrap();
        let ContentBlock::FunctionCall { arguments, .. } = &enriched.content[0] else {
            panic!("want function_call");
        };
        assert_eq!(arguments, &json!({"function": "state::set", "payload": {}}));
    }

    #[test]
    fn enrich_exposes_open_agent_call_identity_across_deltas() {
        let mut m = empty_assistant("p", "m");
        m.content = vec![ContentBlock::FunctionCall {
            id: "c1".into(),
            function_id: "agent_call".into(),
            arguments: json!({}),
        }];
        let mut acc = HashMap::new();
        let mut streamed = StreamingArguments::default();
        streamed.push(
            r#"{"function":"state::se"#,
            Some(&FunctionCallArgumentsPreview {
                function: Some("state::se".into()),
                description: None,
            }),
        );
        acc.insert("c1".to_string(), streamed);

        let enriched = enrich_streaming_args(&m, &acc).unwrap();
        let ContentBlock::FunctionCall { arguments, .. } = &enriched.content[0] else {
            panic!("want function_call");
        };
        assert_eq!(arguments["function"], "state::se");

        acc.get_mut("c1").unwrap().push(
            r#"t","description":"Updating arti"#,
            Some(&FunctionCallArgumentsPreview {
                function: Some("state::set".into()),
                description: Some("Updating arti".into()),
            }),
        );
        let enriched = enrich_streaming_args(&m, &acc).unwrap();
        let ContentBlock::FunctionCall { arguments, .. } = &enriched.content[0] else {
            panic!("want function_call");
        };
        assert_eq!(arguments["function"], "state::set");
        assert_eq!(arguments["description"], "Updating arti");
        assert_eq!(arguments["_partial"], true);
    }

    #[test]
    fn open_call_id_is_the_last_call_block_and_tail_is_char_safe() {
        let mut m = empty_assistant("p", "m");
        m.content = vec![
            ContentBlock::FunctionCall {
                id: "c1".into(),
                function_id: "a".into(),
                arguments: json!({}),
            },
            ContentBlock::FunctionCall {
                id: "c2".into(),
                function_id: "b".into(),
                arguments: json!({}),
            },
        ];
        assert_eq!(open_call_id(&m), Some("c2"));
        // Tail never slices mid-codepoint.
        let s = format!("{}é", "x".repeat(1499));
        assert!(utf8_tail(&s, 1500).len() <= 1500);
        assert!(utf8_tail(&s, 1500).ends_with('é'));
    }

    #[test]
    fn functioncall_delta_frames_parse_with_and_without_id() {
        // Pre-id producers stream id-less deltas — they must still parse
        // (frames that fail to parse are silently dropped by the read loop).
        let partial = serde_json::to_value(empty_assistant("p", "m")).unwrap();
        let old = format!(r#"{{"type":"functioncall_delta","partial":{partial},"delta":"x"}}"#);
        match serde_json::from_str::<AssistantMessageEvent>(&old).unwrap() {
            AssistantMessageEvent::FunctioncallDelta { id, .. } => assert_eq!(id, ""),
            other => panic!("want functioncall_delta, got {other:?}"),
        }
        let new =
            format!(r#"{{"type":"functioncall_delta","partial":{partial},"delta":"x","id":"c1"}}"#);
        match serde_json::from_str::<AssistantMessageEvent>(&new).unwrap() {
            AssistantMessageEvent::FunctioncallDelta { id, .. } => assert_eq!(id, "c1"),
            other => panic!("want functioncall_delta, got {other:?}"),
        }
        // Slim frames (no partial at all) must parse too — they are the
        // post-contract-change producer shape.
        let slim = r#"{"type":"functioncall_delta","delta":"x","id":"c1"}"#;
        match serde_json::from_str::<AssistantMessageEvent>(slim).unwrap() {
            AssistantMessageEvent::FunctioncallDelta { partial, id, .. } => {
                assert!(partial.is_none());
                assert_eq!(id, "c1");
            }
            other => panic!("want functioncall_delta, got {other:?}"),
        }
        let slim_text = r#"{"type":"text_delta","delta":"hi"}"#;
        assert!(matches!(
            serde_json::from_str::<AssistantMessageEvent>(slim_text).unwrap(),
            AssistantMessageEvent::TextDelta { partial: None, .. }
        ));
    }

    #[test]
    fn tracker_accumulates_slim_text_deltas_from_the_boundary_snapshot() {
        use crate::types::content::ContentBlock;
        let mut tracker = PartialTracker::default();
        let base = empty_assistant("p", "m");
        tracker.apply(&AssistantMessageEvent::Start {
            partial: base.clone(),
        });
        tracker.apply(&AssistantMessageEvent::TextStart {
            partial: base.clone(),
        });
        tracker.apply(&AssistantMessageEvent::TextDelta {
            partial: None,
            delta: "Hel".into(),
        });
        tracker.apply(&AssistantMessageEvent::TextDelta {
            partial: None,
            delta: "lo".into(),
        });
        let cum = tracker.current().expect("cumulative message");
        assert_eq!(
            cum.content,
            vec![ContentBlock::Text {
                text: "Hello".into()
            }]
        );
        // The TextEnd snapshot is authoritative and replaces the open block.
        let mut done = base.clone();
        done.content = vec![ContentBlock::Text {
            text: "Hello!".into(),
        }];
        tracker.apply(&AssistantMessageEvent::TextEnd {
            partial: done.clone(),
        });
        assert_eq!(tracker.current().unwrap().content, done.content);
    }

    #[test]
    fn tracker_treats_fat_deltas_as_authoritative_snapshots() {
        use crate::types::content::ContentBlock;
        let mut tracker = PartialTracker::default();
        let mut fat = empty_assistant("p", "m");
        fat.content = vec![ContentBlock::Text {
            text: "cumulative".into(),
        }];
        tracker.apply(&AssistantMessageEvent::TextDelta {
            partial: Some(fat.clone()),
            delta: "e".into(),
        });
        // Legacy behavior: the fat partial IS the message; deltas are not
        // re-applied on top of it.
        assert_eq!(tracker.current().unwrap().content, fat.content);
    }

    #[test]
    fn tracker_keeps_thinking_and_call_blocks_across_boundaries() {
        use crate::types::content::ContentBlock;
        use serde_json::json;
        let mut tracker = PartialTracker::default();
        let base = empty_assistant("p", "m");
        tracker.apply(&AssistantMessageEvent::ThinkingStart {
            partial: base.clone(),
        });
        tracker.apply(&AssistantMessageEvent::ThinkingDelta {
            partial: None,
            delta: "hmm".into(),
        });
        assert_eq!(
            tracker.current().unwrap().content,
            vec![ContentBlock::Thinking {
                text: "hmm".into(),
                signature: None
            }]
        );
        // FunctioncallStart snapshot carries the call block; slim call-arg
        // deltas leave the tracker alone (args live in args_acc) so the
        // current view still shows the call block for open_call_id.
        let mut with_call = base.clone();
        with_call.content = vec![
            ContentBlock::Thinking {
                text: "hmm".into(),
                signature: Some("sig".into()),
            },
            ContentBlock::FunctionCall {
                id: "c1".into(),
                function_id: "agent_call".into(),
                arguments: json!({}),
            },
        ];
        tracker.apply(&AssistantMessageEvent::FunctioncallStart {
            partial: with_call.clone(),
        });
        tracker.apply(&AssistantMessageEvent::FunctioncallDelta {
            partial: None,
            delta: r#"{"x":1"#.into(),
            id: "c1".into(),
            arguments_preview: None,
        });
        let cum = tracker.current().unwrap();
        assert_eq!(cum.content, with_call.content);
        assert_eq!(open_call_id(&cum), Some("c1"));
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;

    #[test]
    fn models_of_an_unavailable_provider_are_not_offered() {
        let row = |provider: &str| json!({ "id": "m", "provider": provider });
        let mut models = ["on", "off", "keyless", "signs-in", "unnamed"]
            .map(row)
            .to_vec();
        let providers = json!({ "providers": [
            { "id": "on", "available": true, "configured": true, "credential_env_var": "KEY" },
            { "id": "off", "available": false },
            { "id": "keyless", "available": true, "configured": false, "credential_env_var": "KEY" },
            { "id": "signs-in", "available": true, "configured": false },
        ] });
        drop_unavailable(&mut models, &providers);
        assert_eq!(models, ["on", "signs-in", "unnamed"].map(row));
        drop_unavailable(&mut models, &Value::Null);
        assert_eq!(models.len(), 3, "no answer hides nothing");
    }

    /// Prevents: a provider-less id that two providers serve (`models::get`
    /// answers `null`) reported as absent from the catalog.
    #[test]
    fn the_catalog_lists_a_shared_id_bare_or_qualified() {
        let models = vec![
            json!({ "id": "m1", "provider": "anthropic" }),
            json!({ "id": "m1", "provider": "openrouter" }),
        ];
        assert!(catalog_lists(&models, "m1"));
        assert!(catalog_lists(&models, "openrouter/m1"));
        assert!(!catalog_lists(&models, "m2"));
        assert!(!catalog_lists(&[], "m1"));
    }

    fn row(provider: &str, id: &str, context_window: u64) -> Value {
        json!({
            "id": id, "provider": provider,
            "context_window": context_window, "max_output_tokens": 8_192,
        })
    }

    /// chat-ux W3.1: a provider-less id two providers serve gives both
    /// rows, so the folder preload can be sized by the smaller window.
    #[test]
    fn a_shared_id_gives_every_row_that_serves_it() {
        let models = vec![
            row("kimi", "kimi-k2.6", 262_144),
            row("opencode-go", "kimi-k2.6", 131_072),
            row("zai", "glm-5.2", 1_000_000),
        ];
        let ModelLookup::Shared(rows) = rows_serving(&models, "kimi-k2.6") else {
            panic!("two providers serve it");
        };
        let providers: Vec<&str> = rows.iter().map(|m| m.provider.as_str()).collect();
        assert_eq!(providers, ["kimi", "opencode-go"]);
        assert!(matches!(
            rows_serving(&models, "glm-5.2"),
            ModelLookup::Found(model) if model.provider == "zai"
        ));
        assert!(matches!(rows_serving(&models, "m2"), ModelLookup::Unlisted));
        assert!(matches!(
            rows_serving(&[json!({ "id": "m1", "provider": "p" })], "m1"),
            ModelLookup::Failed(_)
        ));
    }
}

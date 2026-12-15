//! Request handler: every request is one call of `http::on-request`.
//!
//! Ported from the in-engine `iii-http` `dynamic_handler` (`views.rs`). For
//! every request the server reads the body, registers the request in flight
//! ([`crate::inflight`]) and calls `http::on-request` with the request as it
//! received it ([`InboundRequest`]), naming the request in flight in the
//! call's metadata. The function's deliver hook (see [`crate::on_request`])
//! matches the route, applies the observer's filters, runs the middleware,
//! and answers the call itself or calls the route's target.
//!
//! Before it calls a target, the hook opens two engine pipes via
//! [`iii_sdk::IIIClient::pipe`]:
//!
//! - **request-body pipe**: the hook WRITES the request's bytes; the target
//!   READS them from [`crate::types::HttpRequest::request_body`].
//! - **response pipe**: the target WRITES the response; the server READS
//!   it. The hook hands the read end to the server and passes the write end
//!   to the target as [`crate::types::HttpRequest::response`].
//!
//! This mirrors the engine's `take_sender`/`take_receiver` semantics (engine
//! `views.rs:391-466`).
//!
//! The server races the response channel against the call: a target that
//! writes to the response channel streams its body (control Text messages set
//! status/headers, Binary frames carry the body); a target that returns a
//! non-null value without touching the channel, and every answer of the hook
//! itself, produce a buffered response.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use axum::{
    Extension,
    body::Body,
    extract::Query,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use colored::Colorize;
use futures::StreamExt;
use iii_helpers::observability::opentelemetry::KeyValue;
use iii_helpers::observability::opentelemetry::metrics::Counter;
use iii_sdk::errors::Error;
use iii_sdk::protocol::ChannelItem;
use iii_sdk::{CallRequest, IIIClient, InputStream};
use serde_json::{Value, json};
use tokio::sync::{RwLock, mpsc, oneshot};
use tokio::task::{AbortHandle, JoinHandle};
use tracing::Instrument;

use crate::configuration::ConfigCell;
use crate::inflight::{InFlightRequests, REQUEST_ID_KEY};
use crate::middleware::{self, generate_error_id};
use crate::on_request::ON_REQUEST_FN;
use crate::routes::RouteTable;
use crate::types::{ControlMessage, HttpResponse, InboundRequest};

/// Shared state injected into the handler via an axum `Extension`.
pub struct AppState {
    /// Read by the restricted listener's admission of `OPTIONS` requests
    /// (see [`crate::server::HotRouter`]).
    pub routes: Arc<RwLock<RouteTable>>,
    /// The requests in flight, shared with `http::on-request`'s hooks.
    pub requests: InFlightRequests,
    pub iii: Arc<IIIClient>,
    /// Live config cell, read once per request so `default_timeout` changes
    /// hot-reload (see [`crate::configuration`]).
    pub config: ConfigCell,
    /// Set only by the listener, never from a request header or query parameter.
    pub public_webhooks_only: bool,
}

/// Maximum request body size read into memory. A larger body is answered
/// with `413` by `http::on-request`'s deliver hook.
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Buffer of the frames forwarded off the response channel.
const FRAME_BUFFER: usize = 64;

/// A task of a request, stopped when the request goes away before it ends:
/// the client left, the request timed out, or its response body was dropped.
/// A dropped `JoinHandle` only detaches its task, which then keeps the call,
/// its channel connections and their memory until it ends by itself.
struct RequestTask(Option<AbortHandle>);

impl RequestTask {
    fn new<T>(task: &JoinHandle<T>) -> Self {
        Self(Some(task.abort_handle()))
    }

    /// Lets the task finish by itself: the response is complete.
    fn release(mut self) {
        self.0 = None;
    }
}

impl Drop for RequestTask {
    fn drop(&mut self) {
        if let Some(task) = self.0.take() {
            task.abort();
        }
    }
}

/// Map an HTTP response status code to an OTel span status string.
///
/// Only responses with status >= 400 are treated as errors; 1xx/2xx/3xx are
/// not (a 3xx redirect is a normal outcome, not a failure). Mirrors the
/// engine's `otel_status_for` (`views.rs`).
fn otel_status_for(status_code: u16) -> &'static str {
    if status_code < 400 { "OK" } else { "ERROR" }
}

/// Per-request OTEL request counter (`iii.http.requests`), created once from the
/// global meter. Incremented one-per-request in [`record_status`].
///
/// Uses `opentelemetry::global::meter`, so the instrument binds to whatever
/// meter provider is installed when this `OnceLock` first initializes (the SDK's
/// `init_otel` sets one on connect; otherwise it is a cheap no-op). The counter
/// is the standalone-worker analogue of the engine's internal `track_api_request`
/// atomic (`engine/.../telemetry/collector.rs`), but exportable via OTLP.
fn request_counter() -> &'static Counter<u64> {
    static COUNTER: OnceLock<Counter<u64>> = OnceLock::new();
    COUNTER.get_or_init(|| {
        iii_helpers::observability::opentelemetry::global::meter("iii-http")
            .u64_counter("iii.http.requests")
            .with_description("Count of HTTP requests handled by the iii http worker")
            .build()
    })
}

/// Standardized error envelope, identical in shape to the engine's:
/// `{"error": {"code", "message"}}`.
pub(crate) fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        axum::Json(json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

/// Apply a parsed control message to the accumulated response status/headers.
///
/// Field-tolerant by construction: a `SetHeaders` with non-string values keeps
/// the valid entries and skips the rest. Malformed messages never reach this
/// function -- [`ControlMessage::parse`] rejects them and the caller logs+skips,
/// carrying the current status/headers forward (engine `apply_control_message`
/// tolerance).
fn apply_control(
    msg: ControlMessage,
    status_code: &mut u16,
    headers: &mut HashMap<String, String>,
) {
    match msg {
        ControlMessage::SetStatus { status_code: sc } => *status_code = sc,
        ControlMessage::SetHeaders { headers: h } => {
            if let Some(obj) = h.as_object() {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        headers.insert(k.clone(), s.to_string());
                    }
                }
            }
        }
    }
}

/// Records the final response on the current per-request HTTP span: the
/// matched route's template (`otel.name`, `http.route`; the actual path when
/// no route matched), `otel.status_code` and `http.response.status_code`.
/// Increments the OTEL request counter once and logs the request, then
/// returns the response unchanged.
///
/// The engine records the same pair wherever the status becomes known
/// (`views.rs`). The counter attributes mirror the span tags: method + route +
/// status.
fn record_status(
    response: Response,
    method: &str,
    matched: Option<&str>,
    actual_path: &str,
    started: Instant,
) -> Response {
    let code = response.status().as_u16();
    let span = tracing::Span::current();
    // A matched route named the span when it matched (`InFlight::set_route`).
    let route = match matched {
        Some(route) => route,
        None => {
            crate::inflight::name_request_span(&span, method, actual_path);
            actual_path
        }
    };
    span.record("otel.status_code", otel_status_for(code));
    span.record("http.response.status_code", code);
    request_counter().add(
        1,
        &[
            KeyValue::new("http.request.method", method.to_string()),
            KeyValue::new("http.route", route.to_string()),
            KeyValue::new("http.response.status_code", i64::from(code)),
        ],
    );

    let status = code.to_string();
    let status = match code {
        200..=299 => status.green(),
        300..=399 => status.cyan(),
        400..=499 => status.yellow(),
        _ => status.red(),
    };
    tracing::info!(
        "{} Endpoint {} {} {}",
        "[CALLED]".blue(),
        format!("{method} {route}").bright_yellow().bold(),
        status,
        format!("({}ms)", started.elapsed().as_millis()).dimmed()
    );
    response
}

/// The HTTP response for the call's result when no target streamed: a
/// buffered response, a `503` for a call refused as `OVERFLOW`, or a `500`
/// for any other failed call (its detail only with `expose_detail`).
fn buffered(
    result: Result<Result<Value, Error>, tokio::task::JoinError>,
    path: &str,
    expose_detail: bool,
) -> Response {
    match result {
        Ok(Ok(value)) => HttpResponse::from_function_return(value).into_axum_response(),
        Ok(Err(err)) => {
            let error_id = generate_error_id();
            let stacktrace = err.invocation_error().and_then(|inv| inv.stacktrace);
            if middleware::is_overflow(&err) {
                // Load, not a bug: one line per refused request would flood the log.
                tracing::warn!(path = %path, error = %err, error_id = %error_id, "http::on-request call refused");
            } else {
                tracing::error!(
                    path = %path,
                    error = %err,
                    stacktrace = ?stacktrace,
                    error_id = %error_id,
                    "http::on-request call failed"
                );
            }
            HttpResponse::from_function_return(middleware::observer_call_failure(
                &err,
                &error_id,
                expose_detail,
            ))
            .into_axum_response()
        }
        Err(join_err) => {
            let error_id = generate_error_id();
            tracing::error!(
                path = %path,
                error = %join_err,
                error_id = %error_id,
                "http::on-request call task panicked"
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(middleware::error_body(
                    "INTERNAL_ERROR",
                    "Internal Server Error",
                    Some(&error_id),
                )),
            )
                .into_response()
        }
    }
}

/// Catch-all (fallback) handler. Calls `http::on-request` with the request
/// and maps the call's result (or what the route's target streams to the
/// response channel) to an HTTP response.
pub async fn dynamic_handler(
    Extension(state): Extension<Arc<AppState>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(query_params): Query<HashMap<String, String>>,
    body: Body,
) -> Response {
    let actual_path = uri.path().to_string();

    // Read once for the whole request, so `default_timeout` reflects the
    // latest hot-reloaded value (see `crate::configuration`) while staying
    // consistent within this request.
    let default_timeout = state.config.read().await.default_timeout;

    // Per-request OTEL/tracing HTTP span, mirroring the engine's iii-http
    // (`views.rs`). Trace-context parent propagation is applied just below
    // (after the span is built). `otel.name` starts from the actual request
    // path. The deliver hook names the span after the matched route's template
    // (e.g. `/users/:id`) when it matches (`InFlight::set_route`), so a
    // matched request that times out still carries its route; `record_status`
    // names it after the actual path when no route matched. `http.route` starts
    // empty: a late record on the started OTel span is appended, not replaced,
    // so a value here would export twice.
    //
    // W3C trace-context parent propagation: read the inbound headers before the
    // span is built. `tracestate` is read for completeness but NOT propagated --
    // the SDK's `extract_context` takes only `traceparent` + `baggage` (unlike
    // the engine's with-state variant). See `set_parent` below.
    let header_str = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let traceparent = header_str("traceparent");
    let _tracestate = header_str("tracestate");
    let baggage = header_str("baggage");

    let span = tracing::info_span!(
        "HTTP",
        otel.name = %format!("{} {}", method, actual_path),
        otel.kind = "server",
        otel.status_code = tracing::field::Empty,
        "http.request.method" = %method,
        "http.route" = tracing::field::Empty,
        "url.path" = %actual_path,
        "http.response.status_code" = tracing::field::Empty,
    );

    // Make this span a child of the caller's trace when the request carries
    // `traceparent`/`baggage`. `set_parent` operates on the built span
    // regardless of its `is_contextual` flag, so it is applied here after
    // `info_span!` (mirrors the engine's `with_parent_headers`). On success we
    // emit a `traceparent.propagated` event carrying the parent trace id, so the
    // link is visible in the OTel export (field names identical to the engine).
    if traceparent.is_some() || baggage.is_some() {
        use iii_helpers::observability::opentelemetry::KeyValue;
        use iii_helpers::observability::opentelemetry::trace::TraceContextExt;
        use tracing_opentelemetry::OpenTelemetrySpanExt;

        let parent_cx =
            iii_helpers::observability::extract_context(traceparent.as_deref(), baggage.as_deref());
        let parent_trace_id = parent_cx.span().span_context().trace_id();
        match span.set_parent(parent_cx) {
            Ok(()) => {
                span.add_event(
                    "traceparent.propagated",
                    vec![
                        KeyValue::new("parent.trace_id", format!("{parent_trace_id}")),
                        KeyValue::new("traceparent", traceparent.clone().unwrap_or_default()),
                    ],
                );
            }
            Err(err) => {
                use tracing_opentelemetry::SetParentError;
                match err {
                    // The "HTTP" info_span is filtered out by the active log
                    // level (e.g. RUST_LOG=warn). Ordinary operator config, not a
                    // misconfiguration -- keep it at debug to avoid per-request
                    // WARN spam when info spans are disabled.
                    SetParentError::SpanDisabled => tracing::debug!(
                        parent_trace_id = %parent_trace_id,
                        "HTTP span disabled by log filter; skipping trace-context parent"
                    ),
                    // LayerNotFound (OTel bridge missing) / AlreadyStarted (span
                    // entered before set_parent) are real wiring bugs -- surface them.
                    other => tracing::warn!(
                        error = %other,
                        parent_trace_id = %parent_trace_id,
                        "failed to set parent trace context on HTTP span"
                    ),
                }
            }
        }
    }

    let started = Instant::now();

    async move {
        // Read the full body. A body over the limit is `None`, which the
        // deliver hook answers with 413 once the request matched a route.
        // Empty/invalid bodies parse to null for the `body` field; the raw
        // bytes go to the request-body channel regardless.
        let body_bytes = axum::body::to_bytes(body, MAX_BODY_BYTES).await.ok();
        let parsed_body: Value = match &body_bytes {
            Some(bytes) if !bytes.is_empty() => {
                serde_json::from_slice(bytes).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        };

        let header_map: HashMap<String, String> = headers
            .iter()
            .filter_map(|(k, v)| {
                v.to_str()
                    .ok()
                    .map(|v| (k.as_str().to_string(), v.to_string()))
            })
            .collect();
        let request = InboundRequest {
            method: method.as_str().to_string(),
            path: actual_path.clone(),
            query_params,
            headers: header_map,
            body: parsed_body,
        };

        let (ticket, opened) = state.requests.open(state.public_webhooks_only, body_bytes);
        let response = respond(&state, request, ticket.id(), opened, default_timeout).await;
        record_status(
            response,
            method.as_str(),
            ticket.request().route(),
            &actual_path,
            started,
        )
    }
    .instrument(span)
    .await
}

/// Calls `http::on-request` for the request in flight `request_id` and
/// builds the HTTP response: buffered from the call's result, or streamed
/// from the response channel once the hook handed its reader over.
async fn respond(
    state: &AppState,
    request: InboundRequest,
    request_id: &str,
    opened: oneshot::Receiver<InputStream>,
    default_timeout: u64,
) -> Response {
    let path = request.path.clone();
    // Never on the restricted listener: it faces the internet.
    let expose_detail =
        state.config.read().await.exposes_error_detail() && !state.public_webhooks_only;
    let payload = match serde_json::to_value(&request) {
        Ok(v) => v,
        Err(e) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL_ERROR",
                &format!("failed to serialize request: {e}"),
            );
        }
    };

    // Spawn the call of `http::on-request` so it runs concurrently with
    // draining the response channel.
    let mut call: JoinHandle<Result<Value, Error>> = {
        let iii = state.iii.clone();
        let request = CallRequest {
            function_id: ON_REQUEST_FN.to_string(),
            payload,
            action: None,
            timeout_ms: Some(default_timeout),
        }
        .metadata(json!({ REQUEST_ID_KEY: request_id }));
        // Propagate THIS request's HTTP-span trace context onto the outbound
        // call so `request -> worker -> function` is one unified trace. The
        // enclosing block is `.instrument(span)`, but `tokio::spawn` starts a
        // detached task that inherits neither the tracing span nor the OTel
        // `Context::current()` that the SDK's `inject_traceparent` reads. Capture
        // the span's OTel context here (still inside the instrumented scope) and
        // attach it to the spawned future via `with_context`, mirroring the SDK's
        // own invocation handler (iii `iii.rs`). Without this the SDK injects no
        // `traceparent` and the callee starts a disconnected trace.
        use iii_helpers::observability::opentelemetry::trace::FutureExt as OtelFutureExt;
        use tracing_opentelemetry::OpenTelemetrySpanExt;
        let otel_cx = tracing::Span::current().context();
        tokio::spawn(async move { iii.call(request).await }.with_context(otel_cx))
    };
    // With the call dispatched in-process (the engine confirms it for this
    // worker's own function), stopping it stops the deliver hook too: its
    // middleware and its call of the target.
    let call_task = RequestTask::new(&call);

    // The hook either answers the call itself (no route, filters, middleware)
    // or hands over the response channel's reader just before it calls the
    // target. Biased: a reader handed over wins over a result that arrived in
    // the same poll, so a streaming target's frames are drained.
    let res_reader = tokio::select! {
        biased;
        reader = opened => match reader {
            Ok(reader) => reader,
            Err(_) => return buffered((&mut call).await, &path, expose_detail),
        },
        result = &mut call => return buffered(result, &path, expose_detail),
    };

    // Accumulated response control state. Text control messages on the response
    // stream are applied (in order, ahead of the next Binary frame) to this
    // shared state. A malformed control message is logged and skipped -- it
    // never kills the stream (carry-forward: the current status/headers stay
    // in effect).
    let control = Arc::new(StdMutex::new((200u16, HashMap::<String, String>::new())));

    // Forward Binary frames off the response stream into an mpsc channel. This
    // keeps the stream off the `select!`, so racing it against the invocation
    // cannot lose a frame. Text frames are applied to `control` here, before
    // the Binary frame that follows them is forwarded. The task ends (dropping
    // the stream, closing its socket) when the function closes the response
    // stream.
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(FRAME_BUFFER);
    let forward = {
        let control = control.clone();
        tokio::spawn(async move {
            let mut frames = res_reader.frames();
            while let Some(Ok(frame)) = frames.next().await {
                match frame {
                    ChannelItem::Text(text) => match ControlMessage::parse(&text) {
                        Some(msg) => {
                            if let Ok(mut guard) = control.lock() {
                                let (status, headers) = &mut *guard;
                                apply_control(msg, status, headers);
                            }
                        }
                        None => {
                            tracing::warn!(msg = %text, "Response stream: skipping malformed control message");
                        }
                    },
                    ChannelItem::Binary(data) => {
                        if tx.send(data).await.is_err() {
                            break;
                        }
                    }
                }
            }
        })
    };
    // Stopping the reader closes the stream's connection to the engine.
    let forward_task = RequestTask::new(&forward);

    // Overall bound for the streaming drain. The engine bounds an open response
    // channel via `channel_mgr.remove_channel` (drops the origin sender, forcing
    // EOF). The SDK exposes no worker-side `remove_channel`, so the worker cannot
    // replicate that and would otherwise hang the client forever on a
    // null-returning function that never closes its writer. Instead we bound each
    // `rx.recv()` wait with the request timeout as an *idle* timeout (simplest
    // safe choice: total-timeout would penalize legitimate slow long streams).
    let stream_timeout = Duration::from_millis(default_timeout);

    // Race the response channel against the call's result.
    //
    // - A Binary frame -> the target is streaming; begin building the body.
    // - The call completing with a non-null value -> buffered response (the
    //   target never touched the channel).
    // - The call completing with `null` -> the target streamed (or produced
    //   no body); drain the remaining channel frames into the body.
    // Biased: prefer a ready channel frame over the invocation result, so a
    // streaming function's first Binary frame wins the race even if its return
    // value arrives in the same poll.
    enum Race {
        /// The channel produced first: `Some(chunk)` body data, or `None` if it
        /// closed with no body. Control preceding this point is already applied.
        Chunk(Option<Vec<u8>>),
        /// The invocation returned `null` first: the body (and any control) may
        /// still be in flight on the channel socket -- drain before snapshotting.
        Streamed,
    }

    let race = tokio::select! {
        biased;
        item = rx.recv() => Race::Chunk(item),
        result = &mut call => {
            match result {
                Ok(Ok(value)) if value.is_null() => Race::Streamed,
                // Buffered response or a failed call: returning stops the
                // (idle) reader task.
                other => return buffered(other, &path, expose_detail),
            }
        }
    };

    // When the invocation result wins the race, control messages
    // (`set_status`/`set_headers`) may still be travelling the separate channel
    // socket. Do NOT snapshot status/headers yet -- wait for the first body
    // chunk first. The forward task folds each control Text into `control`
    // synchronously (inside `next_binary`) before yielding the Binary that
    // follows it, so once a chunk is observed all preceding control is applied.
    // The wait is bounded with `stream_timeout` (see above).
    let first_chunk: Option<Vec<u8>> = match race {
        Race::Chunk(item) => item,
        Race::Streamed => match tokio::time::timeout(stream_timeout, rx.recv()).await {
            Ok(item) => item,
            Err(_) => {
                tracing::warn!(
                    timeout_ms = default_timeout,
                    path = %path,
                    "Streaming drain timed out waiting for first frame; ending stream"
                );
                forward.abort();
                None
            }
        },
    };

    // Streaming response. The body owns the call and the forward task: the
    // forward task keeps feeding `rx` until the function closes the channel,
    // and the call is left to complete on its own then (the function's return
    // value is irrelevant once it streams). A body dropped before (the client
    // left, or an idle timeout) stops both. Snapshot status/headers now -- all
    // control preceding `first_chunk` is applied.
    let (status_code, response_headers) = {
        let guard = control.lock().expect("control mutex poisoned");
        (guard.0, guard.1.clone())
    };

    let stream = futures::stream::unfold(
        (first_chunk, rx, forward_task, call_task),
        move |(pending, mut rx, forward_task, call_task)| async move {
            if let Some(chunk) = pending {
                return Some((
                    Ok::<Vec<u8>, Infallible>(chunk),
                    (None, rx, forward_task, call_task),
                ));
            }
            // Idle-bound each subsequent frame wait.
            match tokio::time::timeout(stream_timeout, rx.recv()).await {
                Ok(Some(data)) => Some((Ok(data), (None, rx, forward_task, call_task))),
                Ok(None) => {
                    call_task.release();
                    None
                }
                Err(_) => {
                    tracing::warn!("Streaming drain idle timeout; ending stream");
                    None
                }
            }
        },
    );

    let mut builder = axum::http::Response::builder()
        .status(StatusCode::from_u16(status_code).unwrap_or(StatusCode::OK));
    for (k, v) in &response_headers {
        match (
            axum::http::header::HeaderName::try_from(k.as_str()),
            axum::http::header::HeaderValue::try_from(v.as_str()),
        ) {
            (Ok(name), Ok(value)) => {
                builder = builder.header(name, value);
            }
            _ => {
                tracing::warn!(header_name = %k, "Skipping invalid response header");
            }
        }
    }

    match builder.body(Body::from_stream(stream)) {
        Ok(resp) => resp.into_response(),
        Err(err) => {
            let error_id = generate_error_id();
            tracing::error!(
                error = ?err,
                error_id = %error_id,
                "Failed to build streaming response"
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(middleware::error_body(
                    "INTERNAL_ERROR",
                    "Internal Server Error",
                    Some(&error_id),
                )),
            )
                .into_response()
        }
    }
}

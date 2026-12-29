//! POST /v1/messages (stream:true) → SSE → mpsc<AssistantMessageEvent>.
//! The receiver dropping aborts the upstream: every send error returns,
//! which drops the reqwest response mid-body and closes the connection.
use crate::PROVIDER_ID;
use crate::errors::{USAGE_LIMIT_REACHED, classify};
use crate::limits::{is_usage_limit, limit_details};
use crate::sse::{
    PartialState, build_partial, handle_sse_event, synthetic_error_event,
    synthetic_error_event_from_state,
};
use futures::StreamExt;
use llm_router::chat::speed::StandardFallback;
use llm_router::provider_scaffold::sse_transport::{
    CloseFraming, StreamEnd, TailFlush, append_utf8_chunk, classify_stream_end, drain_sse_blocks,
    error_chain, tail_frame_is_partial, truncated_stream_error,
};
use llm_router::types::events::{AssistantMessageEvent, ErrorDetails, ErrorKind};
use serde_json::Value;
use tokio::sync::mpsc;

pub struct UpstreamArgs {
    pub api_url: String,
    /// Router conversation identity; only correlates the log lines below.
    pub session_id: Option<String>,
    pub model: String,
    pub body: Value,
    pub headers: Vec<(&'static str, String)>,
    /// Report-and-continue notices for the final message (spec § stream contract).
    pub warnings: Vec<String>,
    /// For a fast-mode request: the same body without `speed`, sent once if
    /// the upstream refuses fast mode (its own rate limit, or the account or
    /// model not allowed it) so the turn still runs, at standard speed.
    pub standard_fallback: Option<StandardFallback>,
}

pub fn spawn_upstream(
    client: reqwest::Client,
    args: UpstreamArgs,
) -> mpsc::Receiver<AssistantMessageEvent> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        // Race the call against receiver-side closure: send errors alone only
        // observe a dropped receiver at the next send, so a silent upstream
        // (parked in a chunk read, nothing to send) would otherwise keep the
        // HTTP stream — and billed generation — alive until the next frame or
        // the read timeout. This makes the module contract above immediate.
        let closed = tx.clone();
        tokio::select! {
            _ = run_upstream(client, args, tx) => {}
            _ = closed.closed() => {}
        }
    });
    rx
}

/// Drain complete `\n\n`-delimited SSE blocks from `text`, decoding each
/// through this provider's SSE state machine. Returns true when a terminal
/// event was forwarded.
async fn drain_blocks(
    text: &mut String,
    state: &mut PartialState,
    session_id: Option<&str>,
    model: &str,
    tx: &mpsc::Sender<AssistantMessageEvent>,
) -> bool {
    drain_sse_blocks(text, tx, &mut |block: &str| {
        let events = handle_sse_event(block, state, model);
        // The per-session counter for binding breaks: warnings never reach
        // the session JSONL, so the worker log is the record (grep the
        // reason, e.g. `prefix_binding_mismatch`). Logged as the array
        // arrives, so aborted and errored responses count too.
        if std::mem::take(&mut state.transformations_unlogged) {
            let entries = Value::Array(state.input_transformations.clone());
            tracing::warn!(
                session_id = %session_id.unwrap_or("-"),
                model = %model,
                %entries,
                "anthropic dropped replayed thinking blocks"
            );
        }
        events
    })
    .await
}

/// The error frame for a refused request. A usage limit is `rate_limited`
/// and carries its details so the router does not retry it. A body that names
/// another reason, an empty balance or a bad key, is none: waiting does not
/// help there, however long the answer asks for it.
fn failure_event(
    status: reqwest::StatusCode,
    details: Option<ErrorDetails>,
    text: String,
    model: &str,
) -> AssistantMessageEvent {
    let kind = classify(Some(status.as_u16()), &text);
    let details = details.filter(|_| kind == ErrorKind::RateLimited);
    let msg = if details.is_some() {
        usage_limit_message(&text)
    } else if text.is_empty() {
        format!("anthropic http {status}")
    } else {
        text
    };
    let mut event = synthetic_error_event(&msg, model, kind);
    if let AssistantMessageEvent::Error { error } = &mut event {
        error.error_details = details;
    }
    event
}

/// What a person reads when the usage limit is reached: that, then
/// Anthropic's own reason in parentheses when it gave one.
fn usage_limit_message(body: &str) -> String {
    let reason = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.pointer("/error/message")?.as_str().map(str::to_owned))
        .filter(|reason| !reason.is_empty());
    match reason {
        Some(reason) => format!("{USAGE_LIMIT_REACHED} ({reason})"),
        None => USAGE_LIMIT_REACHED.to_string(),
    }
}

async fn run_upstream(
    client: reqwest::Client,
    args: UpstreamArgs,
    tx: mpsc::Sender<AssistantMessageEvent>,
) {
    let mut args = args;
    let post = |body: &Value, headers: &[(&'static str, String)]| {
        let mut req = client.post(&args.api_url);
        for (name, value) in headers {
            req = req.header(*name, value);
        }
        req.json(body).send()
    };
    let fetch_failed = |e: reqwest::Error| {
        synthetic_error_event(
            &format!("anthropic fetch failed: {}", error_chain(&e)),
            &args.model,
            ErrorKind::Transient,
        )
    };
    let mut resp = match post(&args.body, &args.headers).await {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(fetch_failed(e)).await;
            return;
        }
    };

    let mut status = resp.status();
    let mut refused = None;
    if !status.is_success()
        && let Some(fallback) = &args.standard_fallback
    {
        // Headers first: reading the body consumes the response.
        let details = limit_details(status.as_u16(), resp.headers(), crate::now_ms());
        let plan_used_up = is_usage_limit(status.as_u16(), resp.headers());
        let text = resp.text().await.unwrap_or_default();
        // A usage limit is not about the speed: it is not retried at standard
        // speed, as in provider-claude-code. A long pause alone may be: fast
        // mode has a rate limit of its own.
        let reason =
            llm_router::chat::speed::refused_fast(status.as_u16(), &text).filter(|_| !plan_used_up);
        match reason {
            Some(reason) => {
                tracing::warn!(
                    session_id = %args.session_id.as_deref().unwrap_or("-"),
                    model = %args.model,
                    %status,
                    upstream = %reason_text(&text),
                    "anthropic refused fast mode; retrying at standard speed"
                );
                refused = Some(llm_router::chat::speed::fallback_warning(
                    &fallback.speed,
                    &args.model,
                    reason,
                ));
                let headers = fallback.headers.as_deref().unwrap_or(&args.headers);
                resp = match post(&fallback.body, headers).await {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = tx.send(fetch_failed(e)).await;
                        return;
                    }
                };
                status = resp.status();
            }
            None => {
                let event = failure_event(status, details, text, &args.model);
                let _ = tx.send(event).await;
                return;
            }
        }
    }
    args.warnings.extend(refused);

    if !status.is_success() {
        let details = limit_details(status.as_u16(), resp.headers(), crate::now_ms());
        let text = resp.text().await.unwrap_or_default();
        let event = failure_event(status, details, text, &args.model);
        let _ = tx.send(event).await;
        return;
    }

    let sid = args.session_id.as_deref();
    let mut state = PartialState::new(args.warnings);
    if tx
        .send(AssistantMessageEvent::Start {
            partial: build_partial(&state, &args.model),
        })
        .await
        .is_err()
    {
        return;
    }

    let mut stream = resp.bytes_stream();
    let mut text = String::new();
    let mut byte_buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = tx
                    .send(synthetic_error_event_from_state(
                        &state,
                        &format!("stream read failed: {e}"),
                        &args.model,
                        ErrorKind::Transient,
                    ))
                    .await;
                return;
            }
        };
        append_utf8_chunk(&mut byte_buf, &mut text, &chunk);
        if drain_blocks(&mut text, &mut state, sid, &args.model, &tx).await {
            return;
        }
    }
    // Flush any trailing bytes as UTF-8 (may be an incomplete SSE block).
    if !byte_buf.is_empty() {
        text.push_str(&String::from_utf8_lossy(&byte_buf));
        byte_buf.clear();
    }
    // A final block missing only its blank line still decodes; a cut frame is reported.
    let tail = if tail_frame_is_partial(&text) {
        TailFlush::Partial {
            bytes: text.trim().len(),
        }
    } else if text.trim().is_empty() {
        TailFlush::Clean
    } else {
        let remainder = std::mem::take(&mut text);
        if drain_blocks(&mut (remainder + "\n\n"), &mut state, sid, &args.model, &tx).await {
            return;
        }
        TailFlush::Clean
    };

    // Messages always ends with message_stop, so close framing is never accepted.
    let event = match classify_stream_end(&state, tail, CloseFraming::Rejected) {
        StreamEnd::Complete => AssistantMessageEvent::Done {
            message: build_partial(&state, &args.model),
        },
        StreamEnd::Truncated(truncation) => {
            truncated_stream_error(build_partial(&state, &args.model), PROVIDER_ID, truncation)
        }
    };
    let _ = tx.send(event).await;
}

/// The upstream's own words for a refused fast request, for the log line:
/// the error message when the body is the usual JSON envelope, else the
/// first 300 characters.
fn reason_text(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("detail"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.chars().take(300).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// One-shot HTTP stub: accepts a single connection, consumes the request
    /// head, writes `response` verbatim, closes (read-until-close framing).
    async fn stub(response: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 65536];
                let _ = sock.read(&mut buf).await;
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        format!("http://{addr}/v1/messages")
    }

    fn args(api_url: String) -> UpstreamArgs {
        UpstreamArgs {
            api_url,
            session_id: None,
            model: "claude-test".into(),
            body: serde_json::json!({ "stream": true }),
            headers: vec![("x-api-key", "sk-test".into())],
            warnings: vec![],
            standard_fallback: None,
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_redirect_is_not_followed_so_the_key_stays_home() {
        let elsewhere = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = elsewhere.local_addr().unwrap().port();
        let url = stub(
            format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: http://localhost:{port}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .leak(),
        )
        .await;
        let rx = spawn_upstream(crate::register::http_client(), args(url));
        let followed =
            tokio::time::timeout(std::time::Duration::from_millis(500), elsewhere.accept()).await;
        assert!(followed.is_err(), "the redirect target was contacted");
        let events = drain(rx).await;
        assert!(format!("{events:?}").contains("http 307"), "{events:?}");
    }

    /// Sequential HTTP stub: answers one connection per response, in order,
    /// recording each request body.
    async fn stub_seq(
        responses: Vec<&'static str>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = bodies.clone();
        tokio::spawn(async move {
            for response in responses {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let mut raw = Vec::new();
                let mut buf = [0u8; 65536];
                loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some(head_end) = text.find("\r\n\r\n") {
                        let len = text[..head_end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if raw.len() >= head_end + 4 + len || n == 0 {
                            let body = &text[head_end + 4..];
                            seen.lock()
                                .unwrap()
                                .push(serde_json::from_str(body).unwrap_or(Value::Null));
                            break;
                        }
                    } else if n == 0 {
                        break;
                    }
                }
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        (format!("http://{addr}/v1/messages"), bodies)
    }

    fn fast_args(api_url: String) -> UpstreamArgs {
        let mut a = args(api_url);
        a.body = serde_json::json!({ "stream": true, "speed": "fast" });
        a.standard_fallback = StandardFallback::without(&a.body, "speed", "fast");
        a
    }

    const RATE_LIMITED: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"fast mode rate limit\"}}";
    const BAD_REQUEST: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"messages: at least one message is required\"}}";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_fast_request_retries_once_at_standard_speed() {
        let (url, bodies) = stub_seq(vec![RATE_LIMITED, HAPPY]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done, got {events:?}");
        };
        let warnings = message.warnings.clone().unwrap_or_default();
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("retried at standard speed")),
            "{warnings:?}"
        );
        let bodies = bodies.lock().unwrap();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0]["speed"], "fast");
        assert!(bodies[1].get("speed").is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_standard_retry_sends_its_own_headers() {
        // Records each request's anthropic-beta header.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let betas = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = betas.clone();
        tokio::spawn(async move {
            for response in [RATE_LIMITED, HAPPY] {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                seen.lock().unwrap().push(
                    head.lines()
                        .find_map(|l| l.strip_prefix("anthropic-beta: ").map(str::to_owned)),
                );
                let _ = sock.write_all(response.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });
        let mut a = fast_args(format!("http://{addr}/v1/messages"));
        a.headers
            .push(("anthropic-beta", "fast-mode-2026-02-01".into()));
        a.standard_fallback = a
            .standard_fallback
            .map(|f| f.with_headers(vec![("x-api-key", "sk-test".into())]));
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        assert!(
            matches!(events.last(), Some(AssistantMessageEvent::Done { .. })),
            "{events:?}"
        );
        let betas = betas.lock().unwrap();
        assert_eq!(betas[0].as_deref(), Some("fast-mode-2026-02-01"));
        assert_eq!(betas[1], None, "the retry dropped the preview beta");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unrelated_error_on_a_fast_request_is_not_retried() {
        let (url, bodies) = stub_seq(vec![BAD_REQUEST, HAPPY]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        assert!(
            matches!(events.as_slice(), [AssistantMessageEvent::Error { .. }]),
            "{events:?}"
        );
        assert_eq!(bodies.lock().unwrap().len(), 1);
    }

    /// A subscription account's usage limit, as a gateway forwards it:
    /// Anthropic's 429 with the unified headers saying `rejected`.
    const USAGE_LIMIT: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nanthropic-ratelimit-unified-status: rejected\r\nanthropic-ratelimit-unified-representative-claim: five_hour\r\nanthropic-ratelimit-unified-reset: 1800000000\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"This request would exceed your account's rate limit. Please try again later.\"}}";
    /// A busy 429: the unified status still allows requests.
    const BUSY_WITH_UNIFIED: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nanthropic-ratelimit-unified-status: allowed_warning\r\nanthropic-ratelimit-unified-reset: 1800000000\r\nretry-after: 5\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Number of request tokens has exceeded your per-minute rate limit\"}}";

    fn the_error(
        events: &[AssistantMessageEvent],
    ) -> &llm_router::types::messages::AssistantMessage {
        match events {
            [AssistantMessageEvent::Error { error }] => error,
            other => panic!("want one error frame, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_usage_limit_429_is_rate_limited_with_its_details() {
        let events = drain(spawn_upstream(
            reqwest::Client::new(),
            args(stub(USAGE_LIMIT).await),
        ))
        .await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        assert_eq!(
            error.error_details,
            Some(ErrorDetails::usage_limit(
                Some(llm_router::types::events::UsageWindow::FiveHour),
                Some(1_800_000_000_000)
            ))
        );
        let message = error.error_message.as_deref().unwrap_or_default();
        assert!(message.starts_with(USAGE_LIMIT_REACHED), "{message}");
        assert!(
            message.contains("exceed your account's rate limit"),
            "{message}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_ordinary_429_has_no_usage_limit_details() {
        for response in [RATE_LIMITED, BUSY_WITH_UNIFIED] {
            let events = drain(spawn_upstream(
                reqwest::Client::new(),
                args(stub(response).await),
            ))
            .await;
            let error = the_error(&events);
            assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
            assert_eq!(error.error_details, None, "{response}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_usage_limit_on_a_fast_request_is_not_retried_at_standard_speed() {
        let (url, bodies) = stub_seq(vec![USAGE_LIMIT, HAPPY]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        assert!(error.error_details.as_ref().is_some_and(|d| d.usage_limit));
        assert_eq!(bodies.lock().unwrap().len(), 1);
    }

    /// A gateway with no account left.
    const NONE_LEFT: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nretry-after: 3600\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"All credentials are cooling down\"}}";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_gateway_with_no_account_left_is_a_usage_limit_with_its_time() {
        let before = crate::now_ms() as u64;
        let events = drain(spawn_upstream(
            reqwest::Client::new(),
            args(stub(NONE_LEFT).await),
        ))
        .await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        let details = error.error_details.as_ref().unwrap();
        assert!(details.usage_limit);
        let back_at = details.resets_at_ms.unwrap();
        assert!(back_at >= before + 3_600_000, "{back_at}");
    }

    #[test]
    fn a_long_pause_makes_no_limit_of_another_reason() {
        for (reason, kind) in [
            ("rate_limit_error", ErrorKind::RateLimited),
            ("billing_error", ErrorKind::Permanent),
            ("invalid_request_error", ErrorKind::Permanent),
            ("authentication_error", ErrorKind::AuthExpired),
        ] {
            let body = format!(r#"{{"error":{{"type":"{reason}","message":"x"}}}}"#);
            let asked = Some(ErrorDetails::usage_limit(None, Some(1)));
            let status = reqwest::StatusCode::TOO_MANY_REQUESTS;
            let event = failure_event(status, asked, body, "m");
            let error = the_error(std::slice::from_ref(&event));
            assert_eq!(error.error_kind, Some(kind), "{reason}");
            let is_limit = kind == ErrorKind::RateLimited;
            assert_eq!(error.error_details.is_some(), is_limit, "{reason}");
        }
    }

    /// The plan is used up at any speed, also when the answer names a pause.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_used_up_plan_with_a_long_pause_is_not_retried_at_standard_speed() {
        let limit = USAGE_LIMIT.replace("connection:", "retry-after: 3600\r\nconnection:");
        let (url, bodies) = stub_seq(vec![Box::leak(limit.into_boxed_str()), HAPPY]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        assert!(the_error(&events).error_details.is_some());
        assert_eq!(bodies.lock().unwrap().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_pause_of_fast_mode_still_goes_on_at_standard_speed() {
        let (url, bodies) = stub_seq(vec![NONE_LEFT, HAPPY]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        assert!(
            matches!(events.last(), Some(AssistantMessageEvent::Done { .. })),
            "{events:?}"
        );
        assert_eq!(bodies.lock().unwrap().len(), 2);
    }

    const FAST_NOT_ALLOWED: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"speed: fast mode is not available for this account\"}}";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_usage_limit_on_the_standard_retry_keeps_its_details() {
        let (url, bodies) = stub_seq(vec![FAST_NOT_ALLOWED, USAGE_LIMIT]).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        assert!(error.error_details.as_ref().is_some_and(|d| d.usage_limit));
        assert_eq!(bodies.lock().unwrap().len(), 2);
    }

    async fn drain(mut rx: mpsc::Receiver<AssistantMessageEvent>) -> Vec<AssistantMessageEvent> {
        let mut out = Vec::new();
        while let Some(ev) = rx.recv().await {
            out.push(ev);
        }
        out
    }

    const HAPPY: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    const TRUNCATED: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn builder_error_surfaces_its_source_not_just_builder_error() {
        // A header value with a newline is an invalid HeaderValue → reqwest
        // raises a builder error before connecting. The frame must name the
        // cause, not stop at the opaque "builder error".
        let mut a = args("http://127.0.0.1:1/v1/messages".into());
        a.headers = vec![("x-api-key", "sk-bad\ninjected".into())];
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        assert_eq!(events.len(), 1);
        match &events[0] {
            AssistantMessageEvent::Error { error } => {
                let msg = error.error_message.as_deref().unwrap_or_default();
                assert!(msg.starts_with("anthropic fetch failed: "), "got {msg:?}");
                assert_ne!(
                    msg, "anthropic fetch failed: builder error",
                    "source dropped"
                );
                assert!(msg.matches(':').count() >= 2, "no source segment: {msg:?}");
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[test]
    fn utf8_split_across_chunks_is_preserved() {
        let emoji = "Hello 🌍";
        let bytes = emoji.as_bytes();
        let split = "Hello ".len() + 1; // split inside the 4-byte emoji
        let mut byte_buf = Vec::new();
        let mut text = String::new();
        append_utf8_chunk(&mut byte_buf, &mut text, &bytes[..split]);
        assert_eq!(text, "Hello ");
        append_utf8_chunk(&mut byte_buf, &mut text, &bytes[split..]);
        assert_eq!(text, emoji);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn happy_stream_yields_start_through_done() {
        let url = stub(HAPPY).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert!(matches!(
            events.first(),
            Some(AssistantMessageEvent::Start { .. })
        ));
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert_eq!(message.usage.as_ref().unwrap().input, Some(12));
                assert_eq!(message.usage.as_ref().unwrap().output, Some(2));
            }
            other => panic!("want done, got {other:?}"),
        }
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn truncated_stream_yields_error_not_done() {
        let url = stub(TRUNCATED).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        match events.last() {
            Some(AssistantMessageEvent::Error { error }) => {
                assert_eq!(error.error_kind, Some(ErrorKind::Transient));
                let message = error.error_message.as_deref().unwrap_or_default();
                assert!(message.contains("stream truncated"), "{message}");
                assert!(message.contains("reason=no_terminator"), "{message}");
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn http_401_yields_auth_expired_error_frame() {
        let url = stub(
            "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"invalid x-api-key\"}}",
        )
        .await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert_eq!(events.len(), 1);
        match &events[0] {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_kind, Some(ErrorKind::AuthExpired));
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn connect_failure_yields_transient_error_frame() {
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/v1/messages", l.local_addr().unwrap())
        };
        let events = drain(spawn_upstream(reqwest::Client::new(), args(dead))).await;
        assert_eq!(events.len(), 1);
        match &events[0] {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_kind, Some(ErrorKind::Transient));
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    const TRUNCATED_MID_ARGUMENTS: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Listing\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"shell__fs__ls\",\"input\":{}}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"/tm\"}}\n\n";

    const TRUNCATED_MID_FRAME: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\" wor";

    const FINAL_BLOCK_WITHOUT_BLANK_LINE: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3}}}\n\nevent: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello\"}}\n\nevent: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}";

    fn single_terminal_error(
        events: &[AssistantMessageEvent],
    ) -> &llm_router::types::messages::AssistantMessage {
        assert_eq!(
            events.iter().filter(|e| e.is_terminal()).count(),
            1,
            "{events:?}"
        );
        match events.last() {
            Some(AssistantMessageEvent::Error { error }) => error,
            other => panic!("want error, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stream_cut_inside_function_call_arguments_ends_as_one_error() {
        let url = stub(TRUNCATED_MID_ARGUMENTS).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        let error = single_terminal_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::Transient));
        let message = error.error_message.as_deref().unwrap_or_default();
        assert!(message.contains("stream truncated"), "{message}");
        assert!(message.contains("reason=open_function_call"), "{message}");
        assert!(error.content.iter().any(
            |b| matches!(b, llm_router::types::content::ContentBlock::Text { text } if text == "Listing")
        ));
        let call = error.content.iter().find_map(|b| match b {
            llm_router::types::content::ContentBlock::FunctionCall { arguments, .. } => {
                Some(arguments)
            }
            _ => None,
        });
        let arguments = call.expect("function call block kept as evidence");
        assert!(
            arguments.get("_partial").is_some() || arguments.get("_raw").is_some(),
            "arguments must be marked degraded: {arguments}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stream_cut_inside_an_event_frame_ends_as_one_error() {
        let url = stub(TRUNCATED_MID_FRAME).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        let error = single_terminal_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::Transient));
        let message = error.error_message.as_deref().unwrap_or_default();
        assert!(message.contains("reason=partial_frame"), "{message}");
        assert!(error.content.iter().any(
            |b| matches!(b, llm_router::types::content::ContentBlock::Text { text } if text == "Hello")
        ));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn empty_stream_ends_as_one_error_not_an_empty_done() {
        let url =
            stub("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n")
                .await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        let error = single_terminal_error(&events);
        let message = error.error_message.as_deref().unwrap_or_default();
        assert!(message.contains("reason=empty"), "{message}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn final_block_without_blank_line_still_completes() {
        let url = stub(FINAL_BLOCK_WITHOUT_BLANK_LINE).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert_eq!(message.native_stop_reason.as_deref(), Some("end_turn"));
            }
            other => panic!("want done, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn warnings_arrive_on_the_final_message() {
        let url = stub(HAPPY).await;
        let mut a = args(url);
        a.warnings = vec!["a test warning".into()];
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert_eq!(
                    message.warnings.as_deref(),
                    Some(&["a test warning".to_string()][..])
                );
            }
            other => panic!("want done, got {other:?}"),
        }
    }

    /// A start carrying drop A, a delta re-sending A, a delta replacing it
    /// with B, then the body closes without `message_stop`.
    const DROPPED_THEN_CUT: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3},\"input_transformations\":[{\"type\":\"thinking_dropped\",\"path\":\"messages.1.content.0\",\"reason\":\"prefix_binding_mismatch\"}]}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{},\"input_transformations\":[{\"type\":\"thinking_dropped\",\"path\":\"messages.1.content.0\",\"reason\":\"prefix_binding_mismatch\"}]}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{},\"input_transformations\":[{\"type\":\"thinking_dropped\",\"path\":\"messages.3.content.0\",\"reason\":\"model_binding_mismatch\"}]}\n\n";

    /// `io::Write` into a shared buffer, to read the worker log back.
    #[derive(Clone, Default)]
    struct LogBuf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for LogBuf {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // current_thread: the thread-local subscriber must see the spawned task.
    async fn log_of(response: &'static str, sid: &str) -> String {
        let buf = LogBuf::default();
        let writer = buf.clone();
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || writer.clone())
                .with_ansi(false)
                .finish(),
        );
        let mut a = args(stub(response).await);
        a.session_id = Some(sid.into());
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        assert!(matches!(
            events.last(),
            Some(AssistantMessageEvent::Error { .. })
        ));

        String::from_utf8(buf.0.lock().unwrap().clone()).unwrap() // edition 2021: the lock guard temp must drop before `buf`
    }

    #[tokio::test]
    async fn dropped_thinking_logs_per_new_array_even_on_a_cut_stream() {
        let log = log_of(DROPPED_THEN_CUT, "sess-1").await;
        let lines: Vec<&str> = log
            .lines()
            .filter(|l| l.contains("anthropic dropped replayed thinking blocks"))
            .collect();
        // the re-sent A logs nothing; B, a different array, logs again
        assert_eq!(lines.len(), 2, "{log}");
        for line in &lines {
            assert!(line.contains("session_id=sess-1"), "{line}");
            assert!(line.contains("model=claude-test"), "{line}");
        }
        assert!(lines[0].contains("prefix_binding_mismatch"), "{log}");
        assert!(lines[1].contains("model_binding_mismatch"), "{log}");
    }

    const DROPPED_THEN_ERROR: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3},\"input_transformations\":[{\"type\":\"thinking_dropped\",\"path\":\"messages.1.content.0\",\"reason\":\"prefix_binding_mismatch\"}]}}\n\nevent: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"invalid_request_error\",\"message\":\"boom\"}}\n\n";

    /// A response cut by a mid-stream `error` frame still logs its drops:
    /// the log fires when the array arrives, not at the normal stream end.
    #[tokio::test]
    async fn dropped_thinking_logs_before_a_mid_stream_error() {
        let log = log_of(DROPPED_THEN_ERROR, "sess-2").await;
        let lines = log
            .lines()
            .filter(|l| l.contains("prefix_binding_mismatch"))
            .count();
        assert_eq!(lines, 1, "{log}");
    }
}

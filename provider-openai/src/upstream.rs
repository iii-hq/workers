//! POST an OpenAI Responses or Chat Completions stream → SSE →
//! mpsc<AssistantMessageEvent>.
//! The receiver dropping aborts the upstream: every send error returns,
//! which drops the reqwest response mid-body and closes the connection.
use crate::PROVIDER_ID;
use crate::errors::{USAGE_LIMIT_REACHED, classify, usage_limit_details};
use crate::sse::{PartialState, build_final, build_partial, handle_chunk, synthetic_error_event};
use futures::StreamExt;
use llm_router::chat::speed::{FastRequest, StandardFallback, fallback_warning, refused_fast};
use llm_router::provider_scaffold::sse_transport::{
    CloseFraming, StreamEnd, TailFlush, append_utf8_chunk, classify_stream_end, drain_sse_blocks,
    error_chain, flush_tail, truncated_stream_error,
};
use llm_router::types::events::{AssistantMessageEvent, ErrorDetails, ErrorKind};
use serde_json::Value;
use tokio::sync::mpsc;

pub struct UpstreamArgs {
    pub api_url: String,
    pub model: String,
    pub body: Value,
    pub headers: Vec<(&'static str, String)>,
    /// Report-and-continue notices for the final message (spec § stream contract).
    pub warnings: Vec<String>,
    /// Set when the body asks for fast mode (`service_tier: priority`).
    pub fast: Option<FastRequest>,
    /// The same body without `service_tier`, sent once if the upstream
    /// rejects the tier itself. Unlike Anthropic, OpenAI's fast and standard
    /// traffic share one rate limit, so a 429 is not retried here.
    pub standard_fallback: Option<StandardFallback>,
    /// The body holds a recording: an error, or a line in the log, then says
    /// what failed in our words, since the upstream's could quote it.
    pub holds_audio: bool,
}

pub fn spawn_upstream(
    client: reqwest::Client,
    args: UpstreamArgs,
) -> mpsc::Receiver<AssistantMessageEvent> {
    let holds_audio = args.holds_audio;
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
    if holds_audio { in_our_words(rx) } else { rx }
}

/// `events` with every error reworded by [`crate::audio::in_our_words`]. The
/// returned receiver dropping drops `events`, which aborts the upstream.
fn in_our_words(
    mut events: mpsc::Receiver<AssistantMessageEvent>,
) -> mpsc::Receiver<AssistantMessageEvent> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        loop {
            let event = tokio::select! {
                event = events.recv() => event,
                _ = tx.closed() => return,
            };
            let Some(event) = event else { return };
            if tx.send(crate::audio::in_our_words(event)).await.is_err() {
                return;
            }
        }
    });
    rx
}

/// Last `data: ` payload in an SSE block, if any.
fn data_line(block: &str) -> Option<&str> {
    block
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .next_back()
}

/// The error frame for a refused request. A usage limit is `rate_limited`
/// and carries its details so the router does not retry it.
fn failure_event(
    status: reqwest::StatusCode,
    details: Option<ErrorDetails>,
    text: String,
    model: &str,
) -> AssistantMessageEvent {
    let kind = if details.is_some() {
        ErrorKind::RateLimited
    } else {
        classify(Some(status.as_u16()), &text)
    };
    let msg = if details.is_some() {
        usage_limit_message(&text)
    } else if text.is_empty() {
        format!("openai http {status}")
    } else {
        text
    };
    let mut event = synthetic_error_event(&msg, model, kind);
    if let AssistantMessageEvent::Error { error } = &mut event {
        error.error_details = details;
    }
    event
}

/// What a person reads when the usage limit is reached: that, then OpenAI's
/// own reason in parentheses when it gave one.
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
    let post = |body: &Value| {
        let mut req = client.post(&args.api_url);
        for (name, value) in &args.headers {
            req = req.header(*name, value);
        }
        req.json(body).send()
    };
    let fetch_failed = |e: reqwest::Error| {
        synthetic_error_event(
            &format!("openai fetch failed: {}", error_chain(&e)),
            &args.model,
            ErrorKind::Transient,
        )
    };
    let resp = match post(&args.body).await {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(fetch_failed(e)).await;
            return;
        }
    };

    // A rejected priority tier runs once more at standard. Reading the body
    // consumes the response, so a failure is held as (status, text).
    let settled = if resp.status().is_success() {
        Ok(resp)
    } else {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let reason = refused_fast(status.as_u16(), &text).filter(|_| status.as_u16() != 429);
        match (args.standard_fallback.take(), reason) {
            (Some(fallback), Some(reason)) => {
                let upstream = if args.holds_audio {
                    reason.to_string()
                } else {
                    reason_text(&text)
                };
                tracing::warn!(
                    model = %args.model,
                    %status,
                    %upstream,
                    "openai refused the priority tier; retrying at standard"
                );
                args.warnings
                    .push(fallback_warning(&fallback.speed, &args.model, reason));
                args.fast = None;
                match post(&fallback.body).await {
                    Ok(r) if r.status().is_success() => Ok(r),
                    Ok(r) => {
                        let status = r.status();
                        Err((status, r.text().await.unwrap_or_default()))
                    }
                    Err(e) => {
                        let _ = tx.send(fetch_failed(e)).await;
                        return;
                    }
                }
            }
            _ => Err((status, text)),
        }
    };
    let resp = match settled {
        Ok(resp) => resp,
        Err((status, text)) => {
            // The ChatGPT backend sends its usage limit as a 429.
            let details = (status.as_u16() == 429)
                .then(|| usage_limit_details(&text, crate::now_ms()))
                .flatten();
            let event = failure_event(status, details, text, &args.model);
            let _ = tx.send(event).await;
            return;
        }
    };

    let mut state = PartialState::new(args.warnings).with_fast(args.fast);
    if tx
        .send(AssistantMessageEvent::Start {
            partial: build_partial(&state, &args.model),
        })
        .await
        .is_err()
    {
        return; // receiver gone before the first frame
    }

    let mut stream = resp.bytes_stream();
    let mut buf = String::new();
    // Cross-chunk UTF-8 buffering: network chunks split multibyte
    // codepoints, and a per-chunk lossy conversion corrupts them to U+FFFD.
    let mut byte_buf = Vec::new();
    // Block decoder: [DONE] closes the stream (Stop + Done, Done terminal);
    // anything else parses and runs the chunk state machine.
    let decode =
        |data_block: &str, state: &mut PartialState, model: &str| -> Vec<AssistantMessageEvent> {
            let Some(data) = data_line(data_block) else {
                return vec![];
            };
            if data == "[DONE]" {
                return vec![
                    AssistantMessageEvent::Stop {
                        stop_reason: state.stop_reason(),
                        error_message: None,
                        error_kind: None,
                    },
                    AssistantMessageEvent::Done {
                        message: build_final(state, model),
                    },
                ];
            }
            let Ok(parsed) = serde_json::from_str::<Value>(data) else {
                return vec![];
            };
            handle_chunk(&parsed, state, model)
        };
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = tx
                    .send(AssistantMessageEvent::error(
                        build_partial(&state, &args.model),
                        ErrorKind::Transient,
                        format!("stream read failed: {e}"),
                    ))
                    .await;
                return;
            }
        };
        append_utf8_chunk(&mut byte_buf, &mut buf, &chunk);
        if drain_sse_blocks(&mut buf, &tx, &mut |block: &str| {
            decode(block, &mut state, &args.model)
        })
        .await
        {
            return; // terminal forwarded, or receiver dropped → abort upstream
        }
    }
    // Body closed: one terminal frame, decided by the shared end-of-stream policy.
    let tail = flush_tail(&mut buf, &tx, &mut |block: &str| {
        decode(block, &mut state, &args.model)
    })
    .await;
    if tail == TailFlush::Terminal {
        return;
    }
    let event = match classify_stream_end(&state, tail, CloseFraming::Accepted) {
        StreamEnd::Complete => AssistantMessageEvent::Done {
            message: build_final(&state, &args.model),
        },
        StreamEnd::Truncated(truncation) => {
            truncated_stream_error(build_final(&state, &args.model), PROVIDER_ID, truncation)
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
        format!("http://{addr}/v1/chat/completions")
    }

    fn args(api_url: String) -> UpstreamArgs {
        UpstreamArgs {
            api_url,
            model: "gpt-test".into(),
            body: serde_json::json!({ "stream": true }),
            headers: vec![("authorization", "Bearer sk-test".into())],
            warnings: vec![],
            fast: None,
            standard_fallback: None,
            holds_audio: false,
        }
    }

    /// Sequential HTTP stub: answers one connection per response, in order,
    /// recording each request body.
    async fn stub_seq(
        responses: Vec<&'static str>,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Value>>>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
        (format!("http://{addr}/v1/responses"), bodies)
    }

    fn fast_args(api_url: String) -> UpstreamArgs {
        let body = serde_json::json!({ "stream": true, "service_tier": "priority" });
        UpstreamArgs {
            standard_fallback: StandardFallback::without(&body, "service_tier", "fast"),
            fast: Some(FastRequest::new(None)),
            body,
            ..args(api_url)
        }
    }

    const TIER_REJECTED: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Invalid value for service_tier\",\"type\":\"invalid_request_error\"}}";
    const RATE_LIMITED: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Rate limit reached\",\"type\":\"rate_limit_error\"}}";
    const OK_COMPLETED: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":3,\"output_tokens\":1}}}\n\n";

    async fn collect(rx: mpsc::Receiver<AssistantMessageEvent>) -> Vec<AssistantMessageEvent> {
        let mut rx = rx;
        let mut out = Vec::new();
        while let Some(ev) = rx.recv().await {
            out.push(ev);
        }
        out
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rejected_priority_tier_retries_once_at_standard() {
        let (url, bodies) = stub_seq(vec![TIER_REJECTED, OK_COMPLETED]).await;
        let events = collect(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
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
        assert_eq!(bodies[0]["service_tier"], "priority");
        assert!(bodies[1].get("service_tier").is_none());
    }

    /// A ChatGPT subscription's usage limit, as a gateway forwards it.
    const USAGE_LIMIT: &str = "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"type\":\"usage_limit_reached\",\"message\":\"The usage limit has been reached\",\"plan_type\":\"plus\",\"resets_at\":1800000000,\"resets_in_seconds\":3600}}";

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
        let events = collect(spawn_upstream(
            reqwest::Client::new(),
            args(stub(USAGE_LIMIT).await),
        ))
        .await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        assert_eq!(
            error.error_details,
            Some(ErrorDetails::usage_limit(None, Some(1_800_000_000_000)))
        );
        let message = error.error_message.as_deref().unwrap_or_default();
        assert_eq!(
            message,
            format!("{USAGE_LIMIT_REACHED} (The usage limit has been reached)")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_usage_limit_on_the_standard_retry_keeps_its_details() {
        let (url, bodies) = stub_seq(vec![TIER_REJECTED, USAGE_LIMIT]).await;
        let events = collect(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        let error = the_error(&events);
        assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
        assert_eq!(
            error.error_details,
            Some(ErrorDetails::usage_limit(None, Some(1_800_000_000_000)))
        );
        assert_eq!(bodies.lock().unwrap().len(), 2);
    }

    /// The usage-limit body on a status other than 429.
    const USAGE_LIMIT_BODY_ON_400: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"type\":\"usage_limit_reached\",\"message\":\"x\",\"resets_at\":1800000000}}";

    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_429_is_read_as_a_usage_limit() {
        for (response, kind) in [
            (RATE_LIMITED, ErrorKind::RateLimited),
            (USAGE_LIMIT_BODY_ON_400, ErrorKind::Permanent),
        ] {
            let events = collect(spawn_upstream(
                reqwest::Client::new(),
                args(stub(response).await),
            ))
            .await;
            let error = the_error(&events);
            assert_eq!(error.error_kind, Some(kind), "{response}");
            assert_eq!(error.error_details, None, "{response}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_429_is_not_retried_because_the_limit_is_shared() {
        let (url, bodies) = stub_seq(vec![RATE_LIMITED, OK_COMPLETED]).await;
        let events = collect(spawn_upstream(reqwest::Client::new(), fast_args(url))).await;
        assert!(
            matches!(events.as_slice(), [AssistantMessageEvent::Error { .. }]),
            "{events:?}"
        );
        assert_eq!(bodies.lock().unwrap().len(), 1);
    }

    /// Every way an upstream can name the recording it was sent, `c2VjcmV0`.
    const QUOTED_ON_400: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Invalid audio_url 'data:audio/wav;base64,c2VjcmV0'\",\"type\":\"invalid_request_error\",\"code\":\"audio_too_large\"}}";
    const QUOTED_IN_STREAM: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"type\":\"response.failed\",\"response\":{\"error\":{\"code\":\"invalid_prompt\",\"message\":\"bad audio c2VjcmV0\"}}}\n\n";
    const QUOTED_WITH_TIER: &str = "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"service_tier is off for c2VjcmV0\",\"type\":\"invalid_request_error\"}}";

    #[derive(Clone, Default)]
    struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// One thread, so the log of the spawned tasks is captured as well.
    #[tokio::test]
    async fn a_refused_recording_is_in_no_error_and_no_log() {
        // With a second subscriber alive, tracing asks both about each line. A
        // single one would let a parallel test switch the line off for all.
        let _second = tracing::Dispatch::new(tracing_subscriber::registry());
        let log = Log::default();
        let writer = log.clone();
        let _capture = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_writer(move || writer.clone())
                .finish(),
        );
        for (holds_audio, quoted) in [(true, false), (false, true)] {
            log.0.lock().unwrap().clear();
            for responses in [
                vec![QUOTED_ON_400],
                vec![QUOTED_IN_STREAM],
                vec![QUOTED_WITH_TIER, QUOTED_ON_400],
            ] {
                let (url, _) = stub_seq(responses.clone()).await;
                let args = UpstreamArgs {
                    holds_audio,
                    ..fast_args(url)
                };
                let events = collect(spawn_upstream(reqwest::Client::new(), args)).await;
                let said = serde_json::to_string(&events).unwrap();
                assert!(said.contains("\"error\""), "{said}");
                // the control: without audio the upstream's words are kept
                assert_eq!(said.contains("c2VjcmV0"), quoted, "{said}");
                if holds_audio {
                    assert!(
                        said.contains("The model didn't take the recording"),
                        "{said}"
                    );
                }
            }
            let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
            assert!(logged.contains("refused the priority tier"), "{logged}");
            assert_eq!(logged.contains("c2VjcmV0"), quoted, "{logged}");
        }
    }

    async fn drain(mut rx: mpsc::Receiver<AssistantMessageEvent>) -> Vec<AssistantMessageEvent> {
        let mut out = Vec::new();
        while let Some(ev) = rx.recv().await {
            out.push(ev);
        }
        out
    }

    const HAPPY: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":2,\"prompt_tokens_details\":{\"cached_tokens\":4}}}\n\ndata: [DONE]\n\n";

    const RESPONSES_HAPPY: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello\"}\n\ndata: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":12,\"output_tokens\":2}}}\n\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn happy_stream_yields_start_through_stop_and_done() {
        let url = stub(HAPPY).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert!(matches!(
            events.first(),
            Some(AssistantMessageEvent::Start { .. })
        ));
        assert!(
            matches!(
                events[events.len() - 2],
                AssistantMessageEvent::Stop {
                    stop_reason: llm_router::types::events::StopReason::End,
                    ..
                }
            ),
            "stop precedes done"
        );
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert_eq!(message.usage.as_ref().unwrap().input, Some(8));
                assert_eq!(message.usage.as_ref().unwrap().output, Some(2));
                assert_eq!(message.usage.as_ref().unwrap().cache_read, Some(4));
                assert_eq!(message.native_stop_reason.as_deref(), Some("stop"));
            }
            other => panic!("want done, got {other:?}"),
        }
        // exactly one terminal
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn responses_stream_yields_start_through_stop_and_done() {
        let url = stub(RESPONSES_HAPPY).await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert!(matches!(
            events.first(),
            Some(AssistantMessageEvent::Start { .. })
        ));
        assert!(matches!(
            events[events.len() - 2],
            AssistantMessageEvent::Stop { .. }
        ));
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert!(
                    matches!(&message.content[0], llm_router::types::content::ContentBlock::Text { text } if text == "Hello")
                );
                assert_eq!(message.usage.as_ref().unwrap().input, Some(12));
            }
            other => panic!("want done, got {other:?}"),
        }
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn http_401_yields_auth_expired_error_frame() {
        let url = stub(
            "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"Incorrect API key provided.\",\"type\":\"invalid_request_error\",\"code\":\"invalid_api_key\"}}",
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
    async fn http_429_credit_balance_exhausted_is_permanent() {
        let url = stub(
            "HTTP/1.1 429 Too Many Requests\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n{\"error\":{\"message\":\"You have no credits remaining.\",\"type\":\"insufficient_quota\",\"code\":\"credit_balance_exhausted\"}}",
        )
        .await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        assert_eq!(events.len(), 1);
        match &events[0] {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_kind, Some(ErrorKind::Permanent));
            }
            other => panic!("want permanent error, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn builder_error_surfaces_its_source_not_just_builder_error() {
        // A header value with a newline is an invalid HeaderValue → reqwest
        // raises a builder error before connecting. The frame must name the
        // cause, not stop at the opaque "builder error".
        let mut a = args("http://127.0.0.1:1/v1/chat/completions".into());
        a.headers = vec![("authorization", "Bearer sk-bad\ninjected".into())];
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        assert_eq!(events.len(), 1);
        match &events[0] {
            AssistantMessageEvent::Error { error } => {
                let msg = error.error_message.as_deref().unwrap_or_default();
                assert!(msg.starts_with("openai fetch failed: "), "got {msg:?}");
                // The source chain was appended past the bare "builder error".
                assert_ne!(msg, "openai fetch failed: builder error", "source dropped");
                assert!(msg.matches(':').count() >= 2, "no source segment: {msg:?}");
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn connect_failure_yields_transient_error_frame() {
        // bind-then-drop guarantees a dead port
        let dead = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/v1/chat/completions", l.local_addr().unwrap())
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

    #[tokio::test(flavor = "multi_thread")]
    async fn stream_end_without_done_sentinel_still_emits_done() {
        let url = stub(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"}}]}\n\n",
        )
        .await;
        let events = drain(spawn_upstream(reqwest::Client::new(), args(url))).await;
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert!(
                    matches!(&message.content[0], llm_router::types::content::ContentBlock::Text { text } if text == "Hi")
                );
            }
            other => panic!("want done, got {other:?}"),
        }
    }

    const TRUNCATED_MID_ARGUMENTS: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Listing\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"shell__fs__ls\",\"arguments\":\"\"}}]}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"path\\\":\\\"/tm\"}}]}}]}\n\n";

    const TRUNCATED_MID_FRAME: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" wor";

    const FINAL_BLOCK_WITHOUT_BLANK_LINE: &str = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}";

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
                assert_eq!(message.native_stop_reason.as_deref(), Some("stop"));
            }
            other => panic!("want done, got {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn warnings_arrive_on_the_final_message() {
        let url = stub(HAPPY).await;
        let mut a = args(url);
        a.warnings = vec!["thinking_level ignored".into()];
        let events = drain(spawn_upstream(reqwest::Client::new(), a)).await;
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                assert_eq!(
                    message.warnings.as_deref(),
                    Some(&["thinking_level ignored".to_string()][..])
                );
            }
            other => panic!("want done, got {other:?}"),
        }
    }
}

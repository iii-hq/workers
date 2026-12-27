//! xAI Agent Tools path: the `/v1/responses` API (server-side tools like
//! `x_search` / `web_search`), distinct from the OpenAI-compatible
//! `/v1/chat/completions` path in `request.rs` + `sse.rs`.
//!
//! xAI deprecated the old `search_parameters` "Live Search"; real-time X/web
//! now comes from server-side tools on `/v1/responses`. This module builds the
//! request body and translates the Responses streaming events into the shared
//! `AssistantMessageEvent` sequence. Event shapes captured live from
//! api.x.ai (2026-07): `response.reasoning_summary_text.delta`,
//! `response.output_text.delta`, `response.output_text.annotation.added`
//! (`url_citation`), `response.custom_tool_call_input.*` (the searches), and
//! `response.completed` (final, with usage).

use crate::errors::classify;
use crate::sse::synthetic_error_event;
use crate::wire::messages::to_wire_messages;
use crate::wire::names::decode_tool_name;
use crate::{PROVIDER_ID, now_ms};
use futures::StreamExt;
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind, StopReason, Usage};
use llm_router::types::messages::{AgentMessage, AssistantMessage, AssistantRoleTag};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Derive the `/v1/responses` endpoint from the configured completions URL
/// (`…/v1/chat/completions` → `…/v1/responses`). When the configured URL does
/// not have the expected `/chat/completions` suffix (a custom origin), keep
/// that origin and swap the trailing path segment to `responses` rather than
/// silently jumping to the public xAI endpoint.
pub fn responses_url(api_url: &str) -> String {
    let Ok(mut url) = reqwest::Url::parse(api_url) else {
        return api_url.to_string();
    };
    let path = url.path().trim_end_matches('/');
    let base = path
        .strip_suffix("/chat/completions")
        .or_else(|| path.rsplit_once('/').map(|(base, _last)| base))
        .unwrap_or_default();
    let path = format!("{base}/responses");
    url.set_path(&path);
    url.into()
}

/// Build the `/v1/responses` request body. `tools` are xAI server-side tool
/// type strings (`x_search`, `web_search`, `code_interpreter`, …). The
/// `input` array reuses the shared chat-wire message shape (`{role, content}`),
/// which the Responses API accepts verbatim.
pub fn build_responses_body(
    model: &str,
    system_prompt: &str,
    messages: &[AgentMessage],
    tools: &[String],
    max_tokens: u64,
    prompt_cache_key: Option<&str>,
) -> Value {
    let input = to_wire_messages(messages, system_prompt);
    let tool_specs: Vec<Value> = tools.iter().map(|t| json!({ "type": t })).collect();
    let mut body = json!({
        "model": model,
        "input": input,
        "tools": tool_specs,
        "max_output_tokens": max_tokens,
        "stream": true,
    });
    if let Some(key) = prompt_cache_key {
        body["prompt_cache_key"] = json!(key);
    }
    body
}

/// Accumulated Responses-stream state; folded into the terminal message.
pub struct ResponsesState {
    thinking: String,
    text: String,
    /// `url_citation` targets gathered from annotations, in arrival order.
    citations: Vec<String>,
    /// Server-side tool calls seen (e.g. `x_search`), for a report line.
    tool_calls: Vec<String>,
    open_thinking: bool,
    open_text: bool,
    usage: Usage,
    usage_seen: bool,
    stop_reason: StopReason,
    warnings: Vec<String>,
}

impl ResponsesState {
    pub fn new(warnings: Vec<String>) -> Self {
        ResponsesState {
            thinking: String::new(),
            text: String::new(),
            citations: Vec::new(),
            tool_calls: Vec::new(),
            open_thinking: false,
            open_text: false,
            usage: Usage::default(),
            usage_seen: false,
            stop_reason: StopReason::End,
            warnings,
        }
    }
    pub fn stop_reason(&self) -> StopReason {
        self.stop_reason
    }
}

fn content(state: &ResponsesState) -> Vec<ContentBlock> {
    let mut out = Vec::new();
    if !state.thinking.is_empty() {
        out.push(ContentBlock::Thinking {
            text: state.thinking.clone(),
            signature: None,
        });
    }
    if !state.text.is_empty() {
        out.push(ContentBlock::Text {
            text: state.text.clone(),
        });
    }
    out
}

fn partial(state: &ResponsesState, model: &str) -> AssistantMessage {
    // Citations ride the warnings channel (report-and-continue): the shared
    // AssistantMessage has no dedicated citation field, and warnings already
    // surface non-fatal side-band info to the console.
    let mut warnings = state.warnings.clone();
    if !state.tool_calls.is_empty() {
        warnings.push(format!("tools used: {}", state.tool_calls.join(", ")));
    }
    if !state.citations.is_empty() {
        warnings.push(format!("citations: {}", state.citations.join(", ")));
    }
    AssistantMessage {
        role: AssistantRoleTag::Assistant,
        content: content(state),
        stop_reason: state.stop_reason,
        native_stop_reason: None,
        error_message: None,
        error_kind: None,
        error_details: None,
        warnings: (!warnings.is_empty()).then_some(warnings),
        usage: state.usage_seen.then(|| state.usage.clone()),
        model: model.to_string(),
        provider: PROVIDER_ID.to_string(),
        timestamp: now_ms(),
    }
}

pub fn build_final(state: &ResponsesState, model: &str) -> AssistantMessage {
    partial(state, model)
}

fn close_thinking(state: &mut ResponsesState, model: &str, out: &mut Vec<AssistantMessageEvent>) {
    if state.open_thinking {
        state.open_thinking = false;
        out.push(AssistantMessageEvent::ThinkingEnd {
            partial: partial(state, model),
        });
    }
}

/// Process one parsed Responses SSE event into 0+ AssistantMessageEvents.
/// `event_type` is the SSE `event:` name; `data` its JSON payload.
pub fn handle_event(
    event_type: &str,
    data: &Value,
    state: &mut ResponsesState,
    model: &str,
) -> Vec<AssistantMessageEvent> {
    let mut out = Vec::new();
    match event_type {
        "response.reasoning_summary_text.delta" => {
            let delta = data.get("delta").and_then(Value::as_str).unwrap_or("");
            if !delta.is_empty() {
                if !state.open_thinking {
                    state.open_thinking = true;
                    out.push(AssistantMessageEvent::ThinkingStart {
                        partial: partial(state, model),
                    });
                }
                state.thinking.push_str(delta);
                out.push(AssistantMessageEvent::ThinkingDelta {
                    partial: None,
                    delta: delta.to_string(),
                });
            }
        }
        "response.custom_tool_call_input.done" => {
            // Record which server-side tool ran (name may carry the search).
            if let Some(name) = data.get("name").and_then(Value::as_str) {
                state.tool_calls.push(decode_tool_name(name));
            }
        }
        "response.output_text.delta" => {
            let delta = data.get("delta").and_then(Value::as_str).unwrap_or("");
            if !delta.is_empty() {
                close_thinking(state, model, &mut out);
                if !state.open_text {
                    state.open_text = true;
                    out.push(AssistantMessageEvent::TextStart {
                        partial: partial(state, model),
                    });
                }
                state.text.push_str(delta);
                out.push(AssistantMessageEvent::TextDelta {
                    partial: None,
                    delta: delta.to_string(),
                });
            }
        }
        "response.output_text.annotation.added" => {
            if let Some(url) = data.pointer("/annotation/url").and_then(Value::as_str) {
                state.citations.push(url.to_string());
            }
        }
        "response.output_text.done" if state.open_text => {
            state.open_text = false;
            out.push(AssistantMessageEvent::TextEnd {
                partial: partial(state, model),
            });
        }
        "error" | "response.failed" => {
            // Responses nests failures under response.error; a bare error
            // event carries its code and message at the top level.
            let error = data
                .pointer("/response/error")
                .or_else(|| data.get("error"))
                .unwrap_or(data);
            let kind = classify(None, &json!({ "error": error }).to_string());
            let diagnostic = error
                .get("message")
                .and_then(Value::as_str)
                .or_else(|| error.as_str())
                .unwrap_or("xAI response failed");
            if let Some(usage) = data.pointer("/response/usage").filter(|u| u.is_object()) {
                merge_usage(usage, &mut state.usage);
                state.usage_seen = true;
            }
            out.push(AssistantMessageEvent::error(
                partial(state, model),
                kind,
                diagnostic,
            ));
        }
        "response.completed" => {
            close_thinking(state, model, &mut out);
            if let Some(u) = data.pointer("/response/usage").filter(|u| u.is_object()) {
                merge_usage(u, &mut state.usage);
                state.usage_seen = true;
                out.push(AssistantMessageEvent::Usage {
                    usage: state.usage.clone(),
                });
            }
        }
        _ => {}
    }
    out
}

/// Map the Responses usage object onto the shared `Usage`.
fn merge_usage(raw: &Value, into: &mut Usage) {
    let num = |k: &str| raw.get(k).and_then(Value::as_u64);
    // `Usage.input` is the cache-MISS slice, disjoint from `cache_read`
    // (pricing bills the splits additively). The wire's `input_tokens` is a
    // TOTAL that includes the cached slice, so the miss slice is derived —
    // mapping the total verbatim would bill the cached prefix twice.
    let cached = raw
        .pointer("/input_tokens_details/cached_tokens")
        .and_then(Value::as_u64);
    if let Some(v) = cached {
        into.cache_read = Some(v);
    }
    if let Some(v) = num("input_tokens") {
        into.input = Some(v.saturating_sub(cached.unwrap_or(0)));
    }
    if let Some(v) = num("output_tokens") {
        into.output = Some(v);
    }
    if let Some(v) = raw
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
    {
        into.reasoning = Some(v);
    }
}

/// Byte offset of the first `\n\n` SSE frame terminator, if present.
fn find_frame_boundary(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\n\n")
}

/// Parse an SSE block into `(event_name, data_json_str)`. Responses events are
/// `event: <name>\ndata: <json>`.
fn event_and_data(block: &str) -> Option<(&str, &str)> {
    let mut ev = None;
    let mut data = None;
    for line in block.lines() {
        if let Some(v) = line.strip_prefix("event: ") {
            ev = Some(v.trim());
        } else if let Some(v) = line.strip_prefix("data: ") {
            data = Some(v);
        }
    }
    match (ev, data) {
        (Some(e), Some(d)) => Some((e, d)),
        _ => None,
    }
}

pub struct ResponsesUpstreamArgs {
    pub api_url: String,
    pub model: String,
    pub body: Value,
    pub headers: Vec<(&'static str, String)>,
    pub warnings: Vec<String>,
}

/// POST `/v1/responses` (stream) → SSE → mpsc<AssistantMessageEvent>. Mirrors
/// `upstream::spawn_upstream` but parses the Responses `event:`/`data:` frames.
pub fn spawn_responses_upstream(
    client: reqwest::Client,
    args: ResponsesUpstreamArgs,
) -> mpsc::Receiver<AssistantMessageEvent> {
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        // Race the call against receiver-side closure: send errors alone only
        // observe a dropped receiver at the next send, so a silent upstream
        // (parked in a chunk read, nothing to send) would otherwise keep the
        // HTTP stream — and billed generation — alive until the next frame or
        // the read timeout.
        let closed = tx.clone();
        tokio::select! {
            _ = run_responses_upstream(client, args, tx) => {}
            _ = closed.closed() => {}
        }
    });
    rx
}

async fn run_responses_upstream(
    client: reqwest::Client,
    args: ResponsesUpstreamArgs,
    tx: mpsc::Sender<AssistantMessageEvent>,
) {
    let mut req = client.post(&args.api_url);
    for (name, value) in &args.headers {
        req = req.header(*name, value);
    }
    let resp = match req.json(&args.body).send().await {
        Ok(r) => r,
        Err(e) => {
            let _ = tx
                .send(synthetic_error_event(
                    &format!("xai responses fetch failed: {e}"),
                    &args.model,
                    ErrorKind::Transient,
                ))
                .await;
            return;
        }
    };
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        let kind = classify(Some(status.as_u16()), &text);
        let msg = if text.is_empty() {
            format!("xai responses http {status}")
        } else {
            text
        };
        let _ = tx
            .send(synthetic_error_event(&msg, &args.model, kind))
            .await;
        return;
    }

    let mut state = ResponsesState::new(args.warnings);
    if tx
        .send(AssistantMessageEvent::Start {
            partial: partial(&state, &args.model),
        })
        .await
        .is_err()
    {
        return;
    }

    let mut stream = resp.bytes_stream();
    // Accumulate raw bytes and only decode a complete SSE frame (up to the
    // `\n\n` boundary) as UTF-8, so a multi-byte character split across two
    // network chunks is never corrupted — X content is unicode-heavy.
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = tx
                    .send(AssistantMessageEvent::error(
                        partial(&state, &args.model),
                        ErrorKind::Transient,
                        format!("stream read failed: {e}"),
                    ))
                    .await;
                return;
            }
        };
        buf.extend_from_slice(&chunk);
        while let Some(idx) = find_frame_boundary(&buf) {
            let frame: Vec<u8> = buf.drain(..idx + 2).collect();
            let block = String::from_utf8_lossy(&frame);
            let Some((event_type, data)) = event_and_data(&block) else {
                continue;
            };
            let Ok(parsed) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            for ev in handle_event(event_type, &parsed, &mut state, &args.model) {
                let terminal = ev.is_terminal();
                if tx.send(ev).await.is_err() || terminal {
                    return;
                }
            }
            if event_type == "response.completed" {
                let _ = tx
                    .send(AssistantMessageEvent::Stop {
                        stop_reason: state.stop_reason(),
                        error_message: None,
                        error_kind: None,
                    })
                    .await;
                let _ = tx
                    .send(AssistantMessageEvent::Done {
                        message: build_final(&state, &args.model),
                    })
                    .await;
                return;
            }
        }
    }
    // Stream ended without `response.completed`: the turn was truncated, not
    // completed. Surface a transient error so callers can distinguish this from
    // a real terminal completion (and retry).
    let _ = tx
        .send(AssistantMessageEvent::error(
            partial(&state, &args.model),
            ErrorKind::Transient,
            "xai responses stream ended before completion",
        ))
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> AgentMessage {
        AgentMessage::User(llm_router::types::messages::UserMessage {
            role: llm_router::types::messages::UserRoleTag::User,
            content: vec![ContentBlock::Text { text: text.into() }],
            timestamp: 0,
        })
    }

    #[test]
    fn responses_url_derives_from_completions() {
        assert_eq!(
            responses_url("https://api.x.ai/v1/chat/completions"),
            "https://api.x.ai/v1/responses"
        );
        assert_eq!(
            responses_url("http://127.0.0.1:9/v1/chat/completions"),
            "http://127.0.0.1:9/v1/responses"
        );
        // custom origin without the chat/completions suffix: keep the origin,
        // swap the trailing segment — never silently jump to public xAI.
        assert_eq!(
            responses_url("https://proxy.internal/v1/foo"),
            "https://proxy.internal/v1/responses"
        );
        // Splitting a bare origin at its last slash gave `https://responses`:
        // another host, with the key on the request.
        for api_url in ["https://proxy.internal", "https://proxy.internal/"] {
            assert_eq!(responses_url(api_url), "https://proxy.internal/responses");
        }
        // The route goes on the path; a query stays after it.
        assert_eq!(
            responses_url("https://proxy.internal?tenant=a/b"),
            "https://proxy.internal/responses?tenant=a/b"
        );
        assert_eq!(
            responses_url("https://proxy.internal/v1/chat/completions/?x=1"),
            "https://proxy.internal/v1/responses?x=1"
        );
        assert_eq!(
            responses_url("https://chat/completions/?tenant=a"),
            "https://chat/responses?tenant=a"
        );
    }

    #[test]
    fn body_carries_input_and_tools() {
        let b = build_responses_body(
            "grok-4.3",
            "be brief",
            &[user("hi")],
            &["x_search".into(), "web_search".into()],
            8192,
            Some("stable-session-key"),
        );
        assert_eq!(b["model"], "grok-4.3");
        assert_eq!(b["stream"], true);
        assert_eq!(b["input"][0]["role"], "system");
        assert_eq!(b["input"][1]["role"], "user");
        assert_eq!(b["input"][1]["content"], "hi");
        assert_eq!(b["tools"][0]["type"], "x_search");
        assert_eq!(b["tools"][1]["type"], "web_search");
        assert_eq!(b["prompt_cache_key"], "stable-session-key");
        assert!(
            build_responses_body("grok-4.3", "be brief", &[user("hi")], &[], 8192, None)
                .get("prompt_cache_key")
                .is_none()
        );
    }

    fn run(events: &[(&str, Value)]) -> (ResponsesState, Vec<AssistantMessageEvent>) {
        let mut st = ResponsesState::new(vec![]);
        let mut evs = Vec::new();
        for (t, d) in events {
            evs.extend(handle_event(t, d, &mut st, "grok-4.3"));
        }
        (st, evs)
    }

    #[test]
    fn terminal_errors_keep_reported_token_usage() {
        let usage = json!({
            "input_tokens": 10, "input_tokens_details": {"cached_tokens": 6},
            "output_tokens": 4, "output_tokens_details": {"reasoning_tokens": 2}
        });
        for (event_type, data) in [
            (
                "response.failed",
                json!({"response": {"error": {"message": "failed"}, "usage": usage}}),
            ),
            (
                "error",
                json!({"message": "failed", "response": {"usage": usage}}),
            ),
        ] {
            let (_, events) = run(&[(event_type, data)]);
            let Some(AssistantMessageEvent::Error { error }) = events.last() else {
                panic!("expected a terminal error for {event_type}");
            };
            assert_eq!(
                error.usage,
                Some(Usage {
                    input: Some(4),
                    cache_read: Some(6),
                    output: Some(4),
                    reasoning: Some(2),
                    ..Usage::default()
                }),
                "{event_type}"
            );
        }
    }

    fn tags(evs: &[AssistantMessageEvent]) -> Vec<&'static str> {
        evs.iter()
            .map(|e| match e {
                AssistantMessageEvent::ThinkingStart { .. } => "thinking_start",
                AssistantMessageEvent::ThinkingDelta { .. } => "thinking_delta",
                AssistantMessageEvent::ThinkingEnd { .. } => "thinking_end",
                AssistantMessageEvent::TextStart { .. } => "text_start",
                AssistantMessageEvent::TextDelta { .. } => "text_delta",
                AssistantMessageEvent::TextEnd { .. } => "text_end",
                AssistantMessageEvent::Usage { .. } => "usage",
                _ => "other",
            })
            .collect()
    }

    /// Contract pin (llm-router types::events): delta frames are slim —
    /// no cumulative partial per chunk — while block-boundary frames carry
    /// the authoritative snapshot. Readers reconstruct via
    /// llm_router::chat::accumulate.
    #[test]
    fn deltas_are_slim_and_boundary_snapshots_are_cumulative() {
        let (_, evs) = run(&[
            ("response.output_text.delta", json!({"delta":"He"})),
            ("response.output_text.delta", json!({"delta":"llo"})),
            ("response.output_text.done", json!({})),
        ]);
        for ev in &evs {
            match ev {
                AssistantMessageEvent::TextDelta { partial, .. }
                | AssistantMessageEvent::ThinkingDelta { partial, .. } => {
                    assert!(partial.is_none(), "delta frames must not carry partial");
                }
                _ => {}
            }
        }
        let Some(AssistantMessageEvent::TextEnd { partial }) = evs
            .iter()
            .find(|e| matches!(e, AssistantMessageEvent::TextEnd { .. }))
        else {
            panic!("want a text_end frame");
        };
        assert!(
            matches!(
                &partial.content[0],
                ContentBlock::Text { text } if text == "Hello"
            ),
            "the End snapshot must carry the cumulative block text"
        );
    }

    #[test]
    fn reasoning_then_text_with_citation_and_usage() {
        let (state, evs) = run(&[
            (
                "response.reasoning_summary_text.delta",
                json!({"delta":"think"}),
            ),
            (
                "response.custom_tool_call_input.done",
                json!({"name":"x_search"}),
            ),
            ("response.output_text.delta", json!({"delta":"World Cup"})),
            (
                "response.output_text.annotation.added",
                json!({"annotation":{"type":"url_citation","url":"https://x.com/i/status/1"}}),
            ),
            ("response.output_text.done", json!({})),
            (
                "response.completed",
                json!({"response":{"usage":{"input_tokens":10,"output_tokens":4,
                    "output_tokens_details":{"reasoning_tokens":2}}}}),
            ),
        ]);
        assert_eq!(
            tags(&evs),
            vec![
                "thinking_start",
                "thinking_delta",
                "thinking_end",
                "text_start",
                "text_delta",
                "text_end",
                "usage",
            ]
        );
        let f = build_final(&state, "grok-4.3");
        assert_eq!(
            f.content,
            vec![
                ContentBlock::Thinking {
                    text: "think".into(),
                    signature: None
                },
                ContentBlock::Text {
                    text: "World Cup".into()
                },
            ]
        );
        // citation surfaced on warnings
        assert!(
            f.warnings
                .unwrap()
                .iter()
                .any(|w| w.contains("https://x.com/i/status/1"))
        );
        let u = f.usage.unwrap();
        assert_eq!(u.input, Some(10));
        assert_eq!(u.output, Some(4));
        assert_eq!(u.reasoning, Some(2));
        assert_eq!(state.tool_calls, vec!["x_search"]);
    }

    #[test]
    fn cached_input_tokens_are_disjoint_from_responses_input() {
        let (state, events) = run(&[(
            "response.completed",
            json!({"response":{"usage":{
                "input_tokens": 10,
                "output_tokens": 4,
                "input_tokens_details":{"cached_tokens":6}
            }}}),
        )]);
        assert_eq!(tags(&events), vec!["usage"]);
        let usage = build_final(&state, "grok-4.3").usage.unwrap();
        assert_eq!(usage.input, Some(4));
        assert_eq!(usage.cache_read, Some(6));
        assert_eq!(usage.output, Some(4));
    }

    #[test]
    fn unknown_events_are_ignored() {
        let (_s, evs) = run(&[
            ("response.created", json!({})),
            ("response.in_progress", json!({})),
            (
                "response.output_item.added",
                json!({"item":{"type":"reasoning"}}),
            ),
        ]);
        assert!(evs.is_empty());
    }
}

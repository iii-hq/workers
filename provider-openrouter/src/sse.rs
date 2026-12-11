//! Chat Completions chunk → AssistantMessageEvent state machine. Pure:
//! consumes one parsed chunk at a time, threads it through PartialState,
//! returns 0+ events. [DONE] is the upstream pump's concern.
//!
//! OpenRouter normalizes vendor reasoning streams into a `reasoning` string
//! on the delta; some OpenAI-compatible gateways reachable via `api_url`
//! still use the older `reasoning_content` field. Both are surfaced as a
//! Thinking block (ThinkingStart/Delta/End) preceding the answer's Text
//! block. With `usage: {include: true}` the final usage chunk also carries
//! `cost` — the actual billed USD (cache discounts included) — which lands on
//! `usage.cost_usd`; the router's catalog-pricing fill keeps a
//! provider-supplied value.
use crate::errors::classify;
use crate::wire::names::decode_tool_name;
use crate::{PROVIDER_ID, now_ms};
use llm_router::chat::speed::FastRequest;
use llm_router::provider_scaffold::sse_transport::{StreamEndView, arguments_incomplete};
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind, StopReason, Usage};
use llm_router::types::messages::{AssistantMessage, AssistantRoleTag};
use serde_json::Value;

/// Upper bound on parallel tool calls in one assistant turn; OpenRouter
/// relays every vendor's raw chunks, so the `index` field is untrusted input.
const MAX_TOOL_CALLS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenBlock {
    Thinking,
    Text,
    Call(usize),
}

#[derive(Debug, Default)]
struct PartialFunctionCall {
    id: String,
    function_id: String,
    args_json: String,
}

pub struct PartialState {
    thinking: String,
    text: String,
    function_calls: Vec<PartialFunctionCall>,
    open_block: Option<OpenBlock>,
    usage: Usage,
    usage_seen: bool,
    stop_reason: StopReason,
    native_stop_reason: Option<String>,
    error_message: Option<String>,
    warnings: Vec<String>,
    terminated: bool,
    /// Set when the request asked for a priority endpoint; the chunk's
    /// `service_tier` says whether one served it (OpenRouter falls back to a
    /// standard endpoint silently). Cost needs no card: `usage.cost` is the
    /// bill of the endpoint that actually served.
    fast: Option<FastRequest>,
}

impl PartialState {
    pub fn with_fast(mut self, fast: Option<FastRequest>) -> Self {
        self.fast = fast;
        self
    }

    pub fn new(warnings: Vec<String>) -> Self {
        PartialState {
            thinking: String::new(),
            text: String::new(),
            function_calls: Vec::new(),
            open_block: None,
            usage: Usage::default(),
            usage_seen: false,
            stop_reason: StopReason::End,
            native_stop_reason: None,
            error_message: None,
            warnings,
            terminated: false,
            fast: None,
        }
    }

    pub fn stop_reason(&self) -> StopReason {
        self.stop_reason
    }

    /// The stream ended with nothing the final message keeps: no text, no
    /// thinking, and no call that names its function. A filtered
    /// (`content_filter`) or cut (`length`) answer is a real outcome the
    /// caller acts on, so it does not count.
    pub fn stopped_empty(&self) -> bool {
        build_content(self).is_empty()
            && self.stop_reason != StopReason::Length
            && self.native_stop_reason.as_deref() != Some("content_filter")
    }

    /// The upstream `finish_reason`, verbatim, when one arrived.
    pub fn native_stop_reason(&self) -> Option<&str> {
        self.native_stop_reason.as_deref()
    }
}

impl StreamEndView for PartialState {
    fn saw_terminator(&self) -> bool {
        self.terminated
    }

    fn has_content(&self) -> bool {
        !self.text.is_empty() || !self.thinking.is_empty() || !self.function_calls.is_empty()
    }

    fn has_unfinished_call(&self) -> bool {
        matches!(self.open_block, Some(OpenBlock::Call(_)))
            || self
                .function_calls
                .iter()
                .any(|fc| arguments_incomplete(&fc.args_json))
    }
}

pub fn empty_assistant(model: &str) -> AssistantMessage {
    AssistantMessage {
        role: AssistantRoleTag::Assistant,
        content: vec![],
        stop_reason: StopReason::End,
        native_stop_reason: None,
        error_message: None,
        error_kind: None,
        error_details: None,
        warnings: None,
        usage: None,
        model: model.to_string(),
        provider: PROVIDER_ID.to_string(),
        timestamp: now_ms(),
    }
}

fn build_content(state: &PartialState) -> Vec<ContentBlock> {
    let mut out = Vec::new();
    // Thinking precedes the answer text (reasoning streams first). OpenRouter
    // carries no replay signature, so it stays None.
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
    for fc in &state.function_calls {
        if fc.function_id.is_empty() {
            continue;
        }
        let arguments = if fc.args_json.is_empty() {
            serde_json::json!({})
        } else {
            // Unparseable args (mid-stream partials, malformed JSON) degrade
            // to the salvaged leading fields or `{"_raw": …}` — always an
            // object (replay-safe) that preserves the evidence.
            serde_json::from_str(&fc.args_json)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| llm_router::types::messages::degraded_arguments(&fc.args_json))
        };
        out.push(ContentBlock::FunctionCall {
            id: fc.id.clone(),
            function_id: fc.function_id.clone(),
            arguments,
        });
    }
    out
}

pub fn build_partial(state: &PartialState, model: &str) -> AssistantMessage {
    AssistantMessage {
        role: AssistantRoleTag::Assistant,
        content: build_content(state),
        stop_reason: state.stop_reason,
        native_stop_reason: state.native_stop_reason.clone(),
        error_message: state.error_message.clone(),
        error_kind: None,
        error_details: None,
        warnings: if state.warnings.is_empty() {
            None
        } else {
            Some(state.warnings.clone())
        },
        usage: if state.usage_seen {
            Some(state.usage.clone())
        } else {
            None
        },
        model: model.to_string(),
        provider: PROVIDER_ID.to_string(),
        timestamp: now_ms(),
    }
}

pub fn build_final(state: &PartialState, model: &str) -> AssistantMessage {
    build_partial(state, model)
}

pub fn map_finish_reason(s: &str) -> StopReason {
    match s {
        "length" => StopReason::Length,
        "tool_calls" | "function_call" => StopReason::FunctionCall,
        // stop, content_filter, anything unknown
        _ => StopReason::End,
    }
}

/// Last-wins merge: standard OpenAI reports usage once (final include_usage
/// chunk); OpenAI-compatible servers that report per-chunk report cumulative
/// values — overwriting is correct for both, adding double-counts.
pub fn merge_usage(raw: &Value, into: &mut Usage) {
    let num = |k: &str| raw.get(k).and_then(Value::as_u64);
    let mut cache_read = None;
    let mut cache_write = None;
    for parent in ["prompt_tokens_details", "input_tokens_details"] {
        if let Some(v) = raw
            .pointer(&format!("/{parent}/cached_tokens"))
            .and_then(Value::as_u64)
        {
            cache_read = Some(v);
        }
        if let Some(v) = raw
            .pointer(&format!("/{parent}/cache_write_tokens"))
            .and_then(Value::as_u64)
        {
            cache_write = Some(v);
        }
    }
    if let Some(v) = cache_read {
        into.cache_read = Some(v);
    }
    if let Some(v) = cache_write {
        into.cache_write = Some(v);
    }
    if let Some(v) = num("prompt_tokens").or_else(|| num("input_tokens")) {
        into.input = Some(
            v.saturating_sub(cache_read.unwrap_or(0))
                .saturating_sub(cache_write.unwrap_or(0)),
        );
    }
    if let Some(v) = num("completion_tokens").or_else(|| num("output_tokens")) {
        into.output = Some(v);
    }
    if let Some(v) = raw
        .pointer("/completion_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
    {
        into.reasoning = Some(v);
    }
    // Usage accounting: the actual billed USD, cache discounts included —
    // strictly better than a catalog-pricing estimate, so it wins downstream.
    if let Some(v) = raw.get("cost").and_then(Value::as_f64) {
        into.cost_usd = Some(v);
    }
}

/// Build a terminal error frame outside the SSE flow (fetch/HTTP failures).
pub fn synthetic_error_event(message: &str, model: &str, kind: ErrorKind) -> AssistantMessageEvent {
    AssistantMessageEvent::error(empty_assistant(model), kind, message)
}

/// Close the currently open block, emitting the matching end event.
fn close_open_block(
    state: &mut PartialState,
    model: &str,
    events: &mut Vec<AssistantMessageEvent>,
) {
    match state.open_block.take() {
        Some(OpenBlock::Thinking) => events.push(AssistantMessageEvent::ThinkingEnd {
            partial: build_partial(state, model),
        }),
        Some(OpenBlock::Text) => events.push(AssistantMessageEvent::TextEnd {
            partial: build_partial(state, model),
        }),
        Some(OpenBlock::Call(_)) => events.push(AssistantMessageEvent::FunctioncallEnd {
            partial: build_partial(state, model),
        }),
        None => {}
    }
}

/// The reasoning text on a delta: OpenRouter's normalized `reasoning` string,
/// falling back to the older `reasoning_content` used by some gateways.
fn delta_reasoning(delta: &Value) -> Option<&str> {
    delta
        .get("reasoning")
        .and_then(Value::as_str)
        .or_else(|| delta.get("reasoning_content").and_then(Value::as_str))
}

/// Process one parsed Chat Completions chunk into 0+ AssistantMessageEvents.
pub fn handle_chunk(
    chunk: &Value,
    state: &mut PartialState,
    model: &str,
) -> Vec<AssistantMessageEvent> {
    let mut events = Vec::new();

    // Mid-stream error envelope (OpenRouter relays provider failures as an
    // {"error": {...}} chunk): terminal error frame carrying the partial
    // content.
    if let Some(err) = chunk.get("error") {
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("upstream error")
            .to_string();
        state.stop_reason = StopReason::Error;
        state.error_message = Some(msg.clone());
        let mut error = build_final(state, model);
        error.error_kind = Some(classify(None, &chunk.to_string()));
        events.push(AssistantMessageEvent::Error { error });
        return events;
    }

    if let (Some(fast), Some(tier)) = (
        state.fast.as_mut(),
        chunk.get("service_tier").and_then(Value::as_str),
    ) && let Some(warning) = fast.note_tier(tier)
    {
        state.warnings.push(warning);
    }
    if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
        merge_usage(usage, &mut state.usage);
        state.usage_seen = true;
        // spec: usage SHOULD be emitted as soon as it is known
        events.push(AssistantMessageEvent::Usage {
            usage: state.usage.clone(),
        });
    }

    let Some(choice) = chunk.pointer("/choices/0") else {
        return events;
    };

    if let Some(delta) = choice.get("delta") {
        if let Some(reasoning) = delta_reasoning(delta)
            && !reasoning.is_empty()
        {
            if state.open_block != Some(OpenBlock::Thinking) {
                close_open_block(state, model, &mut events);
                state.open_block = Some(OpenBlock::Thinking);
                events.push(AssistantMessageEvent::ThinkingStart {
                    partial: build_partial(state, model),
                });
            }
            state.thinking.push_str(reasoning);
            events.push(AssistantMessageEvent::ThinkingDelta {
                partial: None,
                delta: reasoning.to_string(),
            });
        }
        if let Some(text) = delta.get("content").and_then(Value::as_str)
            && !text.is_empty()
        {
            if state.open_block != Some(OpenBlock::Text) {
                close_open_block(state, model, &mut events);
                state.open_block = Some(OpenBlock::Text);
                events.push(AssistantMessageEvent::TextStart {
                    partial: build_partial(state, model),
                });
            }
            state.text.push_str(text);
            events.push(AssistantMessageEvent::TextDelta {
                partial: None,
                delta: text.to_string(),
            });
        }
        if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for tc in tool_calls {
                let index = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                // A malformed upstream index must not drive unbounded
                // allocation through the growth loop below.
                if index >= MAX_TOOL_CALLS {
                    continue;
                }
                while state.function_calls.len() <= index {
                    state.function_calls.push(PartialFunctionCall::default());
                }
                if state.open_block != Some(OpenBlock::Call(index)) {
                    close_open_block(state, model, &mut events);
                    state.open_block = Some(OpenBlock::Call(index));
                    events.push(AssistantMessageEvent::FunctioncallStart {
                        partial: build_partial(state, model),
                    });
                }
                let entry = &mut state.function_calls[index];
                if let Some(id) = tc.get("id").and_then(Value::as_str)
                    && !id.is_empty()
                {
                    entry.id = id.to_string();
                }
                if let Some(name) = tc.pointer("/function/name").and_then(Value::as_str)
                    && !name.is_empty()
                {
                    entry.function_id = decode_tool_name(name);
                }
                if let Some(args) = tc.pointer("/function/arguments").and_then(Value::as_str)
                    && !args.is_empty()
                {
                    state.function_calls[index].args_json.push_str(args);
                    events.push(AssistantMessageEvent::FunctioncallDelta {
                        partial: None,
                        delta: args.to_string(),
                        id: state.function_calls[index].id.clone(),
                        arguments_preview: None,
                    });
                }
            }
        }
    }

    if let Some(finish) = choice.get("finish_reason").and_then(Value::as_str) {
        state.stop_reason = map_finish_reason(finish);
        state.terminated = true;
        state.native_stop_reason = Some(finish.to_string());
        if finish == "content_filter" {
            state.warnings.push(
                "openrouter filtered the completion (finish_reason: content_filter)".to_string(),
            );
        }
        close_open_block(state, model, &mut events);
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standard_endpoint_serving_a_fast_request_warns_once() {
        let mut state = PartialState::new(vec![]).with_fast(Some(FastRequest::new(None)));
        let chunk = serde_json::json!({ "service_tier": "default", "choices": [] });
        handle_chunk(&chunk, &mut state, "m");
        handle_chunk(&chunk, &mut state, "m");
        assert_eq!(state.warnings.len(), 1);
        let mut served = PartialState::new(vec![]).with_fast(Some(FastRequest::new(None)));
        handle_chunk(
            &serde_json::json!({ "service_tier": "priority", "choices": [] }),
            &mut served,
            "m",
        );
        assert!(served.warnings.is_empty());
    }
    use serde_json::json;

    fn run(chunks: &[Value]) -> (PartialState, Vec<AssistantMessageEvent>) {
        let mut state = PartialState::new(vec![]);
        let mut events = Vec::new();
        for c in chunks {
            events.extend(handle_chunk(c, &mut state, "openrouter/vendor/model-x"));
        }
        (state, events)
    }

    fn tags(events: &[AssistantMessageEvent]) -> Vec<&'static str> {
        events
            .iter()
            .map(|e| match e {
                AssistantMessageEvent::Usage { .. } => "usage",
                AssistantMessageEvent::ThinkingStart { .. } => "thinking_start",
                AssistantMessageEvent::ThinkingDelta { .. } => "thinking_delta",
                AssistantMessageEvent::ThinkingEnd { .. } => "thinking_end",
                AssistantMessageEvent::TextStart { .. } => "text_start",
                AssistantMessageEvent::TextDelta { .. } => "text_delta",
                AssistantMessageEvent::TextEnd { .. } => "text_end",
                AssistantMessageEvent::FunctioncallStart { .. } => "functioncall_start",
                AssistantMessageEvent::FunctioncallDelta { .. } => "functioncall_delta",
                AssistantMessageEvent::FunctioncallEnd { .. } => "functioncall_end",
                AssistantMessageEvent::Error { .. } => "error",
                _ => "other",
            })
            .collect()
    }

    #[test]
    fn text_stream_produces_start_delta_end_and_final_content() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"He"}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"llo"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
            json!({"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":2,
                "prompt_tokens_details":{"cached_tokens":4},
                "completion_tokens_details":{"reasoning_tokens":0}}}),
        ]);
        assert_eq!(
            tags(&events),
            vec![
                "text_start",
                "text_delta",
                "text_delta",
                "text_end",
                "usage"
            ]
        );
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(
            final_msg.content,
            vec![ContentBlock::Text {
                text: "Hello".into()
            }]
        );
        assert_eq!(final_msg.stop_reason, StopReason::End);
        assert_eq!(final_msg.native_stop_reason.as_deref(), Some("stop"));
        let usage = final_msg.usage.unwrap();
        assert_eq!(usage.input, Some(8));
        assert_eq!(usage.output, Some(2));
        assert_eq!(usage.cache_read, Some(4));
        assert_eq!(usage.reasoning, Some(0));
    }

    #[test]
    fn cache_read_and_write_are_disjoint_from_input_with_saturation() {
        let mut usage = Usage::default();
        merge_usage(
            &json!({
                "prompt_tokens": 8,
                "prompt_tokens_details": {
                    "cached_tokens": 6,
                    "cache_write_tokens": 4,
                },
                "cost": 0.00014,
            }),
            &mut usage,
        );
        assert_eq!(usage.input, Some(0));
        assert_eq!(usage.cache_read, Some(6));
        assert_eq!(usage.cache_write, Some(4));
        assert_eq!(usage.cost_usd, Some(0.00014));
    }

    #[test]
    fn normalized_reasoning_streams_as_thinking_then_text_closes_it() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"role":"assistant","reasoning":"Let me"}}]}),
            json!({"choices":[{"index":0,"delta":{"reasoning":" think"}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"Answer"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        ]);
        assert_eq!(
            tags(&events),
            vec![
                "thinking_start",
                "thinking_delta",
                "thinking_delta",
                "thinking_end",
                "text_start",
                "text_delta",
                "text_end",
            ]
        );
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        // Thinking block precedes the answer Text block.
        assert_eq!(
            final_msg.content,
            vec![
                ContentBlock::Thinking {
                    text: "Let me think".into(),
                    signature: None,
                },
                ContentBlock::Text {
                    text: "Answer".into()
                },
            ]
        );
    }

    #[test]
    fn legacy_reasoning_content_field_is_honored_too() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"reasoning_content":"hmm"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        ]);
        assert_eq!(
            tags(&events),
            vec!["thinking_start", "thinking_delta", "thinking_end"]
        );
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(
            final_msg.content,
            vec![ContentBlock::Thinking {
                text: "hmm".into(),
                signature: None,
            }]
        );
    }

    #[test]
    fn tool_call_stream_decodes_name_and_parses_args() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_1","type":"function","function":{"name":"shell__exec","arguments":""}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"{\"cmd\":"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"\"ls\"}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        assert_eq!(tags(&events)[0], "functioncall_start");
        assert_eq!(*tags(&events).last().unwrap(), "functioncall_end");
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(final_msg.stop_reason, StopReason::FunctionCall);
        assert_eq!(final_msg.native_stop_reason.as_deref(), Some("tool_calls"));
        match &final_msg.content[0] {
            ContentBlock::FunctionCall {
                id,
                function_id,
                arguments,
            } => {
                assert_eq!(id, "call_1");
                assert_eq!(function_id, "shell::exec");
                assert_eq!(arguments["cmd"], "ls");
            }
            other => panic!("want function_call, got {other:?}"),
        }
    }

    #[test]
    fn text_then_tool_calls_closes_text_block_first() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"content":"Let me check."}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_1","function":{"name":"web__fetch","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        assert_eq!(
            tags(&events),
            vec![
                "text_start",
                "text_delta",
                "text_end",
                "functioncall_start",
                "functioncall_delta",
                "functioncall_end"
            ]
        );
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(final_msg.content.len(), 2, "text block then function call");
    }

    #[test]
    fn parallel_tool_calls_emit_start_per_index() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_a","function":{"name":"f__a","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":1,"id":"call_b","function":{"name":"f__b","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        let starts = tags(&events)
            .iter()
            .filter(|t| **t == "functioncall_start")
            .count();
        assert_eq!(starts, 2);
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(final_msg.content.len(), 2);
    }

    #[test]
    fn absurd_tool_call_index_is_dropped_not_allocated() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":4_000_000_000u64,"id":"call_evil","function":{"name":"f__x","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_ok","function":{"name":"f__ok","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        // the malformed index produced no events and no allocation; the valid
        // call still streams normally
        let final_msg = build_final(&state, "m");
        assert_eq!(final_msg.content.len(), 1);
        match &final_msg.content[0] {
            ContentBlock::FunctionCall { id, .. } => assert_eq!(id, "call_ok"),
            other => panic!("want function_call, got {other:?}"),
        }
        let starts = tags(&events)
            .iter()
            .filter(|t| **t == "functioncall_start")
            .count();
        assert_eq!(starts, 1);
    }

    #[test]
    fn content_filter_maps_to_end_with_warning() {
        let (state, _) = run(&[
            json!({"choices":[{"index":0,"delta":{"content":"par"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"content_filter"}]}),
        ]);
        let final_msg = build_final(&state, "openrouter/vendor/model-x");
        assert_eq!(final_msg.stop_reason, StopReason::End);
        assert_eq!(
            final_msg.native_stop_reason.as_deref(),
            Some("content_filter")
        );
        assert!(final_msg.warnings.unwrap()[0].contains("content_filter"));
    }

    #[test]
    fn mid_stream_error_chunk_is_terminal_with_partial_content() {
        let (_, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"content":"par"}}]}),
            json!({"error":{"code":502,"message":"Provider returned error"}}),
        ]);
        let last = events.last().unwrap();
        assert!(last.is_terminal());
        match last {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.stop_reason, StopReason::Error);
                assert_eq!(
                    error.error_message.as_deref(),
                    Some("Provider returned error")
                );
                assert_eq!(error.error_kind, Some(ErrorKind::Transient));
                assert!(matches!(&error.content[0], ContentBlock::Text { text } if text == "par"));
            }
            other => panic!("want error frame, got {other:?}"),
        }
    }

    #[test]
    fn billed_cost_lands_on_cost_usd() {
        let (state, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"content":"Hi"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
            json!({"choices":[],"usage":{
                "prompt_tokens":10,"completion_tokens":4,"cost":0.00014,
                "prompt_tokens_details":{"cached_tokens":6,"cache_write_tokens":2}}}),
        ]);
        assert_eq!(*tags(&events).last().unwrap(), "usage");
        let usage = build_final(&state, "m").usage.unwrap();
        assert_eq!(usage.cost_usd, Some(0.00014));
        assert_eq!(usage.cache_read, Some(6));
        assert_eq!(usage.cache_write, Some(2));
    }

    #[test]
    fn malformed_and_empty_chunks_are_ignored() {
        let (_, events) = run(&[
            json!({"no_choices": true}),
            json!({"choices": []}),
            json!({"choices":[{"index":0}]}),
            json!({"choices":[{"index":0,"delta":{"content":""}}]}),
        ]);
        assert!(events.is_empty());
    }

    #[test]
    fn warnings_ride_the_final_message() {
        let state = PartialState::new(vec!["response_format degraded".into()]);
        let final_msg = build_final(&state, "m");
        assert_eq!(
            final_msg.warnings,
            Some(vec!["response_format degraded".to_string()])
        );
    }

    #[test]
    fn synthetic_error_event_shape() {
        let ev = synthetic_error_event("boom", "openrouter/vendor/model-x", ErrorKind::RateLimited);
        match ev {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
                assert_eq!(error.stop_reason, StopReason::Error);
                assert_eq!(error.provider, "openrouter");
            }
            other => panic!("want error, got {other:?}"),
        }
    }
}

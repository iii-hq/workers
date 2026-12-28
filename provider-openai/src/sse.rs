//! OpenAI Chat Completions chunks and Responses events →
//! AssistantMessageEvent state machine. [DONE] is the upstream pump's concern.
use crate::errors::classify;
use crate::wire::names::decode_tool_name;
use crate::{PROVIDER_ID, now_ms};
use llm_router::chat::speed::FastRequest;
use llm_router::provider_scaffold::sse_transport::{StreamEndView, arguments_incomplete};
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind, StopReason, Usage};
use llm_router::types::messages::{AssistantMessage, AssistantRoleTag};
use serde_json::Value;

/// Upper bound on parallel tool calls in one assistant turn. `api_url` is
/// operator-overridable, so the stream's `index` is untrusted input and must
/// not size the Vec.
const MAX_TOOL_CALLS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenBlock {
    Text,
    Thinking,
    Call(usize),
}

#[derive(Debug, Default)]
struct PartialFunctionCall {
    id: String,
    function_id: String,
    args_json: String,
}

pub struct PartialState {
    /// One entry per assistant `message` output item, in stream order, with
    /// the number of call slots before it.
    texts: Vec<(usize, String)>,
    thinking: String,
    function_calls: Vec<PartialFunctionCall>,
    open_block: Option<OpenBlock>,
    usage: Usage,
    usage_seen: bool,
    stop_reason: StopReason,
    native_stop_reason: Option<String>,
    error_message: Option<String>,
    warnings: Vec<String>,
    terminated: bool,
    /// Set when the request asked for fast mode (`service_tier: priority`).
    fast: Option<FastRequest>,
}

impl PartialState {
    /// Track the served tier of a fast-mode request.
    pub fn with_fast(mut self, fast: Option<FastRequest>) -> Self {
        self.fast = fast;
        self
    }

    /// Fold a reported `service_tier` (chunk-level on Chat Completions,
    /// `response.service_tier` on Responses).
    fn note_service_tier(&mut self, tier: Option<&Value>) {
        let (Some(fast), Some(tier)) = (self.fast.as_mut(), tier.and_then(Value::as_str)) else {
            return;
        };
        if let Some(warning) = fast.note_tier(tier) {
            self.warnings.push(warning);
        }
    }

    /// Price usage served on the fast tier on the fast card (when known).
    fn price_fast(&mut self) {
        if let Some(fast) = &self.fast {
            fast.price(&mut self.usage);
        }
    }
    pub fn new(warnings: Vec<String>) -> Self {
        PartialState {
            texts: Vec::new(),
            thinking: String::new(),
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

    pub fn has_content(&self) -> bool {
        self.texts.iter().any(|(_, t)| !t.is_empty())
            || !self.thinking.is_empty()
            || !self.function_calls.is_empty()
    }
}

impl StreamEndView for PartialState {
    fn saw_terminator(&self) -> bool {
        self.terminated
    }

    fn has_content(&self) -> bool {
        PartialState::has_content(self)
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
    if !state.thinking.is_empty() {
        out.push(ContentBlock::Thinking {
            text: state.thinking.clone(),
            signature: None,
        });
    }
    // Text blocks keep their stream position among the calls. The only empty
    // one is the block its own TextStart just opened, and it sits past every
    // call, so readers seed it as the open block.
    let mut texts = state.texts.iter().peekable();
    for (i, fc) in state.function_calls.iter().enumerate() {
        while let Some((_, text)) = texts.next_if(|(at, _)| *at <= i) {
            out.push(ContentBlock::Text { text: text.clone() });
        }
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
    out.extend(texts.map(|(_, text)| ContentBlock::Text { text: text.clone() }));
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
    // `Usage.input` is the cache-MISS slice, disjoint from `cache_read`
    // (pricing bills the splits additively). The wire's `prompt_tokens` is a
    // TOTAL that includes the cached slice, so the miss slice is derived —
    // mapping the total verbatim would bill the cached prefix twice.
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
        .or_else(|| raw.pointer("/output_tokens_details/reasoning_tokens"))
        .and_then(Value::as_u64)
    {
        into.reasoning = Some(v);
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
        Some(OpenBlock::Text) => events.push(AssistantMessageEvent::TextEnd {
            partial: build_partial(state, model),
        }),
        Some(OpenBlock::Thinking) => events.push(AssistantMessageEvent::ThinkingEnd {
            partial: build_partial(state, model),
        }),
        Some(OpenBlock::Call(_)) => events.push(AssistantMessageEvent::FunctioncallEnd {
            partial: build_partial(state, model),
        }),
        None => {}
    }
}

fn open_text(state: &mut PartialState, model: &str, events: &mut Vec<AssistantMessageEvent>) {
    if state.open_block != Some(OpenBlock::Text) {
        close_open_block(state, model, events);
        state.open_block = Some(OpenBlock::Text);
        // Text only reopens after another block (a new message item, or text
        // after a tool call), so each reopen starts its own Text block.
        state
            .texts
            .push((state.function_calls.len(), String::new()));
        events.push(AssistantMessageEvent::TextStart {
            partial: build_partial(state, model),
        });
    }
}

/// Process one parsed Chat Completions chunk into 0+ AssistantMessageEvents.
pub fn handle_chunk(
    chunk: &Value,
    state: &mut PartialState,
    model: &str,
) -> Vec<AssistantMessageEvent> {
    if chunk.get("type").and_then(Value::as_str).is_some() {
        return handle_responses_event(chunk, state, model);
    }
    let mut events = Vec::new();

    // Mid-stream error envelope (some gateways send {"error": {...}} as a
    // chunk): terminal error frame carrying the partial content.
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

    state.note_service_tier(chunk.get("service_tier"));
    if let Some(usage) = chunk.get("usage").filter(|u| u.is_object()) {
        merge_usage(usage, &mut state.usage);
        state.price_fast();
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
        if let Some(text) = delta.get("content").and_then(Value::as_str)
            && !text.is_empty()
        {
            open_text(state, model, &mut events);
            if let Some((_, last)) = state.texts.last_mut() {
                last.push_str(text);
            }
            events.push(AssistantMessageEvent::TextDelta {
                partial: None,
                delta: text.to_string(),
            });
        }
        if let Some(tool_calls) = delta.get("tool_calls").and_then(Value::as_array) {
            for tc in tool_calls {
                let index = tc.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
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
        state.terminated = true;
        state.stop_reason = map_finish_reason(finish);
        state.native_stop_reason = Some(finish.to_string());
        if finish == "content_filter" {
            state
                .warnings
                .push("openai filtered the completion (finish_reason: content_filter)".to_string());
        }
        close_open_block(state, model, &mut events);
    }
    events
}

fn string_delta(event: &Value) -> &str {
    event
        .get("delta")
        .and_then(|delta| {
            delta
                .as_str()
                .or_else(|| delta.get("text").and_then(Value::as_str))
        })
        .or_else(|| event.get("text").and_then(Value::as_str))
        .unwrap_or("")
}

fn responses_usage(event: &Value, state: &mut PartialState) {
    state.note_service_tier(event.pointer("/response/service_tier"));
    let usage = event
        .get("usage")
        .or_else(|| event.pointer("/response/usage"));
    if let Some(usage) = usage.filter(|usage| usage.is_object()) {
        merge_usage(usage, &mut state.usage);
        state.price_fast();
        state.usage_seen = true;
    }
}

/// The kind of an `error` or `response.failed` event. An `error` event can
/// hold its `code` itself, with no `error` object around it.
fn responses_error_kind(event: &Value) -> ErrorKind {
    let error = event
        .get("error")
        .or_else(|| event.pointer("/response/error"))
        .unwrap_or(event);
    classify(None, &serde_json::json!({ "error": error }).to_string())
}

fn ensure_function_call(state: &mut PartialState, index: usize) -> &mut PartialFunctionCall {
    while state.function_calls.len() <= index {
        state.function_calls.push(PartialFunctionCall::default());
    }
    &mut state.function_calls[index]
}

fn handle_responses_event(
    event: &Value,
    state: &mut PartialState,
    model: &str,
) -> Vec<AssistantMessageEvent> {
    let mut events = Vec::new();
    let name = event.get("type").and_then(Value::as_str).unwrap_or("");

    match name {
        "response.created" | "response.in_progress" => {}
        "response.output_item.added" => {
            let Some(item) = event.get("item").or_else(|| event.get("output_item")) else {
                return events;
            };
            if item.get("type").and_then(Value::as_str) != Some("function_call") {
                return events;
            }
            let index = event
                .get("output_index")
                .and_then(Value::as_u64)
                .unwrap_or(state.function_calls.len() as u64) as usize;
            if index >= MAX_TOOL_CALLS {
                return events;
            }
            let call = ensure_function_call(state, index);
            call.id = item
                .get("call_id")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            call.function_id = item
                .get("name")
                .and_then(Value::as_str)
                .map(decode_tool_name)
                .unwrap_or_default();
            close_open_block(state, model, &mut events);
            state.open_block = Some(OpenBlock::Call(index));
            events.push(AssistantMessageEvent::FunctioncallStart {
                partial: build_partial(state, model),
            });
        }
        "response.output_text.delta" => {
            let delta = string_delta(event);
            if delta.is_empty() {
                return events;
            }
            open_text(state, model, &mut events);
            if let Some((_, last)) = state.texts.last_mut() {
                last.push_str(delta);
            }
            events.push(AssistantMessageEvent::TextDelta {
                partial: None,
                delta: delta.to_string(),
            });
        }
        "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
            let delta = string_delta(event);
            if delta.is_empty() {
                return events;
            }
            if state.open_block != Some(OpenBlock::Thinking) {
                close_open_block(state, model, &mut events);
                state.open_block = Some(OpenBlock::Thinking);
                events.push(AssistantMessageEvent::ThinkingStart {
                    partial: build_partial(state, model),
                });
            }
            state.thinking.push_str(delta);
            events.push(AssistantMessageEvent::ThinkingDelta {
                partial: None,
                delta: delta.to_string(),
            });
        }
        "response.function_call_arguments.delta" => {
            let delta = string_delta(event);
            if delta.is_empty() {
                return events;
            }
            let index = event
                .get("output_index")
                .and_then(Value::as_u64)
                .unwrap_or_else(|| state.function_calls.len().saturating_sub(1) as u64)
                as usize;
            if index >= MAX_TOOL_CALLS {
                return events;
            }
            if state.open_block != Some(OpenBlock::Call(index)) {
                close_open_block(state, model, &mut events);
                state.open_block = Some(OpenBlock::Call(index));
                events.push(AssistantMessageEvent::FunctioncallStart {
                    partial: build_partial(state, model),
                });
            }
            let call = ensure_function_call(state, index);
            call.args_json.push_str(delta);
            let id = call.id.clone();
            events.push(AssistantMessageEvent::FunctioncallDelta {
                partial: None,
                delta: delta.to_string(),
                id,
                arguments_preview: None,
            });
        }
        "response.output_item.done" => {
            let item = event.get("item");
            // The message item ended: its finished text is authoritative over
            // the deltas, and the next message's text opens a new block.
            if state.open_block == Some(OpenBlock::Text)
                && item.and_then(|i| i.get("type")).and_then(Value::as_str) == Some("message")
            {
                let done: String = item
                    .and_then(|i| i.get("content"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|p| p.get("type").and_then(Value::as_str) == Some("output_text"))
                    .filter_map(|p| p.get("text").and_then(Value::as_str))
                    .collect();
                if let (false, Some((_, text))) = (done.is_empty(), state.texts.last_mut()) {
                    *text = done;
                }
                close_open_block(state, model, &mut events);
            }
            if let Some(item) = item
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
            {
                let index = event
                    .get("output_index")
                    .and_then(Value::as_u64)
                    .unwrap_or_else(|| state.function_calls.len().saturating_sub(1) as u64)
                    as usize;
                if index >= MAX_TOOL_CALLS {
                    return events;
                }
                let call = ensure_function_call(state, index);
                if let Some(arguments) = item.get("arguments").and_then(Value::as_str) {
                    call.args_json = arguments.to_string();
                }
            }
        }
        "response.completed" => {
            state.terminated = true;
            responses_usage(event, state);
            state.stop_reason = if state.function_calls.is_empty() {
                StopReason::End
            } else {
                StopReason::FunctionCall
            };
            close_open_block(state, model, &mut events);
            events.push(AssistantMessageEvent::Stop {
                stop_reason: state.stop_reason,
                error_message: None,
                error_kind: None,
            });
            events.push(AssistantMessageEvent::Done {
                message: build_final(state, model),
            });
        }
        "response.incomplete" => {
            state.terminated = true;
            responses_usage(event, state);
            let reason = event
                .pointer("/response/incomplete_details/reason")
                .and_then(Value::as_str)
                .unwrap_or("incomplete");
            if reason == "max_output_tokens" {
                state.stop_reason = StopReason::Length;
                state.native_stop_reason = Some(reason.to_string());
                close_open_block(state, model, &mut events);
                events.push(AssistantMessageEvent::Stop {
                    stop_reason: StopReason::Length,
                    error_message: None,
                    error_kind: None,
                });
                events.push(AssistantMessageEvent::Done {
                    message: build_final(state, model),
                });
            } else {
                let message = format!("OpenAI response incomplete: {reason}");
                state.stop_reason = StopReason::Error;
                state.error_message = Some(message.clone());
                let mut error = build_final(state, model);
                error.error_kind = Some(classify(None, &message));
                events.push(AssistantMessageEvent::Error { error });
            }
        }
        "error" | "response.failed" => {
            let message = event
                .pointer("/error/message")
                .or_else(|| event.pointer("/response/error/message"))
                .and_then(Value::as_str)
                .or_else(|| event.get("message").and_then(Value::as_str))
                .unwrap_or("OpenAI response failed")
                .to_string();
            state.stop_reason = StopReason::Error;
            state.error_message = Some(message.clone());
            let mut error = build_final(state, model);
            error.error_kind = Some(responses_error_kind(event));
            events.push(AssistantMessageEvent::Error { error });
        }
        _ => {}
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::model::Pricing;

    fn fast_state(card: Option<Pricing>) -> PartialState {
        PartialState::new(vec![]).with_fast(Some(FastRequest::new(card)))
    }

    fn completed(tier: &str) -> Value {
        serde_json::json!({
            "type": "response.completed",
            "response": {
                "service_tier": tier,
                "usage": { "input_tokens": 1_000_000, "output_tokens": 1_000_000 },
            },
        })
    }

    fn final_message(events: &[AssistantMessageEvent]) -> AssistantMessage {
        events
            .iter()
            .find_map(|e| match e {
                AssistantMessageEvent::Done { message } => Some(message.clone()),
                _ => None,
            })
            .expect("a done frame")
    }

    #[test]
    fn usage_served_on_the_priority_tier_bills_on_the_fast_card() {
        let card = Pricing {
            input: Some(3.5),
            output: Some(28.0),
            cache_read: Some(0.35),
            cache_write: None,
            tiers: None,
        };
        let mut state = fast_state(Some(card));
        let events = handle_chunk(&completed("priority"), &mut state, "gpt-5.2");
        let message = final_message(&events);
        assert!((message.usage.unwrap().cost_usd.unwrap() - 31.5).abs() < 1e-9);
        assert!(message.warnings.is_none());
    }

    #[test]
    fn a_downgraded_fast_request_warns_and_leaves_standard_pricing() {
        let card = Pricing {
            input: Some(3.5),
            output: Some(28.0),
            cache_read: None,
            cache_write: None,
            tiers: None,
        };
        let mut state = fast_state(Some(card));
        let message = final_message(&handle_chunk(&completed("default"), &mut state, "gpt-5.2"));
        assert!(message.usage.unwrap().cost_usd.is_none());
        let warnings = message.warnings.unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("downgraded"), "{warnings:?}");
    }

    #[test]
    fn a_standard_request_ignores_the_reported_tier() {
        let mut state = PartialState::new(vec![]);
        let message = final_message(&handle_chunk(&completed("default"), &mut state, "gpt-5.2"));
        assert!(message.warnings.is_none());
        assert!(message.usage.unwrap().cost_usd.is_none());
    }

    #[test]
    fn chat_chunks_report_the_tier_at_the_top_level() {
        let card = Pricing {
            input: Some(1.0),
            output: Some(1.0),
            cache_read: None,
            cache_write: None,
            tiers: None,
        };
        let mut state = fast_state(Some(card));
        let chunk = serde_json::json!({
            "service_tier": "priority",
            "choices": [],
            "usage": { "prompt_tokens": 1_000_000, "completion_tokens": 0 },
        });
        let events = handle_chunk(&chunk, &mut state, "gpt-5.2");
        let usage = events.iter().find_map(|e| match e {
            AssistantMessageEvent::Usage { usage } => Some(usage.clone()),
            _ => None,
        });
        assert!((usage.unwrap().cost_usd.unwrap() - 1.0).abs() < 1e-9);
    }
    use serde_json::json;

    fn run(chunks: &[Value]) -> (PartialState, Vec<AssistantMessageEvent>) {
        let mut state = PartialState::new(vec![]);
        let mut events = Vec::new();
        for c in chunks {
            events.extend(handle_chunk(c, &mut state, "gpt-test"));
        }
        (state, events)
    }

    fn tags(events: &[AssistantMessageEvent]) -> Vec<&'static str> {
        events
            .iter()
            .map(|e| match e {
                AssistantMessageEvent::Usage { .. } => "usage",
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
        let final_msg = build_final(&state, "gpt-test");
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
    fn usage_keeps_cache_reads_and_writes_disjoint_from_input() {
        let (state, _) = run(&[json!({"choices":[],"usage":{
            "prompt_tokens":12,
            "prompt_tokens_details":{"cached_tokens":6,"cache_write_tokens":2}
        }})]);
        let usage = build_final(&state, "gpt-test").usage.unwrap();
        assert_eq!(usage.input, Some(4));
        assert_eq!(usage.cache_read, Some(6));
        assert_eq!(usage.cache_write, Some(2));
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
        let final_msg = build_final(&state, "gpt-test");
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
        let final_msg = build_final(&state, "gpt-test");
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
        let final_msg = build_final(&state, "gpt-test");
        assert_eq!(final_msg.content.len(), 2);
    }

    #[test]
    fn oversized_tool_call_index_does_not_size_the_vec() {
        let (state, _) = run(&[
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":u64::MAX,"id":"call_a","function":{"name":"f__a","arguments":"{}"}}]}}]}),
            json!({"type":"response.output_item.added","output_index":u64::MAX,"item":{
                "type":"function_call","call_id":"call_b","name":"f__b"}}),
        ]);
        assert!(state.function_calls.is_empty());
    }

    #[test]
    fn interleaved_tool_call_deltas_carry_their_call_id() {
        let (_, events) = run(&[
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"call_a","function":{"name":"f__a","arguments":"{\"x\":"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":1,"id":"call_b","function":{"name":"f__b","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"1}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ]);
        let ids: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                AssistantMessageEvent::FunctioncallDelta { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        // The last delta belongs to call_a even though call_b opened after it.
        assert_eq!(ids, vec!["call_a", "call_b", "call_a"]);
    }

    #[test]
    fn content_filter_maps_to_end_with_warning() {
        let (state, _) = run(&[
            json!({"choices":[{"index":0,"delta":{"content":"par"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"content_filter"}]}),
        ]);
        let final_msg = build_final(&state, "gpt-test");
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
            json!({"error":{"message":"The server is overloaded","type":"server_error"}}),
        ]);
        let last = events.last().unwrap();
        assert!(last.is_terminal());
        match last {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.stop_reason, StopReason::Error);
                assert_eq!(
                    error.error_message.as_deref(),
                    Some("The server is overloaded")
                );
                assert_eq!(error.error_kind, Some(ErrorKind::Transient));
                assert!(matches!(&error.content[0], ContentBlock::Text { text } if text == "par"));
            }
            other => panic!("want error frame, got {other:?}"),
        }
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
        let ev = synthetic_error_event("boom", "gpt-test", ErrorKind::RateLimited);
        match ev {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_kind, Some(ErrorKind::RateLimited));
                assert_eq!(error.stop_reason, StopReason::Error);
                assert_eq!(error.provider, "openai");
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[test]
    fn responses_text_and_usage_complete_the_stream() {
        let (state, events) = run(&[
            json!({"type":"response.created"}),
            json!({"type":"response.output_text.delta","delta":"Hello"}),
            json!({"type":"response.completed","response":{"usage":{
                "input_tokens":12,
                "output_tokens":2,
                "input_tokens_details":{"cached_tokens":4},
                "output_tokens_details":{"reasoning_tokens":1}
            }}}),
        ]);
        assert!(matches!(
            events.last(),
            Some(AssistantMessageEvent::Done { .. })
        ));
        assert_eq!(events.iter().filter(|event| event.is_terminal()).count(), 1);
        let final_message = build_final(&state, "gpt-test");
        assert!(
            matches!(&final_message.content[0], ContentBlock::Text { text } if text == "Hello")
        );
        let usage = final_message.usage.unwrap();
        assert_eq!(usage.input, Some(8));
        assert_eq!(usage.output, Some(2));
        assert_eq!(usage.cache_read, Some(4));
        assert_eq!(usage.reasoning, Some(1));
    }

    #[test]
    fn responses_credit_exhaustion_events_are_permanent() {
        let message = "You have no credits remaining.";
        let events = [
            json!({
                "type": "error",
                "error": {
                    "type": "insufficient_quota",
                    "code": "credit_balance_exhausted",
                    "message": message,
                    "param": null
                }
            }),
            json!({
                "type": "response.failed",
                "response": {
                    "status": "failed",
                    "error": {
                        "code": "credit_balance_exhausted",
                        "message": message
                    }
                }
            }),
            json!({
                "type": "error",
                "code": "credit_balance_exhausted",
                "message": message,
                "param": null
            }),
        ];

        for event in events {
            let (_, emitted) = run(&[event]);
            assert_eq!(emitted.len(), 1);
            match &emitted[0] {
                AssistantMessageEvent::Error { error } => {
                    assert_eq!(error.error_kind, Some(ErrorKind::Permanent));
                    assert_eq!(error.error_message.as_deref(), Some(message));
                }
                other => panic!("want permanent error frame, got {other:?}"),
            }
        }
    }

    #[test]
    fn responses_function_call_uses_output_index_and_call_id() {
        let (state, events) = run(&[
            json!({"type":"response.output_item.added","output_index":0,"item":{
                "type":"function_call","call_id":"call_1","name":"shell__exec"
            }}),
            json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":"{\"cmd\":"}),
            json!({"type":"response.function_call_arguments.delta","output_index":0,"delta":"\"ls\"}"}),
            json!({"type":"response.completed"}),
        ]);
        assert!(matches!(
            events.last(),
            Some(AssistantMessageEvent::Done { .. })
        ));
        let final_message = build_final(&state, "gpt-test");
        assert_eq!(final_message.stop_reason, StopReason::FunctionCall);
        match &final_message.content[0] {
            ContentBlock::FunctionCall {
                id,
                function_id,
                arguments,
            } => {
                assert_eq!(id, "call_1");
                assert_eq!(function_id, "shell::exec");
                assert_eq!(arguments["cmd"], "ls");
            }
            other => panic!("want function call, got {other:?}"),
        }
    }

    fn texts(message: &AssistantMessage) -> Vec<String> {
        message
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    /// A Responses stream can carry several assistant `message` output items
    /// (a preamble, then the answer); each is its own text block, never glued
    /// onto the previous one, neither in the Done message nor in the live
    /// view readers rebuild from the frames.
    #[test]
    fn each_message_output_item_is_its_own_text_block() {
        let item_done = |text: &str| {
            json!({"type":"response.output_item.done","item":{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":text}]}})
        };
        let chunks = [
            json!({"type":"response.output_item.added","item":{"type":"message","id":"msg_1","content":[]}}),
            json!({"type":"response.output_text.delta","item_id":"msg_1","delta":"Looking."}),
            item_done("Looking."),
            json!({"type":"response.output_item.added","item":{"type":"message","id":"msg_2","content":[]}}),
            json!({"type":"response.output_text.delta","item_id":"msg_2","delta":"Done."}),
            item_done("Done."),
            json!({"type":"response.completed"}),
        ];
        let mut state = PartialState::new(vec![]);
        let mut live = llm_router::chat::accumulate::PartialAccumulator::default();
        let mut events = Vec::new();
        for chunk in &chunks {
            for event in handle_chunk(chunk, &mut state, "gpt-6-luna") {
                live.apply(&event);
                for text in texts(&live.current().unwrap()) {
                    assert!(
                        "Looking.".starts_with(&text) || "Done.".starts_with(&text),
                        "live view glued items: {text:?}"
                    );
                }
                events.push(event);
            }
        }
        assert_eq!(texts(&live.current().unwrap()), vec!["Looking.", "Done."]);
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done, got {:?}", events.last());
        };
        assert_eq!(texts(message), vec!["Looking.", "Done."]);
    }

    #[test]
    fn finished_message_item_text_replaces_its_deltas() {
        let (_, events) = run(&[
            json!({"type":"response.output_text.delta","delta":"Hi."}),
            json!({"type":"response.output_text.delta","delta":"Hi."}),
            json!({"type":"response.output_item.done","item":{"type":"message","content":[
                {"type":"output_text","text":"Hi."}
            ]}}),
            json!({"type":"response.completed"}),
        ]);
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done, got {:?}", events.last());
        };
        assert_eq!(texts(message), vec!["Hi."]);
    }

    /// Text that resumes after a tool call is its own block after that call,
    /// and the live view never holds a stray empty Text block while it
    /// streams nor reorders the blocks when the text closes.
    #[test]
    fn chat_text_after_a_tool_call_is_its_own_block() {
        let chunks = [
            json!({"choices":[{"index":0,"delta":{"content":"A"}}]}),
            json!({"choices":[{"index":0,"delta":{"tool_calls":[
                {"index":0,"id":"c1","function":{"name":"web__fetch","arguments":"{}"}}]}}]}),
            json!({"choices":[{"index":0,"delta":{"content":"B"}}]}),
            json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ];
        let mut state = PartialState::new(vec![]);
        let mut live = llm_router::chat::accumulate::PartialAccumulator::default();
        for chunk in &chunks {
            for event in handle_chunk(chunk, &mut state, "gpt-test") {
                live.apply(&event);
                let view = live.current().unwrap();
                assert!(
                    !view
                        .content
                        .iter()
                        .any(|b| matches!(b, ContentBlock::Text { text } if text.is_empty())),
                    "live view holds an empty text block: {:?}",
                    view.content
                );
            }
        }
        let message = build_final(&state, "gpt-test");
        assert!(
            matches!(
                &message.content[..],
                [
                    ContentBlock::Text { text: a },
                    ContentBlock::FunctionCall { id, .. },
                    ContentBlock::Text { text: b },
                ] if a == "A" && b == "B" && id == "c1"
            ),
            "{:?}",
            message.content
        );
        assert_eq!(live.current().unwrap().content, message.content);
    }

    #[test]
    fn responses_max_output_tokens_maps_to_length() {
        let (state, events) = run(&[
            json!({"type":"response.output_text.delta","delta":"partial"}),
            json!({"type":"response.incomplete","response":{
                "incomplete_details":{"reason":"max_output_tokens"}
            }}),
        ]);
        assert!(matches!(
            events.last(),
            Some(AssistantMessageEvent::Done { .. })
        ));
        assert_eq!(state.stop_reason, StopReason::Length);
        assert_eq!(
            state.native_stop_reason.as_deref(),
            Some("max_output_tokens")
        );
    }
}

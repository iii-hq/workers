//! OpenAI Responses SSE event → AssistantMessageEvent state machine. Pure:
//! consumes one parsed event `data` object at a time (keyed off its `type`),
//! threads it through PartialState, returns 0+ events. Keeps the same public
//! API as the Chat Completions provider so `upstream.rs` is unchanged.
//! Unknown event types are ignored (forward-compat: the backend adds events).
use crate::wire::messages::pack_reasoning;
use crate::wire::names::decode_tool_name;
use crate::{PROVIDER_ID, now_ms};
use llm_router::provider_scaffold::sse_transport::{StreamEndView, arguments_incomplete};
use llm_router::types::content::ContentBlock;
use llm_router::types::events::{AssistantMessageEvent, ErrorKind, StopReason, Usage};
use llm_router::types::messages::{AssistantMessage, AssistantRoleTag};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenBlock {
    Text,
    Thinking,
    Call,
}

#[derive(Debug, Default)]
struct PartialToolCall {
    id: String,
    function_id: String,
    args_json: String,
}

pub struct PartialState {
    /// One entry per assistant `message` or `reasoning` output item, in
    /// stream order, with the number of tool calls before it.
    blocks: Vec<(usize, ContentBlock)>,
    tool_calls: Vec<PartialToolCall>,
    open_block: Option<OpenBlock>,
    usage: Usage,
    usage_seen: bool,
    stop_reason: StopReason,
    error_message: Option<String>,
    warnings: Vec<String>,
    terminated: bool,
}

impl PartialState {
    pub fn new(warnings: Vec<String>) -> Self {
        PartialState {
            blocks: Vec::new(),
            tool_calls: Vec::new(),
            open_block: None,
            usage: Usage::default(),
            usage_seen: false,
            stop_reason: StopReason::End,
            error_message: None,
            warnings,
            terminated: false,
        }
    }

    pub fn stop_reason(&self) -> StopReason {
        self.stop_reason
    }

    /// Whether any output accumulated (text, thinking, or tool calls) —
    /// distinguishes legitimate close-framing from a truncated/empty stream.
    pub fn has_content(&self) -> bool {
        // A signed reasoning item with no summary is not a reply by itself.
        !self.tool_calls.is_empty()
            || self
                .blocks
                .iter()
                .any(|(_, b)| !matches!(b, ContentBlock::Thinking { text, .. } if text.is_empty()))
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
        self.open_block == Some(OpenBlock::Call)
            || self
                .tool_calls
                .iter()
                .any(|tc| arguments_incomplete(&tc.args_json))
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
    // Text and thinking blocks keep their stream position among the calls.
    // The open block (text or thinking) is the only empty one besides an
    // unsummarised reasoning item, and it sits last, so readers seed it as
    // the open block.
    let mut blocks = state.blocks.iter().peekable();
    for (i, tc) in state.tool_calls.iter().enumerate() {
        while let Some((_, block)) = blocks.next_if(|(at, _)| *at <= i) {
            out.push(block.clone());
        }
        if tc.function_id.is_empty() {
            continue;
        }
        let arguments = if tc.args_json.is_empty() {
            serde_json::json!({})
        } else {
            // Unparseable args (mid-stream partials, malformed JSON) degrade
            // to the salvaged leading fields or `{"_raw": …}` — always an
            // object (replay-safe) that preserves the evidence.
            serde_json::from_str(&tc.args_json)
                .ok()
                .filter(Value::is_object)
                .unwrap_or_else(|| llm_router::types::messages::degraded_arguments(&tc.args_json))
        };
        out.push(ContentBlock::FunctionCall {
            id: tc.id.clone(),
            function_id: tc.function_id.clone(),
            arguments,
        });
    }
    out.extend(blocks.map(|(_, block)| block.clone()));
    // Unsummarised reasoning at the end is not shown until something follows
    // it, so a reasoning-only reply stays empty.
    if state.open_block != Some(OpenBlock::Thinking) {
        while matches!(out.last(), Some(ContentBlock::Thinking { text, .. }) if text.is_empty()) {
            out.pop();
        }
    }
    out
}

pub fn build_partial(state: &PartialState, model: &str) -> AssistantMessage {
    AssistantMessage {
        role: AssistantRoleTag::Assistant,
        content: build_content(state),
        stop_reason: state.stop_reason,
        native_stop_reason: None,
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

/// Merge Responses usage (`response.usage` or top-level `usage`). Last-wins.
pub fn merge_usage(data: &Value, into: &mut Usage) {
    let Some(u) = data
        .get("usage")
        .or_else(|| data.pointer("/response/usage"))
    else {
        return;
    };
    let num = |k: &str| u.get(k).and_then(Value::as_u64);
    // `Usage.input` is the cache-MISS slice, disjoint from `cache_read`
    // (pricing bills the splits additively). The Responses API's
    // `input_tokens` is a TOTAL that includes the cached slice, so the miss
    // slice is derived — mapping the total verbatim would bill the cached
    // prefix twice.
    let cache_read = u
        .pointer("/input_tokens_details/cached_tokens")
        .or_else(|| u.get("cached_tokens"))
        .and_then(Value::as_u64);
    let cache_write = u
        .pointer("/input_tokens_details/cache_write_tokens")
        .or_else(|| u.pointer("/prompt_tokens_details/cache_write_tokens"))
        .and_then(Value::as_u64);
    if let Some(v) = cache_read {
        into.cache_read = Some(v);
    }
    if let Some(v) = cache_write {
        into.cache_write = Some(v);
    }
    if let Some(v) = num("input_tokens").or_else(|| num("prompt_tokens")) {
        into.input = Some(
            v.saturating_sub(cache_read.unwrap_or(0))
                .saturating_sub(cache_write.unwrap_or(0)),
        );
    }
    if let Some(v) = num("output_tokens").or_else(|| num("completion_tokens")) {
        into.output = Some(v);
    }
    if let Some(v) = u
        .pointer("/output_tokens_details/reasoning_tokens")
        .and_then(Value::as_u64)
    {
        into.reasoning = Some(v);
    }
}

/// Terminal error frame for out-of-band failures (fetch/HTTP).
pub fn synthetic_error_event(message: &str, model: &str, kind: ErrorKind) -> AssistantMessageEvent {
    AssistantMessageEvent::error(empty_assistant(model), kind, message)
}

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
        Some(OpenBlock::Call) => events.push(AssistantMessageEvent::FunctioncallEnd {
            partial: build_partial(state, model),
        }),
        None => {}
    }
}

fn open_text(state: &mut PartialState, model: &str, events: &mut Vec<AssistantMessageEvent>) {
    if state.open_block != Some(OpenBlock::Text) {
        close_open_block(state, model, events);
        state.open_block = Some(OpenBlock::Text);
        // A message item's deltas are contiguous, so (re)opening text always
        // means a new output item.
        state.blocks.push((
            state.tool_calls.len(),
            ContentBlock::Text {
                text: String::new(),
            },
        ));
        events.push(AssistantMessageEvent::TextStart {
            partial: build_partial(state, model),
        });
    }
}

fn open_thinking(state: &mut PartialState, model: &str, events: &mut Vec<AssistantMessageEvent>) {
    if state.open_block != Some(OpenBlock::Thinking) {
        close_open_block(state, model, events);
        state.open_block = Some(OpenBlock::Thinking);
        // Pushed before ThinkingStart: readers pop the last Thinking block of
        // that snapshot as the open one.
        state.blocks.push((
            state.tool_calls.len(),
            ContentBlock::Thinking {
                text: String::new(),
                signature: None,
            },
        ));
        events.push(AssistantMessageEvent::ThinkingStart {
            partial: build_partial(state, model),
        });
    }
}

fn str_delta(data: &Value) -> String {
    data.get("delta")
        .and_then(|d| d.as_str().or_else(|| d.get("text").and_then(Value::as_str)))
        .or_else(|| data.get("text").and_then(Value::as_str))
        .unwrap_or("")
        .to_string()
}

/// Process one parsed Responses event `data` object into 0+ events.
pub fn handle_chunk(
    chunk: &Value,
    state: &mut PartialState,
    model: &str,
) -> Vec<AssistantMessageEvent> {
    let mut events = Vec::new();
    let name = chunk.get("type").and_then(Value::as_str).unwrap_or("");

    if name.is_empty() {
        // Some gateways send a bare {"error": {...}} object.
        if let Some(err) = chunk.get("error") {
            let msg = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("upstream error")
                .to_string();
            state.stop_reason = StopReason::Error;
            state.error_message = Some(msg.clone());
            let mut error = build_final(state, model);
            error.error_kind = Some(crate::errors::classify(None, &chunk.to_string()));
            events.push(AssistantMessageEvent::Error { error });
        }
        return events;
    }

    match name {
        "response.created" => {}
        n if n.contains("output_item.added") => {
            let Some(item) = chunk.get("item").or_else(|| chunk.get("output_item")) else {
                return events;
            };
            if item.get("type").and_then(Value::as_str) == Some("function_call") {
                let id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let fname = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(decode_tool_name)
                    .unwrap_or_default();
                state.tool_calls.push(PartialToolCall {
                    id,
                    function_id: fname,
                    args_json: String::new(),
                });
                close_open_block(state, model, &mut events);
                state.open_block = Some(OpenBlock::Call);
                events.push(AssistantMessageEvent::FunctioncallStart {
                    partial: build_partial(state, model),
                });
            }
        }
        n if n.contains("output_text.delta") => {
            let delta = str_delta(chunk);
            if delta.is_empty() {
                return events;
            }
            open_text(state, model, &mut events);
            if let Some((_, ContentBlock::Text { text })) = state.blocks.last_mut() {
                text.push_str(&delta);
            }
            events.push(AssistantMessageEvent::TextDelta {
                partial: None,
                delta,
            });
        }
        n if n.contains("reasoning_summary_text.delta") || n.contains("reasoning_text.delta") => {
            let delta = str_delta(chunk);
            if delta.is_empty() {
                return events;
            }
            open_thinking(state, model, &mut events);
            if let Some((_, ContentBlock::Thinking { text, .. })) = state.blocks.last_mut() {
                text.push_str(&delta);
            }
            events.push(AssistantMessageEvent::ThinkingDelta {
                partial: None,
                delta,
            });
        }
        n if n.contains("function_call_arguments.delta") => {
            let delta = chunk
                .get("delta")
                .and_then(Value::as_str)
                .or_else(|| chunk.get("arguments_delta").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            if delta.is_empty() {
                return events;
            }
            if let Some(last) = state.tool_calls.last_mut() {
                last.args_json.push_str(&delta);
            }
            events.push(AssistantMessageEvent::FunctioncallDelta {
                partial: None,
                delta,
                id: state
                    .tool_calls
                    .last()
                    .map(|c| c.id.clone())
                    .unwrap_or_default(),
                arguments_preview: None,
            });
        }
        n if n.contains("function_call_arguments.done") => {
            let full = chunk.get("arguments").and_then(Value::as_str).unwrap_or("");
            if !full.is_empty()
                && let Some(last) = state.tool_calls.last_mut()
            {
                last.args_json = full.to_string();
            }
        }
        n if n.contains("output_item.done") => {
            let item = chunk.get("item").or_else(|| chunk.get("output_item"));
            // The message item ended: its finished text is authoritative (the
            // reference client keeps it, not the deltas), and the next
            // message's text opens a new block.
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
                if let (false, Some((_, ContentBlock::Text { text }))) =
                    (done.is_empty(), state.blocks.last_mut())
                {
                    *text = done;
                }
                close_open_block(state, model, &mut events);
            }
            // The finished reasoning item carries the encrypted payload replay
            // needs; its signature is set here, where readers snapshot it.
            if let Some(item) =
                item.filter(|item| item.get("type").and_then(Value::as_str) == Some("reasoning"))
            {
                let signature = pack_reasoning(item, model);
                let open = state.open_block == Some(OpenBlock::Thinking);
                if !open {
                    if signature.is_none() {
                        return events;
                    }
                    state.blocks.push((
                        state.tool_calls.len(),
                        ContentBlock::Thinking {
                            text: String::new(),
                            signature: None,
                        },
                    ));
                }
                let summary = item
                    .get("summary")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if let Some((
                    _,
                    ContentBlock::Thinking {
                        text,
                        signature: sig,
                    },
                )) = state.blocks.last_mut()
                {
                    if !summary.is_empty() {
                        *text = summary;
                    }
                    *sig = signature;
                }
                if open {
                    close_open_block(state, model, &mut events);
                }
            }
            if let Some(item) = item
                .filter(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
            {
                let full = item.get("arguments").and_then(Value::as_str).unwrap_or("");
                if !full.is_empty() {
                    let id = item
                        .get("call_id")
                        .or_else(|| item.get("id"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let idx = state
                        .tool_calls
                        .iter()
                        .position(|tc| !id.is_empty() && tc.id == id);
                    let call = match idx {
                        Some(i) => state.tool_calls.get_mut(i),
                        None => state.tool_calls.last_mut(),
                    };
                    if let Some(call) = call {
                        call.args_json = full.to_string();
                    }
                }
            }
        }
        "response.completed" => {
            state.terminated = true;
            if let Some(t) = chunk.pointer("/response/input_transformations") {
                tracing::debug!(%t, "codex input transformations");
            }
            merge_usage(chunk, &mut state.usage);
            state.usage_seen = state.usage != Usage::default();
            state.stop_reason = if state.tool_calls.is_empty() {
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
        // `error` is the Responses API's stream-fatal event: the message sits
        // at TOP level (`{"type":"error","code":…,"message":…}`), unlike
        // `response.failed`'s nested `response.error`. The body's message
        // lookup covers both shapes.
        "error" | "response.error" | "response.failed" | "response.incomplete" => {
            let msg = chunk
                .pointer("/error/message")
                .or_else(|| chunk.pointer("/response/error/message"))
                .and_then(Value::as_str)
                .or_else(|| chunk.get("message").and_then(Value::as_str))
                .unwrap_or("Codex stream reported failure")
                .to_string();
            state.stop_reason = StopReason::Error;
            // The top-level `type` is the event name, so only `code` is lifted from that shape.
            let err = chunk
                .get("error")
                .or_else(|| chunk.pointer("/response/error"))
                .cloned()
                .unwrap_or_else(
                    || serde_json::json!({ "code": chunk.get("code"), "message": msg }),
                );
            state.error_message = Some(msg.clone());
            let mut error = build_final(state, model);
            let body = serde_json::json!({ "error": err }).to_string();
            error.error_kind = Some(crate::errors::classify(None, &body));
            events.push(AssistantMessageEvent::Error { error });
        }
        _ => {}
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(events_in: &[Value]) -> (PartialState, Vec<AssistantMessageEvent>) {
        let mut state = PartialState::new(vec![]);
        let mut out = Vec::new();
        for c in events_in {
            out.extend(handle_chunk(c, &mut state, "codex/gpt-5.5"));
        }
        (state, out)
    }

    #[test]
    fn usage_keeps_cache_reads_and_writes_disjoint_from_input() {
        let (state, _) = run(&[json!({"type":"response.completed","response":{"usage":{
            "input_tokens":12,
            "input_tokens_details":{"cached_tokens":6,"cache_write_tokens":2}
        }}})]);
        let usage = build_final(&state, "codex/gpt-test").usage.unwrap();
        assert_eq!(usage.input, Some(4));
        assert_eq!(usage.cache_read, Some(6));
        assert_eq!(usage.cache_write, Some(2));
    }

    /// Contract pin (llm-router types::events): delta frames are slim —
    /// no cumulative partial per chunk — while block-boundary frames carry
    /// the authoritative snapshot (cumulative text here). Readers
    /// reconstruct via llm_router::chat::accumulate.
    #[test]
    fn deltas_are_slim_and_boundary_snapshots_are_cumulative() {
        let (_, events) = run(&[
            json!({ "type": "response.output_text.delta", "delta": "He" }),
            json!({ "type": "response.output_text.delta", "delta": "llo" }),
            json!({ "type": "response.completed" }),
        ]);
        for ev in &events {
            if let AssistantMessageEvent::TextDelta { partial, .. } = ev {
                assert!(partial.is_none(), "delta frames must not carry partial");
            }
        }
        let Some(AssistantMessageEvent::TextEnd { partial }) = events
            .iter()
            .find(|e| matches!(e, AssistantMessageEvent::TextEnd { .. }))
        else {
            panic!("want a text_end frame");
        };
        assert!(
            matches!(&partial.content[0], ContentBlock::Text { text } if text == "Hello"),
            "the End snapshot must carry the cumulative block text"
        );
    }

    /// The Codex backend can stream several assistant `message` output items
    /// in one response (a `commentary`-phase preamble, then the
    /// `final_answer`); each item is its own text block, never glued onto the
    /// previous one — neither in the Done message nor in the live view
    /// readers rebuild from the frames.
    #[test]
    fn each_message_output_item_is_its_own_text_block() {
        let msg = |id: &str, phase: &str| json!({"type":"message","id":id,"role":"assistant","phase":phase,"content":[]});
        let delta =
            |id: &str, d: &str| json!({"type":"response.output_text.delta","item_id":id,"delta":d});
        let full = "PROFILE-OK Smoke test acknowledged.";
        let item_done = |id: &str, phase: &str| {
            let mut item = msg(id, phase);
            item["content"] = json!([{"type":"output_text","text":full}]);
            json!({"type":"response.output_item.done","item":item})
        };
        let chunks = [
            json!({"type":"response.output_item.added","item":msg("msg_1","commentary")}),
            delta("msg_1", "PROFILE"),
            delta("msg_1", "-OK Smoke test acknowledged."),
            json!({"type":"response.output_text.done","item_id":"msg_1","text":full}),
            json!({"type":"response.content_part.done","item_id":"msg_1","part":{"type":"output_text","text":full}}),
            item_done("msg_1", "commentary"),
            json!({"type":"response.output_item.added","item":msg("msg_2","final_answer")}),
            delta("msg_2", "PROFILE"),
            delta("msg_2", "-OK Smoke test acknowledged."),
            json!({"type":"response.output_text.done","item_id":"msg_2","text":full}),
            item_done("msg_2", "final_answer"),
            json!({"type":"response.completed"}),
        ];
        let texts = |m: &AssistantMessage| -> Vec<String> {
            m.content
                .iter()
                .filter_map(|b| match b {
                    ContentBlock::Text { text } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        };
        let mut state = PartialState::new(vec![]);
        let mut live = llm_router::chat::accumulate::PartialAccumulator::default();
        let mut events = Vec::new();
        for c in &chunks {
            for ev in handle_chunk(c, &mut state, "codex/gpt-6-luna") {
                live.apply(&ev);
                for text in texts(&live.current().unwrap()) {
                    assert!(full.starts_with(&text), "live view glued items: {text:?}");
                }
                events.push(ev);
            }
        }
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done, got {:?}", events.last());
        };
        assert_eq!(texts(message), vec![full, full]);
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
        assert!(matches!(&message.content[..], [ContentBlock::Text { text }] if text == "Hi."));
    }

    #[test]
    fn text_stream_yields_start_delta_and_completed_done() {
        let (state, events) = run(&[
            json!({ "type": "response.created" }),
            json!({ "type": "response.output_text.delta", "delta": "He" }),
            json!({ "type": "response.output_text.delta", "delta": "llo" }),
            json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 3, "output_tokens": 2 } } }),
        ]);
        assert!(
            events
                .iter()
                .any(|e| matches!(e, AssistantMessageEvent::TextStart { .. }))
        );
        let done = events.last().unwrap();
        match done {
            AssistantMessageEvent::Done { message } => {
                assert!(
                    matches!(&message.content[0], ContentBlock::Text { text } if text == "Hello")
                );
                assert_eq!(message.usage.as_ref().unwrap().input, Some(3));
                assert_eq!(message.usage.as_ref().unwrap().output, Some(2));
            }
            other => panic!("want done, got {other:?}"),
        }
        assert_eq!(state.stop_reason, StopReason::End);
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
    }

    #[test]
    fn usage_input_excludes_the_cached_slice() {
        // `input_tokens` on the wire is a TOTAL including the cached prefix;
        // `Usage.input` is the disjoint miss slice pricing bills at the full
        // input rate. 10 total with 4 cached reads as 6 in, 4 cache_read.
        let (_state, events) = run(&[
            json!({ "type": "response.created" }),
            json!({ "type": "response.output_text.delta", "delta": "Hello" }),
            json!({ "type": "response.completed", "response": { "usage": {
                "input_tokens": 10,
                "output_tokens": 2,
                "input_tokens_details": { "cached_tokens": 4 }
            } } }),
        ]);
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => {
                let usage = message.usage.as_ref().unwrap();
                assert_eq!(usage.input, Some(6));
                assert_eq!(usage.cache_read, Some(4));
            }
            other => panic!("want done, got {other:?}"),
        }
    }

    #[test]
    fn tool_call_takes_arguments_from_arguments_done() {
        let (_, events) = run(&[
            json!({ "type": "response.output_item.added", "item": { "type": "function_call", "call_id": "c1", "name": "shell__exec" } }),
            json!({ "type": "response.function_call_arguments.done", "arguments": "{\"cmd\":\"ls\"}" }),
            json!({ "type": "response.completed" }),
        ]);
        match events.last().unwrap() {
            AssistantMessageEvent::Done { message } => match &message.content[0] {
                ContentBlock::FunctionCall { arguments, .. } => {
                    assert_eq!(arguments["cmd"], "ls");
                }
                other => panic!("want function_call, got {other:?}"),
            },
            other => panic!("want done, got {other:?}"),
        }
    }

    #[test]
    fn tool_call_takes_arguments_from_output_item_done() {
        let (_, events) = run(&[
            json!({ "type": "response.output_item.added", "item": { "type": "function_call", "call_id": "c2", "name": "shell__exec" } }),
            json!({ "type": "response.output_item.done", "item": { "type": "function_call", "call_id": "c2", "arguments": "{\"cmd\":\"pwd\"}" } }),
            json!({ "type": "response.completed" }),
        ]);
        match events.last().unwrap() {
            AssistantMessageEvent::Done { message } => match &message.content[0] {
                ContentBlock::FunctionCall { id, arguments, .. } => {
                    assert_eq!(id, "c2");
                    assert_eq!(arguments["cmd"], "pwd");
                }
                other => panic!("want function_call, got {other:?}"),
            },
            other => panic!("want done, got {other:?}"),
        }
    }

    #[test]
    fn tool_call_decodes_name_and_parses_args() {
        let (_, events) = run(&[
            json!({ "type": "response.output_item.added", "item": { "type": "function_call", "call_id": "c1", "name": "shell__exec" } }),
            json!({ "type": "response.function_call_arguments.delta", "delta": "{\"cmd\":" }),
            json!({ "type": "response.function_call_arguments.delta", "delta": "\"ls\"}" }),
            json!({ "type": "response.completed" }),
        ]);
        match events.last().unwrap() {
            AssistantMessageEvent::Done { message } => match &message.content[0] {
                ContentBlock::FunctionCall {
                    id,
                    function_id,
                    arguments,
                } => {
                    assert_eq!(id, "c1");
                    assert_eq!(function_id, "shell::exec");
                    assert_eq!(arguments["cmd"], "ls");
                }
                other => panic!("want function_call, got {other:?}"),
            },
            other => panic!("want done, got {other:?}"),
        }
    }

    /// Hosted-tool sub-item events (`response.<tool>_call.completed` /
    /// `.failed`) end an output item, not the response: only the exact
    /// `response.completed` closes the turn.
    #[test]
    fn sub_item_completed_and_failed_events_do_not_end_the_turn() {
        let (_, events) = run(&[
            json!({ "type": "response.output_text.delta", "delta": "a" }),
            json!({ "type": "response.web_search_call.completed", "item_id": "ws_1" }),
            json!({ "type": "response.mcp_call.failed", "item_id": "mcp_1" }),
            json!({ "type": "response.mcp_list_tools.completed", "item_id": "mcp_2" }),
            json!({ "type": "response.output_text.delta", "delta": "b" }),
            json!({ "type": "response.completed", "response": { "usage": { "input_tokens": 3, "output_tokens": 2 } } }),
        ]);
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AssistantMessageEvent::Error { .. }))
        );
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done last, got {:?}", events.last());
        };
        assert!(matches!(&message.content[..], [ContentBlock::Text { text }] if text == "ab"));
        assert!(message.usage.is_some());
    }

    #[test]
    fn unknown_events_are_ignored() {
        let (_, events) = run(&[json!({ "type": "response.some_future_event", "x": 1 })]);
        assert!(events.is_empty());
    }

    /// The open text block stays last in its TextStart snapshot, so a live
    /// view never holds a stray empty Text block before the calls, and text
    /// after a call stays after it once the text closes.
    #[test]
    fn text_after_a_call_never_leaves_an_empty_block_in_the_live_view() {
        let chunks = [
            json!({ "type": "response.output_text.delta", "delta": "A" }),
            json!({ "type": "response.output_item.added", "item": { "type": "function_call", "call_id": "c1", "name": "shell__exec" } }),
            json!({ "type": "response.function_call_arguments.done", "arguments": "{}" }),
            json!({ "type": "response.output_text.delta", "delta": "B" }),
            json!({ "type": "response.completed" }),
        ];
        let mut state = PartialState::new(vec![]);
        let mut live = llm_router::chat::accumulate::PartialAccumulator::default();
        let mut events = Vec::new();
        for c in &chunks {
            for ev in handle_chunk(c, &mut state, "codex/gpt-test") {
                live.apply(&ev);
                let view = live.current().unwrap();
                assert!(
                    !view
                        .content
                        .iter()
                        .any(|b| matches!(b, ContentBlock::Text { text } if text.is_empty())),
                    "live view holds an empty text block: {:?}",
                    view.content
                );
                events.push(ev);
            }
        }
        let Some(AssistantMessageEvent::Done { message }) = events.last() else {
            panic!("want done, got {:?}", events.last());
        };
        assert!(
            matches!(
                &message.content[..],
                [ContentBlock::Text { text: a }, ContentBlock::FunctionCall { .. }, ContentBlock::Text { text: b }]
                    if a == "A" && b == "B"
            ),
            "{:?}",
            message.content
        );
        assert_eq!(live.current().unwrap().content, message.content);
    }

    #[test]
    fn incomplete_and_error_events_are_terminal_errors_keeping_the_text() {
        for kind in ["response.incomplete", "response.error"] {
            let (_, events) = run(&[
                json!({ "type": "response.output_text.delta", "delta": "par" }),
                json!({ "type": kind, "response": { "incomplete_details": { "reason": "max_output_tokens" } } }),
            ]);
            assert_eq!(
                events.iter().filter(|e| e.is_terminal()).count(),
                1,
                "{kind}"
            );
            match events.last().unwrap() {
                AssistantMessageEvent::Error { error } => {
                    assert_eq!(error.stop_reason, StopReason::Error, "{kind}");
                    assert!(
                        matches!(&error.content[..], [ContentBlock::Text { text }] if text == "par"),
                        "{kind}: {:?}",
                        error.content
                    );
                }
                other => panic!("{kind}: want error, got {other:?}"),
            }
        }
    }

    #[test]
    fn failed_event_is_terminal_error() {
        let (_, events) = run(&[
            json!({ "type": "response.failed", "response": { "error": { "message": "boom" } } }),
        ]);
        match events.last().unwrap() {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(error.error_message.as_deref(), Some("boom"));
                assert_eq!(error.stop_reason, StopReason::Error);
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[test]
    fn top_level_error_event_is_terminal_error() {
        // The Responses API's stream-fatal signal: `{"type":"error"}` with the
        // message at TOP level (no nested `error` object, no `response.`
        // prefix). Swallowing it ends the run as an empty `done` or a
        // ping-until-timeout "ended without a terminal frame" (MOT-3855).
        let (_, events) = run(&[
            json!({ "type": "response.output_text.delta", "delta": "par" }),
            json!({ "type": "error", "code": "server_error", "message": "The model produced no output", "sequence_number": 7 }),
        ]);
        match events.last().unwrap() {
            AssistantMessageEvent::Error { error } => {
                assert_eq!(
                    error.error_message.as_deref(),
                    Some("The model produced no output")
                );
                assert_eq!(error.stop_reason, StopReason::Error);
            }
            other => panic!("want error, got {other:?}"),
        }
        assert_eq!(events.iter().filter(|e| e.is_terminal()).count(), 1);
    }

    fn stream_error_kind(chunk: Value) -> (Option<ErrorKind>, Option<String>) {
        match run(&[chunk]).1.last() {
            Some(AssistantMessageEvent::Error { error }) => {
                (error.error_kind, error.error_message.clone())
            }
            other => panic!("want error, got {other:?}"),
        }
    }

    #[test]
    fn orphan_function_output_rejection_in_stream_is_permanent() {
        // Captured from the Codex backend on an HTTP 200 stream: replaying
        // the same input can never succeed, so it must not look retryable.
        let msg = "No tool call found for function call output with call_id call_abc123.";
        let (kind, message) = stream_error_kind(json!({
            "type": "error",
            "error": { "message": msg, "type": "invalid_request_error", "param": "input", "code": "validation_error" }
        }));
        assert_eq!(kind, Some(ErrorKind::Permanent));
        assert_eq!(message.as_deref(), Some(msg));
    }

    #[test]
    fn stream_error_events_classify_by_code_and_type() {
        let (kind, message) = stream_error_kind(json!({
            "type": "error", "code": "context_length_exceeded", "message": "Your input exceeds the context window of this model."
        }));
        assert_eq!(kind, Some(ErrorKind::ContextOverflow));
        assert_eq!(
            message.as_deref(),
            Some("Your input exceeds the context window of this model.")
        );
        for error in [
            json!({ "code": "server_error", "message": "boom" }),
            json!({ "type": "server_error", "message": "boom" }),
        ] {
            let (kind, _) = stream_error_kind(
                json!({ "type": "response.failed", "response": { "error": error } }),
            );
            assert_eq!(kind, Some(ErrorKind::Transient), "{error}");
        }
        let (kind, _) = stream_error_kind(json!({ "type": "error", "message": "stream dropped" }));
        assert_eq!(kind, Some(ErrorKind::Transient));
    }

    fn summary_delta(id: &str, delta: &str) -> Value {
        json!({"type":"response.reasoning_summary_text.delta","item_id":id,"delta":delta})
    }
    fn reasoning_done(item: Value) -> Value {
        json!({"type":"response.output_item.done","item":item})
    }
    fn two_part_reasoning(id: &str, blob: &str) -> Value {
        json!({"type":"reasoning","id":id,"summary":[
            {"type":"summary_text","text":"**A**"},
            {"type":"summary_text","text":"**B**"}
        ],"encrypted_content":blob})
    }
    fn signed_thinking(text: &str, item: &Value) -> ContentBlock {
        ContentBlock::Thinking {
            text: text.into(),
            signature: pack_reasoning(item, "codex/gpt-5.5"),
        }
    }
    /// Feeds `chunks` through the state machine and a live accumulator, as
    /// the router and the harness read the frames.
    fn run_live(
        chunks: &[Value],
    ) -> (
        Vec<AssistantMessageEvent>,
        llm_router::chat::accumulate::PartialAccumulator,
    ) {
        let mut state = PartialState::new(vec![]);
        let mut live = llm_router::chat::accumulate::PartialAccumulator::default();
        let mut events = Vec::new();
        for c in chunks {
            for ev in handle_chunk(c, &mut state, "codex/gpt-5.5") {
                live.apply(&ev);
                events.push(ev);
            }
        }
        (events, live)
    }
    fn done_content(events: &[AssistantMessageEvent]) -> Vec<ContentBlock> {
        match events.last() {
            Some(AssistantMessageEvent::Done { message }) => message.content.clone(),
            other => panic!("want done, got {other:?}"),
        }
    }

    #[test]
    fn each_reasoning_item_is_its_own_signed_thinking_block_in_stream_order() {
        let rs1 = two_part_reasoning("rs_1", "BLOB1");
        let rs2 = json!({"type":"reasoning","id":"rs_2","summary":[],"encrypted_content":"BLOB2"});
        let chunks = [
            json!({"type":"response.output_item.added","item":{"type":"reasoning","id":"rs_1","summary":[]}}),
            summary_delta("rs_1", "**A**"),
            summary_delta("rs_1", "**B**"),
            reasoning_done(rs1.clone()),
            json!({"type":"response.output_text.delta","item_id":"msg_1","delta":"Looking."}),
            json!({"type":"response.output_item.done","item":{"type":"message","content":[
                {"type":"output_text","text":"Looking."}
            ]}}),
            json!({"type":"response.output_item.added","item":{"type":"reasoning","id":"rs_2","summary":[]}}),
            reasoning_done(rs2.clone()),
            json!({"type":"response.output_item.added","item":{"type":"function_call","call_id":"c1","name":"shell__exec"}}),
            json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"c1","arguments":"{\"cmd\":\"ls\"}"}}),
            json!({"type":"response.completed"}),
        ];
        let (events, live) = run_live(&chunks);
        let content = done_content(&events);
        assert_eq!(
            content,
            vec![
                signed_thinking("**A**\n\n**B**", &rs1),
                ContentBlock::Text {
                    text: "Looking.".into()
                },
                signed_thinking("", &rs2),
                ContentBlock::FunctionCall {
                    id: "c1".into(),
                    function_id: "shell::exec".into(),
                    arguments: json!({"cmd": "ls"}),
                },
            ]
        );
        let ContentBlock::Thinking {
            signature: Some(sig1),
            ..
        } = &content[0]
        else {
            unreachable!()
        };
        let sealed: Value = serde_json::from_str(sig1).unwrap();
        assert_eq!(sealed["id"], "rs_1");
        let starts = events
            .iter()
            .filter(|e| matches!(e, AssistantMessageEvent::ThinkingStart { .. }))
            .count();
        assert_eq!(starts, 1);
        let ends: Vec<&AssistantMessage> = events
            .iter()
            .filter_map(|e| match e {
                AssistantMessageEvent::ThinkingEnd { partial } => Some(partial),
                _ => None,
            })
            .collect();
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0].content.last(), Some(&content[0]));
        assert_eq!(live.current().unwrap().content, content);
    }

    #[test]
    fn a_new_reasoning_block_opens_last_and_keeps_the_previous_signature() {
        let rs1 = two_part_reasoning("rs_1", "BLOB1");
        let rs2 = two_part_reasoning("rs_2", "BLOB2");
        let chunks = [
            summary_delta("rs_1", "**A**"),
            reasoning_done(rs1.clone()),
            summary_delta("rs_2", "**B**"),
            reasoning_done(rs2.clone()),
            json!({"type":"response.completed"}),
        ];
        let (events, live) = run_live(&chunks);
        let starts: Vec<&AssistantMessage> = events
            .iter()
            .filter_map(|e| match e {
                AssistantMessageEvent::ThinkingStart { partial } => Some(partial),
                _ => None,
            })
            .collect();
        assert_eq!(starts.len(), 2);
        assert_eq!(
            starts[1].content,
            vec![
                signed_thinking("**A**\n\n**B**", &rs1),
                ContentBlock::Thinking {
                    text: String::new(),
                    signature: None,
                },
            ],
            "the opening block sits last; the finished one keeps its signature"
        );
        let content = done_content(&events);
        assert_eq!(
            content,
            vec![
                signed_thinking("**A**\n\n**B**", &rs1),
                signed_thinking("**A**\n\n**B**", &rs2),
            ]
        );
        assert_eq!(live.current().unwrap().content, content);
    }

    #[test]
    fn a_streamed_thought_keeps_its_text_when_the_finished_item_has_no_summary() {
        let rs1 = json!({"type":"reasoning","id":"rs_1","summary":[],
            "content":[{"type":"reasoning_text","text":"raw"}],"encrypted_content":"BLOB1"});
        let (events, live) = run_live(&[
            json!({"type":"response.reasoning_text.delta","item_id":"rs_1","delta":"raw"}),
            reasoning_done(rs1.clone()),
            json!({"type":"response.output_item.added","item":{"type":"function_call","call_id":"c1","name":"shell__exec"}}),
            json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"c1","arguments":"{}"}}),
            json!({"type":"response.completed"}),
        ]);
        let thought = signed_thinking("raw", &rs1);
        let end = events.iter().find_map(|e| match e {
            AssistantMessageEvent::ThinkingEnd { partial } => Some(partial),
            _ => None,
        });
        assert_eq!(end.and_then(|p| p.content.last()), Some(&thought));
        let content = done_content(&events);
        assert_eq!(content.first(), Some(&thought));
        assert_eq!(live.current().unwrap().content, content);
    }

    #[test]
    fn reasoning_without_its_payload_or_finished_item_stays_unsigned() {
        let unsigned = |text: &str| ContentBlock::Thinking {
            text: text.into(),
            signature: None,
        };
        let (_, events) = run(&[
            summary_delta("rs_1", "**A**"),
            json!({"type":"response.failed","response":{"error":{"message":"boom"}}}),
        ]);
        let Some(AssistantMessageEvent::Error { error }) = events.last() else {
            panic!("want error, got {:?}", events.last());
        };
        assert_eq!(error.content, vec![unsigned("**A**")]);

        let mut no_payload = two_part_reasoning("rs_1", "");
        no_payload
            .as_object_mut()
            .unwrap()
            .remove("encrypted_content");
        let (_, events) = run(&[
            summary_delta("rs_1", "**A**"),
            reasoning_done(no_payload.clone()),
            json!({"type":"response.completed"}),
        ]);
        assert_eq!(done_content(&events), vec![unsigned("**A**\n\n**B**")]);

        let (_, events) = run(&[
            reasoning_done(no_payload),
            json!({"type":"response.completed"}),
        ]);
        assert_eq!(done_content(&events), vec![]);
    }

    #[test]
    fn a_reasoning_only_reply_stays_empty() {
        let silent =
            json!({"type":"reasoning","id":"rs_1","summary":[],"encrypted_content":"BLOB1"});
        let (state, events) = run(&[reasoning_done(silent.clone())]);
        assert!(!state.has_content());
        assert!(events.is_empty(), "{events:?}");
        let (_, events) = run(&[
            reasoning_done(silent.clone()),
            json!({"type":"response.completed"}),
        ]);
        assert_eq!(done_content(&events), vec![]);

        let (_, events) = run(&[
            json!({"type":"response.output_item.added","item":{"type":"function_call","call_id":"c1","name":"shell__exec"}}),
            json!({"type":"response.function_call_arguments.done","arguments":"{}"}),
            reasoning_done(silent),
            json!({"type":"response.completed"}),
        ]);
        assert_eq!(
            done_content(&events),
            vec![ContentBlock::FunctionCall {
                id: "c1".into(),
                function_id: "shell::exec".into(),
                arguments: json!({}),
            }]
        );
    }
}

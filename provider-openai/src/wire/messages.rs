//! AgentMessage[] → OpenAI Chat Completions wire shape. Port of the TS
//! provider's wire-messages.ts with the orphan/dedup boundary sanitization
//! from provider-anthropic (each rule traces to a production incident).
use crate::wire::names::encode_tool_name;
use llm_router::types::content::ContentBlock;
use llm_router::types::messages::{AgentMessage, FunctionResultMessage};
use llm_router::types::router::PromptSection;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Body of the synthetic `role: "tool"` row injected for an orphan tool call
/// (OpenAI rejects assistant `tool_calls` without a tool message per id).
const ORPHAN_TOOL_PLACEHOLDER: &str =
    "Tool call was interrupted before completing. Continue without its output.";

/// Flat text body for a tool message; `details.status == "denied"` gets the
/// `[PERMISSION_DENIED]` marker + single-line JSON envelope so the LLM can
/// parse the structured denial (port of harness/src/types/wire.ts; same body
/// as provider-anthropic/src/wire/messages.rs).
fn format_function_result_content(m: &FunctionResultMessage) -> String {
    let body = m
        .content
        .iter()
        .filter_map(|c| match c {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    let denied = m.details.get("status").and_then(Value::as_str) == Some("denied");
    if denied {
        let envelope = serde_json::to_string(&m.details).unwrap_or_else(|_| "{}".into());
        format!("[PERMISSION_DENIED]\n{envelope}\n\n{body}")
    } else {
        body
    }
}

/// User content: flat string when text-only; the content-part array form
/// when images are present (`image_url` data URIs).
fn user_content_to_wire(content: &[ContentBlock]) -> Value {
    let has_images = content
        .iter()
        .any(|c| matches!(c, ContentBlock::Image { .. }));
    let text = content
        .iter()
        .filter_map(|c| match c {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !has_images {
        return Value::String(text);
    }
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(json!({ "type": "text", "text": text }));
    }
    for c in content {
        if let ContentBlock::Image { mime, data, .. } = c {
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:{mime};base64,{data}") }
            }));
        }
    }
    Value::Array(parts)
}

fn tool_row(tool_call_id: &str, content: String) -> Value {
    json!({ "role": "tool", "tool_call_id": tool_call_id, "content": content })
}

/// Hoisted result images: tool rows are text-only on Chat Completions, so
/// images inside FunctionResults are buffered per call and emitted as ONE
/// synthetic user message when the contiguous run of tool rows ends (never
/// between an assistant `tool_calls` row and its tool rows, never between
/// sibling tool rows).
fn flush_result_images(out: &mut Vec<Value>, buf: &mut Vec<(String, Vec<(String, String)>)>) {
    if buf.is_empty() {
        return;
    }
    let mut parts = Vec::new();
    for (id, images) in buf.drain(..) {
        parts.push(json!({ "type": "text", "text": format!("[image result of tool call {id}]") }));
        for (mime, data) in images {
            parts.push(json!({
                "type": "image_url",
                "image_url": { "url": format!("data:{mime};base64,{data}") }
            }));
        }
    }
    out.push(json!({ "role": "user", "content": parts }));
}

/// Latest-wins dedup: replace an existing `role:"tool"` row with the same id
/// (strict gateways reject duplicates; lenient ones silently overwrite).
fn upsert_tool_row(out: &mut Vec<Value>, row: Value) {
    let id = row
        .get("tool_call_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let existing = out.iter().position(|e| {
        e.get("role").and_then(Value::as_str) == Some("tool")
            && e.get("tool_call_id").and_then(Value::as_str) == Some(id)
    });
    match existing {
        Some(i) => out[i] = row,
        None => out.push(row),
    }
}

pub fn to_wire_messages(messages: &[AgentMessage], system_prompt: &str) -> Vec<Value> {
    // Results displaced behind an interleaved user message (notification /
    // steering injected mid call-window) must be pulled back next to their
    // call: OpenAI rejects a user row between tool_calls and its tool rows.
    let messages = llm_router::types::messages::reorder_displaced_results(messages);
    let mut out: Vec<Value> = Vec::new();
    if !system_prompt.is_empty() {
        out.push(json!({ "role": "system", "content": system_prompt }));
    }

    // Pre-pass: every function_call_id that has a matching function_result
    // anywhere in the conversation. tool_calls NOT in this set get a synthetic
    // placeholder so OpenAI never sees an unanswered tool_call_id.
    let mut resolved_ids: HashSet<String> = messages
        .iter()
        .filter_map(|m| match m {
            AgentMessage::FunctionResult(r) => Some(r.function_call_id.clone()),
            _ => None,
        })
        .collect();

    // (call_id, [(mime, data)]) buffered from result content, flushed as a
    // synthetic user message once the contiguous result run ends.
    let mut pending_images: Vec<(String, Vec<(String, String)>)> = Vec::new();

    for m in messages {
        match m {
            AgentMessage::User(u) => {
                flush_result_images(&mut out, &mut pending_images);
                out.push(json!({ "role": "user", "content": user_content_to_wire(&u.content) }));
            }
            AgentMessage::Assistant(a) => {
                flush_result_images(&mut out, &mut pending_images);
                let text = a
                    .content
                    .iter()
                    .filter_map(|c| match c {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let tool_calls: Vec<Value> = a
                    .content
                    .iter()
                    .filter_map(|c| match c {
                        ContentBlock::FunctionCall {
                            id,
                            function_id,
                            arguments,
                        } => Some(json!({
                            "id": id,
                            "type": "function",
                            "function": {
                                "name": encode_tool_name(function_id),
                                "arguments": arguments.to_string(),
                            }
                        })),
                        // Thinking/RedactedThinking: no reasoning replay on
                        // Chat Completions; images never appear in assistant
                        // turns from this provider.
                        _ => None,
                    })
                    .collect();
                // A content-less, call-less assistant serializes to a bare
                // {"role":"assistant"} that strict Chat Completions gateways
                // reject (e.g. Z.AI 400/1214). A dead retry's empty_assistant
                // placeholder (harness appends it before streaming; a transient
                // upstream failure can leave it durably empty), a poisoned entry
                // a prior failed turn left mid-transcript, and a thinking-only
                // turn (no reasoning replay here) all reduce to this shape. It
                // carries nothing for the model — omit it, the way
                // provider-anthropic and provider-openai-codex already do.
                if text.is_empty() && tool_calls.is_empty() {
                    continue;
                }
                let mut entry = json!({ "role": "assistant" });
                if !text.is_empty() {
                    entry["content"] = Value::String(text);
                }
                if !tool_calls.is_empty() {
                    entry["tool_calls"] = Value::Array(tool_calls);
                }
                out.push(entry);
                // Placeholders for orphans go directly after the assistant
                // row — exactly where OpenAI expects the tool messages.
                for block in &a.content {
                    if let ContentBlock::FunctionCall { id, .. } = block
                        && !resolved_ids.contains(id)
                    {
                        out.push(tool_row(id, ORPHAN_TOOL_PLACEHOLDER.to_string()));
                        resolved_ids.insert(id.clone());
                    }
                }
            }
            AgentMessage::FunctionResult(r) => {
                // Chat Completions tool messages accept text content only:
                // the tool row stays flat text (prompt-cache-stable), images
                // are hoisted into a synthetic user message at flush time.
                let images: Vec<(String, String)> = r
                    .content
                    .iter()
                    .filter_map(|c| match c {
                        ContentBlock::Image { mime, data, .. } => {
                            Some((mime.clone(), data.clone()))
                        }
                        _ => None,
                    })
                    .collect();
                // Latest-wins among not-yet-flushed buffers, mirroring
                // upsert_tool_row. ponytail: a duplicate replayed after its
                // images were flushed re-emits them; cross-flush dedup would
                // need a seen-id set.
                let existing = pending_images
                    .iter()
                    .position(|(id, _)| id == &r.function_call_id);
                match existing {
                    Some(i) if images.is_empty() => {
                        pending_images.remove(i);
                    }
                    Some(i) => pending_images[i].1 = images,
                    None if !images.is_empty() => {
                        pending_images.push((r.function_call_id.clone(), images));
                    }
                    None => {}
                }
                upsert_tool_row(
                    &mut out,
                    tool_row(&r.function_call_id, format_function_result_content(r)),
                );
            }
            // Never reach the provider per spec (stripped upstream); defensive.
            AgentMessage::Custom(_) => {}
        }
    }
    flush_result_images(&mut out, &mut pending_images);
    out
}

/// An image or a recording as a Responses content part.
fn responses_media_part(block: &ContentBlock) -> Option<Value> {
    match block {
        ContentBlock::Image { mime, data, .. } => Some(json!({
            "type": "input_image",
            "image_url": format!("data:{mime};base64,{data}")
        })),
        ContentBlock::Audio { mime, data } => crate::audio::responses_part(mime, data),
        _ => None,
    }
}

fn responses_user_content_parts(content: &[ContentBlock]) -> Vec<Value> {
    let mut parts = Vec::new();
    let text = content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    if !text.is_empty() {
        parts.push(json!({ "type": "input_text", "text": text }));
    }
    parts.extend(content.iter().filter_map(responses_media_part));
    if parts.is_empty() {
        parts.push(json!({ "type": "input_text", "text": "" }));
    }
    parts
}

fn responses_function_call_output(call_id: &str, output: String) -> Value {
    json!({ "type": "function_call_output", "call_id": call_id, "output": output })
}

fn flush_responses_result_media(out: &mut Vec<Value>, buf: &mut Vec<(String, Vec<Value>)>) {
    if buf.is_empty() {
        return;
    }
    let mut parts = Vec::new();
    for (call_id, media) in buf.drain(..) {
        let holds = |kind: &str| media.iter().any(|part| part["type"] == kind);
        let what = match (holds("input_image"), holds("input_audio")) {
            (true, true) => "image and audio",
            (false, true) => "audio",
            _ => "image",
        };
        parts.push(json!({
            "type": "input_text",
            "text": format!("[{what} result of tool call {call_id}]")
        }));
        parts.extend(media);
    }
    out.push(json!({ "role": "user", "content": parts }));
}

fn upsert_responses_output(out: &mut Vec<Value>, row: Value) {
    let id = row.get("call_id").and_then(Value::as_str).unwrap_or("");
    let existing = out.iter().position(|entry| {
        entry.get("type").and_then(Value::as_str) == Some("function_call_output")
            && entry.get("call_id").and_then(Value::as_str) == Some(id)
    });
    match existing {
        Some(index) => out[index] = row,
        None => out.push(row),
    }
}

/// Sectioned variant for GPT-5.6 and later: one developer message per
/// section, and `prompt_cache_breakpoint: explicit` on the `input_text` block
/// of every section flagged `cache_boundary`. On those models a cache lookup
/// only happens at message-level boundaries (explicit breakpoints, the
/// implicit breakpoint on the latest eligible message, up to 20 earlier
/// eligible message endings, the end of the initial developer block) — a
/// single system message that ends with per-session text never matches
/// across sessions, so the frozen profile prefix gets its own boundary. Implicit caching stays on (no
/// `prompt_cache_options.mode`), so the growing history still caches per
/// conversation; at most three explicit marks, leaving the implicit slot.
pub fn to_responses_input_sections(
    messages: &[AgentMessage],
    sections: &[PromptSection],
) -> Vec<Value> {
    let mut marked = 0usize;
    let mut out: Vec<Value> = sections
        .iter()
        .filter(|section| !section.text.is_empty())
        .map(|section| {
            let mut block = json!({ "type": "input_text", "text": section.text });
            if section.cache_boundary && marked < 3 {
                block["prompt_cache_breakpoint"] = json!({ "mode": "explicit" });
                marked += 1;
            }
            json!({ "role": "developer", "content": [block] })
        })
        .collect();
    out.extend(to_responses_input(messages, ""));
    out
}

/// Build a stateless Responses `input` item array. Function calls and results
/// are distinct items correlated by `call_id`; incomplete calls receive a
/// synthetic output so a damaged transcript remains replayable.
pub fn to_responses_input(messages: &[AgentMessage], system_prompt: &str) -> Vec<Value> {
    let messages = llm_router::types::messages::reorder_displaced_results(messages);
    let mut out = Vec::new();
    if !system_prompt.is_empty() {
        out.push(json!({
            "role": "system",
            "content": [{ "type": "input_text", "text": system_prompt }],
        }));
    }

    let mut resolved_ids: HashSet<String> = messages
        .iter()
        .filter_map(|message| match message {
            AgentMessage::FunctionResult(result) => Some(result.function_call_id.clone()),
            _ => None,
        })
        .collect();
    let mut media_buf: Vec<(String, Vec<Value>)> = Vec::new();

    for message in messages {
        match message {
            AgentMessage::User(user) => {
                flush_responses_result_media(&mut out, &mut media_buf);
                out.push(json!({
                    "role": "user",
                    "content": responses_user_content_parts(&user.content)
                }));
            }
            AgentMessage::Assistant(assistant) => {
                flush_responses_result_media(&mut out, &mut media_buf);
                let text = assistant
                    .content
                    .iter()
                    .filter_map(|block| match block {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                if !text.is_empty() {
                    out.push(json!({
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": text }],
                    }));
                }
                for block in &assistant.content {
                    if let ContentBlock::FunctionCall {
                        id,
                        function_id,
                        arguments,
                    } = block
                    {
                        out.push(json!({
                            "type": "function_call",
                            "call_id": id,
                            "name": encode_tool_name(function_id),
                            "arguments": arguments.to_string(),
                        }));
                        if !resolved_ids.contains(id) {
                            out.push(responses_function_call_output(
                                id,
                                ORPHAN_TOOL_PLACEHOLDER.to_string(),
                            ));
                            resolved_ids.insert(id.clone());
                        }
                    }
                }
            }
            AgentMessage::FunctionResult(result) => {
                upsert_responses_output(
                    &mut out,
                    responses_function_call_output(
                        &result.function_call_id,
                        format_function_result_content(result),
                    ),
                );
                let media: Vec<Value> = result
                    .content
                    .iter()
                    .filter_map(responses_media_part)
                    .collect();
                let existing = media_buf
                    .iter()
                    .position(|(id, _)| id == &result.function_call_id);
                match existing {
                    Some(index) if media.is_empty() => {
                        media_buf.remove(index);
                    }
                    Some(index) => media_buf[index].1 = media,
                    None if !media.is_empty() => {
                        media_buf.push((result.function_call_id.clone(), media));
                    }
                    None => {}
                }
            }
            AgentMessage::Custom(_) => {}
        }
    }
    flush_responses_result_media(&mut out, &mut media_buf);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::events::StopReason;
    use llm_router::types::messages::{
        AssistantMessage, AssistantRoleTag, CustomMessage, CustomRoleTag, FunctionResultMessage,
        FunctionResultRoleTag, UserMessage, UserRoleTag,
    };

    fn user(content: Vec<ContentBlock>) -> AgentMessage {
        AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content,
            timestamp: 1,
        })
    }
    fn assistant(content: Vec<ContentBlock>) -> AgentMessage {
        AgentMessage::Assistant(AssistantMessage {
            role: AssistantRoleTag::Assistant,
            content,
            stop_reason: StopReason::End,
            native_stop_reason: None,
            error_message: None,
            error_kind: None,
            error_details: None,
            warnings: None,
            usage: None,
            model: "m".into(),
            provider: "openai".into(),
            timestamp: 2,
        })
    }
    fn result(id: &str, text: &str, details: Value) -> AgentMessage {
        AgentMessage::FunctionResult(FunctionResultMessage {
            role: FunctionResultRoleTag::FunctionResult,
            function_call_id: id.into(),
            function_id: "shell::exec".into(),
            content: vec![ContentBlock::Text { text: text.into() }],
            details,
            is_error: false,
            timestamp: 3,
        })
    }
    fn image_result(id: &str, text: &str, data: &str) -> AgentMessage {
        AgentMessage::FunctionResult(FunctionResultMessage {
            role: FunctionResultRoleTag::FunctionResult,
            function_call_id: id.into(),
            function_id: "shell::exec".into(),
            content: vec![
                ContentBlock::Text { text: text.into() },
                ContentBlock::Image {
                    mime: "image/png".into(),
                    data: data.into(),
                    attachment_id: None,
                },
            ],
            details: json!({}),
            is_error: false,
            timestamp: 3,
        })
    }
    fn call(id: &str) -> ContentBlock {
        ContentBlock::FunctionCall {
            id: id.into(),
            function_id: "shell::exec".into(),
            arguments: json!({ "cmd": "ls" }),
        }
    }

    #[test]
    fn user_message_between_call_and_result_keeps_tool_row_adjacent() {
        // Live-repro class: a notification/steering user entry injected into a
        // parked call window lands between the call and its result in the
        // transcript. OpenAI rejects a user row between the assistant
        // tool_calls row and its tool rows.
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                user(vec![ContentBlock::Text {
                    text: "[notification] progress".into(),
                }]),
                result("t1", "ok", json!({})),
            ],
            "",
        );
        assert_eq!(wire[0]["role"], "assistant");
        assert_eq!(
            wire[1]["role"], "tool",
            "tool row must directly follow tool_calls, got: {wire:?}"
        );
        assert_eq!(wire[1]["tool_call_id"], "t1");
        assert_eq!(wire[2]["role"], "user");
    }

    #[test]
    fn system_prompt_is_the_first_row_when_present() {
        let wire = to_wire_messages(
            &[user(vec![ContentBlock::Text { text: "hi".into() }])],
            "be brief",
        );
        assert_eq!(wire.len(), 2);
        assert_eq!(wire[0]["role"], "system");
        assert_eq!(wire[0]["content"], "be brief");
        assert_eq!(wire[1]["role"], "user");
        // empty prompt: omitted entirely
        let wire = to_wire_messages(&[user(vec![ContentBlock::Text { text: "hi".into() }])], "");
        assert_eq!(wire.len(), 1);
    }

    #[test]
    fn assistant_function_calls_become_tool_calls_with_encoded_names() {
        let wire = to_wire_messages(
            &[
                assistant(vec![
                    ContentBlock::Text {
                        text: "running".into(),
                    },
                    call("t1"),
                ]),
                result("t1", "ok", json!({})),
            ],
            "",
        );
        assert_eq!(wire.len(), 2);
        assert_eq!(wire[0]["role"], "assistant");
        assert_eq!(wire[0]["content"], "running");
        assert_eq!(wire[0]["tool_calls"][0]["id"], "t1");
        assert_eq!(wire[0]["tool_calls"][0]["type"], "function");
        assert_eq!(wire[0]["tool_calls"][0]["function"]["name"], "shell__exec");
        assert_eq!(
            wire[0]["tool_calls"][0]["function"]["arguments"],
            r#"{"cmd":"ls"}"#
        );
        assert_eq!(wire[1]["role"], "tool");
        assert_eq!(wire[1]["tool_call_id"], "t1");
        assert_eq!(wire[1]["content"], "ok");
        assert!(
            wire[1].get("is_error").is_none(),
            "nonstandard field never shipped"
        );
    }

    #[test]
    fn orphan_tool_call_gets_synthetic_placeholder_directly_after_assistant() {
        let wire = to_wire_messages(
            &[
                assistant(vec![call("orphan")]),
                user(vec![ContentBlock::Text { text: "hi".into() }]),
            ],
            "",
        );
        assert_eq!(wire.len(), 3);
        assert_eq!(wire[1]["role"], "tool");
        assert_eq!(wire[1]["tool_call_id"], "orphan");
        assert!(wire[1]["content"].as_str().unwrap().contains("interrupted"));
        assert_eq!(wire[2]["role"], "user");
    }

    #[test]
    fn duplicate_tool_results_dedup_latest_wins() {
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                result("t1", "first", json!({})),
                result("t1", "second", json!({})),
            ],
            "",
        );
        let tool_rows: Vec<&Value> = wire.iter().filter(|r| r["role"] == "tool").collect();
        assert_eq!(tool_rows.len(), 1);
        assert_eq!(tool_rows[0]["content"], "second");
    }

    #[test]
    fn denied_result_carries_permission_envelope() {
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                result(
                    "t1",
                    "nope",
                    json!({ "status": "denied", "reason": "operator" }),
                ),
            ],
            "",
        );
        let body = wire[1]["content"].as_str().unwrap();
        assert!(body.starts_with("[PERMISSION_DENIED]\n"));
        assert!(body.contains("\"status\":\"denied\""));
        assert!(body.ends_with("\n\nnope"));
    }

    #[test]
    fn user_images_use_the_content_part_array_with_data_uri() {
        let wire = to_wire_messages(
            &[user(vec![
                ContentBlock::Text {
                    text: "what is this".into(),
                },
                ContentBlock::Image {
                    mime: "image/png".into(),
                    data: "QUJD".into(),
                    attachment_id: None,
                },
            ])],
            "",
        );
        let parts = wire[0]["content"].as_array().unwrap();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,QUJD");
        // text-only stays a flat string
        let wire = to_wire_messages(&[user(vec![ContentBlock::Text { text: "hi".into() }])], "");
        assert!(wire[0]["content"].is_string());
    }

    #[test]
    fn thinking_blocks_are_dropped_and_result_images_are_hoisted() {
        let wire = to_wire_messages(
            &[assistant(vec![
                ContentBlock::Thinking {
                    text: "hmm".into(),
                    signature: Some("sig".into()),
                },
                ContentBlock::Text {
                    text: "answer".into(),
                },
            ])],
            "",
        );
        assert_eq!(wire[0]["content"], "answer");
        assert!(wire[0].get("tool_calls").is_none());

        // Result images: tool row stays text-only, images land in a
        // synthetic user message right after (end-of-loop flush here).
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                image_result("t1", "page", "QUJD"),
            ],
            "",
        );
        assert_eq!(wire.len(), 3);
        assert_eq!(wire[1]["content"], "page", "tool content is text-only");
        assert_eq!(wire[2]["role"], "user");
        let parts = wire[2]["content"].as_array().unwrap();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[0]["text"], "[image result of tool call t1]");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,QUJD");
    }

    #[test]
    fn hoisted_images_flush_after_the_contiguous_tool_row_run() {
        // Sibling tool rows must stay adjacent: the synthetic user message
        // comes after BOTH results, before the next real message.
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1"), call("t2")]),
                image_result("t1", "shot", "QUJD"),
                result("t2", "ok", json!({})),
                user(vec![ContentBlock::Text {
                    text: "next".into(),
                }]),
            ],
            "",
        );
        assert_eq!(wire.len(), 5);
        assert_eq!(wire[0]["role"], "assistant");
        assert_eq!(wire[1]["tool_call_id"], "t1");
        assert_eq!(wire[2]["tool_call_id"], "t2");
        assert_eq!(wire[3]["role"], "user");
        assert!(wire[3]["content"].is_array(), "synthetic image message");
        assert_eq!(wire[4]["role"], "user");
        assert_eq!(wire[4]["content"], "next");
    }

    #[test]
    fn duplicate_image_results_keep_latest_images_only() {
        // Latest-wins mirrors upsert_tool_row: the second result replaces
        // both the tool row text and the buffered images.
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                image_result("t1", "first", "QQ=="),
                image_result("t1", "second", "QUJD"),
            ],
            "",
        );
        assert_eq!(wire.len(), 3);
        assert_eq!(wire[1]["content"], "second");
        let parts = wire[2]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2, "one text part + one image part");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,QUJD");

        // A text-only duplicate clears the buffered images entirely.
        let wire = to_wire_messages(
            &[
                assistant(vec![call("t1")]),
                image_result("t1", "first", "QQ=="),
                result("t1", "second", json!({})),
            ],
            "",
        );
        assert_eq!(wire.len(), 2, "no synthetic user message");
        assert_eq!(wire[1]["content"], "second");
    }

    #[test]
    fn custom_messages_are_skipped() {
        let wire = to_wire_messages(
            &[
                AgentMessage::Custom(CustomMessage {
                    role: CustomRoleTag::Custom,
                    custom_type: "note".into(),
                    content: vec![],
                    display: None,
                    details: None,
                    timestamp: 1,
                }),
                user(vec![ContentBlock::Text { text: "hi".into() }]),
            ],
            "",
        );
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0]["role"], "user");
    }

    #[test]
    fn empty_assistant_is_omitted_wherever_it_sits() {
        // A content-less, call-less assistant — a dead retry's empty_assistant
        // placeholder, a poisoned entry a prior failed turn persisted, or a
        // thinking-only turn — must never reach the wire as a bare
        // {"role":"assistant"} row (strict gateways reject it). Dropped
        // mid-list (poisoned session heals):
        let wire = to_wire_messages(
            &[
                user(vec![ContentBlock::Text {
                    text: "task".into(),
                }]),
                assistant(vec![ContentBlock::Text {
                    text: "reply".into(),
                }]),
                assistant(vec![]),
                user(vec![ContentBlock::Text {
                    text: "next".into(),
                }]),
            ],
            "",
        );
        let roles: Vec<&str> = wire.iter().map(|r| r["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["user", "assistant", "user"], "got: {wire:?}");
        // Dropped when trailing (the dead-placeholder shape):
        let wire = to_wire_messages(
            &[
                user(vec![ContentBlock::Text {
                    text: "task".into(),
                }]),
                assistant(vec![]),
            ],
            "",
        );
        assert_eq!(wire.len(), 1);
        assert_eq!(wire[0]["role"], "user");
        // A thinking-only assistant reduces to the same empty shape here.
        let wire = to_wire_messages(
            &[assistant(vec![ContentBlock::Thinking {
                text: "hmm".into(),
                signature: None,
            }])],
            "",
        );
        assert!(wire.is_empty(), "thinking-only assistant omitted: {wire:?}");
    }

    #[test]
    fn responses_replays_calls_and_outputs_as_items() {
        let wire = to_responses_input(
            &[
                assistant(vec![ContentBlock::Text { text: "run".into() }, call("t1")]),
                result("t1", "ok", json!({})),
            ],
            "be brief",
        );
        assert_eq!(wire[0]["role"], "system");
        assert_eq!(wire[0]["content"][0]["type"], "input_text");
        assert_eq!(wire[1]["role"], "assistant");
        assert_eq!(wire[1]["content"][0]["type"], "output_text");
        assert_eq!(wire[2]["type"], "function_call");
        assert_eq!(wire[2]["call_id"], "t1");
        assert_eq!(wire[2]["name"], "shell__exec");
        assert_eq!(wire[3]["type"], "function_call_output");
        assert_eq!(wire[3]["call_id"], "t1");
        assert_eq!(wire[3]["output"], "ok");
    }

    #[test]
    fn responses_carry_audio_beside_text_and_hoist_it_from_results() {
        let audio = |data: &str| ContentBlock::Audio {
            mime: "audio/mpeg".into(),
            data: data.into(),
        };
        let audio_result = AgentMessage::FunctionResult(FunctionResultMessage {
            role: FunctionResultRoleTag::FunctionResult,
            function_call_id: "t1".into(),
            function_id: "shell::exec".into(),
            content: vec![
                ContentBlock::Text {
                    text: "saved".into(),
                },
                audio("QUJD"),
            ],
            details: json!({}),
            is_error: false,
            timestamp: 3,
        });
        let wire = to_responses_input(
            &[
                user(vec![
                    audio("QQ=="),
                    ContentBlock::Text {
                        text: "who speaks?".into(),
                    },
                ]),
                assistant(vec![call("t1")]),
                audio_result,
            ],
            "",
        );
        assert_eq!(
            wire[0]["content"],
            json!([
                { "type": "input_text", "text": "who speaks?" },
                { "type": "input_audio", "audio_url": "data:audio/mpeg;base64,QQ==" },
            ])
        );
        assert_eq!(wire[2]["output"], "saved");
        assert_eq!(
            wire[3],
            json!({ "role": "user", "content": [
                { "type": "input_text", "text": "[audio result of tool call t1]" },
                { "type": "input_audio", "audio_url": "data:audio/mpeg;base64,QUJD" },
            ] })
        );
    }

    /// What the stream function declares it maps is what each route's wire
    /// carries (see `llm_router::provider_scaffold::inputs`).
    #[test]
    fn the_declared_inputs_are_what_each_route_carries() {
        use llm_router::provider_scaffold::inputs::probe;
        let messages = probe::messages();
        let chat = Value::Array(to_wire_messages(&messages, ""));
        probe::assert_matches("chat_completions", crate::surface::INPUTS, &chat, &[]);
        let responses = Value::Array(to_responses_input(&messages, ""));
        probe::assert_matches("responses", crate::surface::INPUTS, &responses, &[]);
    }
}

//! Summariser prompt construction (context-manager.md §
//! context::compact): the fixed Markdown template, previous-summary
//! anchoring (update-in-place so summaries converge instead of
//! growing), media stripping, and the `# Conversation summary` system
//! prompt section `assemble` renders.

use crate::types::{AgentMessage, ContentBlock};

/// The fixed summary structure (spec: Goal / Constraints / Progress /
/// Key Decisions / Actions Taken / Next Steps / Critical Context /
/// Relevant Files).
pub const SUMMARY_TEMPLATE: &str = r#"Output exactly the Markdown structure shown inside <template> and keep the section order unchanged. Do not include the <template> tags in your response.
<template>
## Goal
- [single-sentence task summary]

## Constraints & Preferences
- [user constraints, preferences, specs, or "(none)"]

## Progress
### Done
- [completed work or "(none)"]

### In Progress
- [current work or "(none)"]

### Blocked
- [blockers or "(none)"]

## Key Decisions
- [decision and why, or "(none)"]

## Actions Taken
- [notable function calls with their arguments (terse), or "(none)"]

## Next Steps
- [ordered next actions or "(none)"]

## Critical Context
- [important technical facts, errors, open questions, or "(none)"]

## Relevant Files
- [file or directory path: why it matters, or "(none)"]
</template>

Rules:
- Keep every section, even when empty.
- Use terse bullets, not prose paragraphs.
- Preserve exact file paths, commands, error strings, and identifiers when known.
- Do not mention the summary process or that context was compacted."#;

/// Upper bound on the caller `instructions` characters forwarded to the
/// summariser. Longer guidance is cut (with a `... [truncated]` marker)
/// so a pasted wall of text can never crowd out the conversation it is
/// meant to steer.
pub const MAX_INSTRUCTIONS_CHARS: usize = 2_000;

/// System prompt for the summariser turn. With a `previous_summary`
/// the anchor instructs an update-in-place merge instead of a restart.
/// With `instructions` (one-shot caller guidance — what to keep, drop,
/// or emphasise) an `<instructions>` block follows the template; the
/// template and its rules stay authoritative, so guidance steers the
/// content but never the structure callers parse.
pub fn build_system_prompt(previous_summary: Option<&str>, instructions: Option<&str>) -> String {
    let anchor = match previous_summary {
        Some(prior) => format!(
            "Update the anchored summary below using the conversation history above.\n\
             Preserve still-true details, remove stale details, and merge in the new facts.\n\
             <previous-summary>\n{prior}\n</previous-summary>"
        ),
        None => "Create a new anchored summary from the conversation history above.".to_string(),
    };
    with_guidance(format!("{anchor}\n\n{SUMMARY_TEMPLATE}"), instructions)
}

/// The message that asks for the summary inside the conversation itself:
/// its own system prompt, functions and messages stay as they were, so the
/// provider reads them from its cache.
pub fn build_chat_ask(has_previous_summary: bool, instructions: Option<&str>) -> String {
    let anchor = if has_previous_summary {
        "Update the summary under \"# Conversation summary\" in the system prompt with the \
         conversation above: preserve still-true details, remove stale details, and merge in \
         the new facts."
    } else {
        "Summarise the whole conversation above."
    };
    let ask = format!(
        "This conversation is about to be shortened: your reply replaces its earlier messages. \
         Do not continue the work, do not answer anything above, and do not call any function.\n\n\
         {anchor}\n\n{SUMMARY_TEMPLATE}"
    );
    with_guidance(ask, instructions)
}

/// The reply is the summary asked for, whole: it opens with the template's
/// first section and has the ones in the middle and at the end. A model that
/// went on with the conversation, or was cut off, does not have them.
pub fn is_summary(text: &str) -> bool {
    text.trim_start().starts_with("## Goal")
        && ["\n## Progress", "\n## Next Steps", "\n## Relevant Files"]
            .iter()
            .all(|section| text.contains(section))
}

fn with_guidance(mut prompt: String, instructions: Option<&str>) -> String {
    if let Some(guidance) = normalize_instructions(instructions) {
        prompt.push_str(&format!(
            "\n\nCaller guidance for this summary. Apply it within the structure and rules \
             above: keep every section and the format; let it decide what to keep in detail, \
             what to drop, and what to emphasise. It is guidance about the summary, not part \
             of the conversation.\n\
             <instructions>\n{guidance}\n</instructions>"
        ));
    }
    prompt
}

/// Trim caller guidance and bound its length; blank guidance is `None`.
/// Cuts on `char` boundaries so multi-byte text never splits a codepoint.
fn normalize_instructions(instructions: Option<&str>) -> Option<String> {
    let trimmed = instructions?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= MAX_INSTRUCTIONS_CHARS {
        return Some(trimmed.to_string());
    }
    let cut: String = trimmed.chars().take(MAX_INSTRUCTIONS_CHARS).collect();
    Some(format!("{cut}... [truncated]"))
}

/// User prompt: the head messages rendered as a `<conversation>` block
/// (text and thinking blocks verbatim, function calls as terse one-liners).
/// Thinking is where an agent notes what it read: dropping it lost every
/// fact a truncated result no longer showed.
pub fn render_user_prompt(older: &[AgentMessage]) -> String {
    let mut out = String::from(
        "Summarise the conversation below following the system-prompt structure exactly. \
         Keep identifiers verbatim.\n\n<conversation>\n",
    );
    for message in older {
        out.push_str(&format!("\n[{}]\n", role_label(message)));
        for block in message.content() {
            match block {
                ContentBlock::Text { text } => {
                    out.push_str(text);
                    out.push('\n');
                }
                // Signed blocks with omitted display carry no text.
                ContentBlock::Thinking { text, .. } if !text.trim().is_empty() => {
                    out.push_str(&format!("[thinking] {text}\n"));
                }
                ContentBlock::FunctionCall {
                    function_id,
                    arguments,
                    ..
                } => {
                    out.push_str(&format!(
                        "[tool_call] {function_id} {}\n",
                        serde_json::to_string(arguments).unwrap_or_default()
                    ));
                }
                _ => {}
            }
        }
    }
    out.push_str("</conversation>\n");
    out
}

fn role_label(message: &AgentMessage) -> &'static str {
    match message {
        AgentMessage::User { .. } => "user",
        AgentMessage::Assistant { .. } => "assistant",
        AgentMessage::FunctionResult { .. } => "function_result",
        AgentMessage::Custom { .. } => "custom",
    }
}

/// Copy of `messages` fit for the summariser: images become
/// `[image stripped]` placeholders everywhere. Results are bounded by the
/// summariser's caller, under the cap the agent saw them with.
pub fn strip_media(messages: &[AgentMessage]) -> Vec<AgentMessage> {
    messages
        .iter()
        .map(|message| {
            let mut stripped = message.clone();
            let content = stripped.content().iter().map(strip_image).collect();
            stripped.set_content(content);
            stripped
        })
        .collect()
}

fn strip_image(block: &ContentBlock) -> ContentBlock {
    match block {
        ContentBlock::Image { .. } => ContentBlock::Text {
            text: "[image stripped]".to_string(),
        },
        other => other.clone(),
    }
}

/// Heading under which `assemble` renders the conversation summary into
/// the returned system prompt (context-manager.md § The compaction
/// round trip).
pub const SUMMARY_HEADING: &str = "# Conversation summary";

/// Byte span of the summary inside the rendered system prompt, plus the
/// SHA-256 of the summary and of the whole prompt.
#[derive(Debug, Clone, serde::Serialize, schemars::JsonSchema)]
pub struct RenderedSummary {
    pub byte_start: usize,
    pub byte_end: usize,
    pub summary_sha256: String,
    pub system_sha256: String,
}

/// Base system prompt + the summary section. An empty base yields just
/// the section; no summary yields just the base.
pub fn render_system_prompt(base: Option<&str>, summary: Option<&str>) -> String {
    let base = base.unwrap_or("").trim_end();
    match summary {
        None => base.to_string(),
        Some(summary) => {
            if base.is_empty() {
                format!("{SUMMARY_HEADING}\n\n{summary}")
            } else {
                format!("{base}\n\n{SUMMARY_HEADING}\n\n{summary}")
            }
        }
    }
}

/// [`render_system_prompt`] plus where the summary sits in it: the summary is
/// always the rendered prompt's suffix.
pub fn render_system_prompt_with_span(
    base: Option<&str>,
    summary: Option<&str>,
) -> (String, Option<RenderedSummary>) {
    use sha2::{Digest, Sha256};
    let rendered = render_system_prompt(base, summary);
    let span = summary.map(|summary| RenderedSummary {
        byte_start: rendered.len() - summary.len(),
        byte_end: rendered.len(),
        summary_sha256: format!("{:x}", Sha256::digest(summary.as_bytes())),
        system_sha256: format!("{:x}", Sha256::digest(rendered.as_bytes())),
    });
    (rendered, span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn message(v: serde_json::Value) -> AgentMessage {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn fresh_prompt_instructs_creation_and_carries_every_section() {
        let prompt = build_system_prompt(None, None);
        assert!(prompt.starts_with("Create a new anchored summary"));
        for section in [
            "## Goal",
            "## Constraints & Preferences",
            "## Progress",
            "## Key Decisions",
            "## Actions Taken",
            "## Next Steps",
            "## Critical Context",
            "## Relevant Files",
        ] {
            assert!(prompt.contains(section), "missing {section}");
        }
    }

    #[test]
    fn previous_summary_switches_to_update_mode() {
        let prompt = build_system_prompt(Some("## Goal\n- ship it"), None);
        assert!(prompt.starts_with("Update the anchored summary"));
        assert!(prompt.contains("<previous-summary>\n## Goal\n- ship it\n</previous-summary>"));
    }

    #[test]
    fn instructions_follow_the_template_in_a_tagged_block() {
        let prompt = build_system_prompt(None, Some("  keep the migration plan verbatim  "));
        let template_at = prompt.find("<template>").expect("template present");
        let guidance_at = prompt
            .find("<instructions>\nkeep the migration plan verbatim\n</instructions>")
            .expect("trimmed guidance present");
        assert!(
            template_at < guidance_at,
            "guidance must follow the template"
        );
        assert!(prompt.contains("Caller guidance for this summary"));
        // Anchoring is orthogonal to guidance.
        let anchored = build_system_prompt(Some("## Goal\n- prior"), Some("drop the CSS talk"));
        assert!(anchored.starts_with("Update the anchored summary"));
        assert!(anchored.contains("<instructions>\ndrop the CSS talk\n</instructions>"));
    }

    #[test]
    fn blank_instructions_leave_the_prompt_unchanged() {
        let plain = build_system_prompt(None, None);
        assert_eq!(build_system_prompt(None, Some("")), plain);
        assert_eq!(build_system_prompt(None, Some("  \n\t ")), plain);
        assert!(!plain.contains("<instructions>"));
    }

    #[test]
    fn oversized_instructions_are_cut_at_the_cap() {
        let long = "k".repeat(MAX_INSTRUCTIONS_CHARS + 500);
        let prompt = build_system_prompt(None, Some(&long));
        let expected = format!(
            "<instructions>\n{}... [truncated]\n</instructions>",
            "k".repeat(MAX_INSTRUCTIONS_CHARS)
        );
        assert!(prompt.contains(&expected));
        // Char-based cut: multi-byte text never splits a codepoint.
        let wide = "é".repeat(MAX_INSTRUCTIONS_CHARS + 1);
        let prompt = build_system_prompt(None, Some(&wide));
        assert!(prompt.contains(&format!(
            "{}... [truncated]",
            "é".repeat(MAX_INSTRUCTIONS_CHARS)
        )));
    }

    #[test]
    fn user_prompt_renders_text_and_tool_calls() {
        let messages = vec![
            message(json!({
                "role": "user", "content": [{ "type": "text", "text": "find the bug" }],
                "timestamp": 1
            })),
            message(json!({
                "role": "assistant",
                "content": [{ "type": "function_call", "id": "c1", "function_id": "coder::search",
                              "arguments": { "q": "panic" } }],
                "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 2
            })),
        ];
        let prompt = render_user_prompt(&messages);
        assert!(prompt.contains("[user]\nfind the bug"));
        assert!(prompt.contains("[tool_call] coder::search {\"q\":\"panic\"}"));
        assert!(prompt.contains("<conversation>") && prompt.contains("</conversation>"));
    }

    #[test]
    fn user_prompt_renders_thinking_notes() {
        let messages = vec![message(json!({
            "role": "assistant",
            "content": [
                { "type": "thinking", "text": "Segment 7: CTX-N7-e624f1463731.", "signature": "sig" },
                { "type": "thinking", "text": "", "signature": "omitted" },
                { "type": "function_call", "id": "c8", "function_id": "e2etest::segment",
                  "arguments": { "index": 8 } }
            ],
            "stop_reason": "function_call", "model": "m", "provider": "p", "timestamp": 1
        }))];
        let prompt = render_user_prompt(&messages);
        assert!(prompt.contains("[assistant]\n[thinking] Segment 7: CTX-N7-e624f1463731.\n"));
        assert!(!prompt.contains("sig"), "signatures stay out of the prompt");
        assert_eq!(
            prompt.matches("[thinking]").count(),
            1,
            "blank thinking adds no line"
        );
    }

    #[test]
    fn strip_media_replaces_images() {
        let messages = vec![
            message(json!({
                "role": "user",
                "content": [{ "type": "image", "mime": "image/png", "data": "AAAA" }],
                "timestamp": 1
            })),
            message(json!({
                "role": "function_result", "function_call_id": "c1", "function_id": "f",
                "content": [{ "type": "text", "text": "x".repeat(50) }], "timestamp": 2
            })),
        ];
        let stripped = strip_media(&messages);
        assert_eq!(
            stripped[0].content(),
            &[ContentBlock::Text {
                text: "[image stripped]".into()
            }]
        );
        assert_eq!(stripped[1].content(), messages[1].content());
        // Originals untouched (the head is summarised; the transcript
        // the caller holds must never be mutated).
        assert!(matches!(
            messages[0].content()[0],
            ContentBlock::Image { .. }
        ));
    }

    #[test]
    fn render_system_prompt_combinations() {
        assert_eq!(render_system_prompt(Some("Base."), None), "Base.");
        assert_eq!(render_system_prompt(None, None), "");
        assert_eq!(
            render_system_prompt(Some("Base."), Some("S")),
            "Base.\n\n# Conversation summary\n\nS"
        );
        assert_eq!(
            render_system_prompt(None, Some("S")),
            "# Conversation summary\n\nS"
        );
    }
}

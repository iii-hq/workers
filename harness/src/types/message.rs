//! The canonical transcript message union (README § Messages). Untagged,
//! disambiguated by single-variant role tags — wire-identical to
//! `session-manager` / `llm-router`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::types::attachment_names::{self, FileNames};
use crate::types::content::ContentBlock;
use crate::types::event::{ErrorKind, StopReason, Usage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum UserRoleTag {
    #[serde(rename = "user")]
    User,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum AssistantRoleTag {
    #[serde(rename = "assistant")]
    Assistant,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum FunctionResultRoleTag {
    #[serde(rename = "function_result")]
    FunctionResult,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum CustomRoleTag {
    #[serde(rename = "custom")]
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UserMessage {
    pub role: UserRoleTag,
    pub content: Vec<ContentBlock>,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AssistantMessage {
    pub role: AssistantRoleTag,
    pub content: Vec<ContentBlock>,
    pub stop_reason: StopReason,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_stop_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<ErrorKind>,
    /// What a `rate_limited` error says beyond its kind (D147): a Claude Code
    /// account's usage limit, its window and its reset. Absent on any other
    /// message; a reader that predates it ignores the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_details: Option<ErrorDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// The reply is still streaming into the transcript: `stop_reason` is a
    /// placeholder until the final write records the real one and the
    /// session store clears this flag. A streaming reply whose turn is no
    /// longer running (`harness::status`) was abandoned mid-stream.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub streaming: bool,
    pub model: String,
    pub provider: String,
    /// It names the agent worker that wrote it (session-manager's `agent`):
    /// another harness ran the turn. The harness's own replies name none. Read
    /// only: nothing this harness writes or answers has it.
    #[serde(
        default,
        rename = "agent",
        skip_serializing,
        deserialize_with = "is_named"
    )]
    #[schemars(skip)]
    pub by_agent: bool,
    pub timestamp: i64,
}

fn is_named<'de, D: serde::Deserializer<'de>>(from: D) -> Result<bool, D::Error> {
    Ok(Option::<serde::de::IgnoredAny>::deserialize(from)?.is_some())
}

/// The details of a provider error that its kind does not carry
/// (chat-projects contract C). The kind stays `rate_limited`: a usage limit is
/// that kind with `usage_limit: true`, and neither the router nor the
/// harness's transient resume retries it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ErrorDetails {
    /// The account reached its plan's usage limit: retrying before the reset
    /// cannot succeed.
    #[serde(default)]
    pub usage_limit: bool,
    /// The limit's window: `five_hour` or `week`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    /// When the window resets, in unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<u64>,
}

impl ErrorDetails {
    /// The details of a usage limit, when these are one.
    pub fn usage_limit(details: Option<&Self>) -> Option<&Self> {
        details.filter(|details| details.usage_limit)
    }
}

impl AssistantMessage {
    pub fn has_content(&self) -> bool {
        self.content
            .iter()
            .any(|block| !matches!(block, ContentBlock::Text { text } if text.trim().is_empty()))
    }

    /// Cut at the output limit before any function call or reply text: only
    /// reasoning, or nothing. The model decided nothing in it.
    pub fn cut_before_reply(&self) -> bool {
        self.stop_reason == StopReason::Length
            && !crate::description::has_reply_text(&self.content)
            && !self
                .content
                .iter()
                .any(|block| matches!(block, ContentBlock::FunctionCall { .. }))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FunctionResultMessage {
    pub role: FunctionResultRoleTag,
    pub function_call_id: String,
    pub function_id: String,
    pub content: Vec<ContentBlock>,
    pub details: serde_json::Value,
    pub is_error: bool,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CustomMessage {
    pub role: CustomRoleTag,
    pub custom_type: String,
    pub content: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
    pub timestamp: i64,
}

/// The canonical transcript message union. Untagged: the single-variant
/// role tags disambiguate deserialization (assistant/function_result/custom
/// are tried before user so their required fields gate the match).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum AgentMessage {
    Assistant(AssistantMessage),
    FunctionResult(FunctionResultMessage),
    Custom(CustomMessage),
    User(UserMessage),
}

impl AgentMessage {
    /// Current epoch milliseconds — the timestamp every message the loop
    /// writes carries.
    pub fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    /// A user text message (the `harness::send` string-sugar form).
    pub fn user_text(text: impl Into<String>) -> Self {
        AgentMessage::User(UserMessage {
            role: UserRoleTag::User,
            content: vec![ContentBlock::text(text)],
            timestamp: Self::now_ms(),
        })
    }

    pub fn timestamp(&self) -> i64 {
        match self {
            AgentMessage::User(m) => m.timestamp,
            AgentMessage::Assistant(m) => m.timestamp,
            AgentMessage::FunctionResult(m) => m.timestamp,
            AgentMessage::Custom(m) => m.timestamp,
        }
    }

    pub fn role_str(&self) -> &'static str {
        match self {
            AgentMessage::User(_) => "user",
            AgentMessage::Assistant(_) => "assistant",
            AgentMessage::FunctionResult(_) => "function_result",
            AgentMessage::Custom(_) => "custom",
        }
    }

    pub(crate) fn content(&self) -> &[ContentBlock] {
        match self {
            AgentMessage::User(m) => &m.content,
            AgentMessage::Assistant(m) => &m.content,
            AgentMessage::FunctionResult(m) => &m.content,
            AgentMessage::Custom(m) => &m.content,
        }
    }

    pub(crate) fn content_mut(&mut self) -> &mut Vec<ContentBlock> {
        match self {
            AgentMessage::User(m) => &mut m.content,
            AgentMessage::Assistant(m) => &mut m.content,
            AgentMessage::FunctionResult(m) => &mut m.content,
            AgentMessage::Custom(m) => &mut m.content,
        }
    }

    /// Rewrite every attachment reference in this message's content for the
    /// model: each `file` block becomes, in place, its `<attachment>` text
    /// block naming `session::read-attachment` for `session_id`, and `image`
    /// blocks lose their `attachment_id` link (see
    /// [`ContentBlock::strip_files`]). In a user message whose words hold the
    /// tokens of files, their names stand there instead, and each picture has
    /// its note right before it ([`attachment_names::place`]; `earlier`: the
    /// files earlier messages carried). Call it on the MODEL-BOUND copy only —
    /// the persisted transcript keeps its references. A no-op (no allocation)
    /// when the message carries no reference. What a person sent also loses
    /// its blank text ([`ContentBlock::drop_blank_text`]): a session whose
    /// transcript already holds such a block goes on working.
    pub fn strip_file_blocks(&mut self, session_id: Option<&str>, earlier: &FileNames) {
        if let AgentMessage::User(m) = self
            && let Some(placed) = attachment_names::place(&m.content, session_id, earlier)
        {
            m.content = placed;
        }
        let sent = matches!(self, AgentMessage::User(_) | AgentMessage::Custom(_));
        let content = self.content_mut();
        if sent {
            ContentBlock::drop_blank_text(content);
        }
        if ContentBlock::contains_attachment_refs(content) {
            *content = ContentBlock::strip_files(content, session_id);
        }
    }

    /// Drop an assistant message's `thinking` / `redacted_thinking` blocks,
    /// keeping its text and calls (model-bound copy only).
    pub fn strip_thinking(&mut self) {
        if let AgentMessage::Assistant(m) = self {
            m.content.retain(|b| {
                !matches!(
                    b,
                    ContentBlock::Thinking { .. } | ContentBlock::RedactedThinking { .. }
                )
            });
        }
    }
}

/// An empty assistant message to stream into (deterministic-id append
/// before deltas arrive).
pub fn empty_assistant(provider: &str, model: &str) -> AssistantMessage {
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
        streaming: false,
        model: model.to_string(),
        provider: provider.to_string(),
        by_agent: false,
        timestamp: AgentMessage::now_ms(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_thinking_keeps_an_assistant_turns_text_and_calls_only() {
        let call = ContentBlock::FunctionCall {
            id: "c1".into(),
            function_id: "shell::exec".into(),
            arguments: serde_json::json!({}),
        };
        let mut reply = empty_assistant("anthropic", "claude-sonnet-5-5");
        reply.content = vec![
            ContentBlock::Thinking {
                text: String::new(),
                signature: Some("sig".into()),
            },
            ContentBlock::RedactedThinking { data: "x".into() },
            ContentBlock::text("ok"),
            call.clone(),
        ];
        let mut message = AgentMessage::Assistant(reply);
        message.strip_thinking();
        match message {
            AgentMessage::Assistant(a) => {
                assert_eq!(a.content, vec![ContentBlock::text("ok"), call])
            }
            other => panic!("{other:?}"),
        }
        let user = AgentMessage::user_text("hi");
        let mut stripped = user.clone();
        stripped.strip_thinking();
        assert_eq!(stripped, user);
    }
}

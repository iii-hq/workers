//! `shell::scm::*` — LLM-written git commit messages for the IDE's Commit
//! panel.
//!
//! The UI owns the git side: it runs `git diff`, trims it to a stat plus a
//! unified diff and passes the text in. Who writes comes from the worker's LIVE
//! configuration (`commit_messages`): the model the person set there, asked
//! here through `router::complete`, or else the router's small model
//! (`commit_draft.rs`). With a router too old for that, the chat's model is
//! asked here.
//! The calls go worker-to-worker, like `document::ocr`'s, so they need no
//! permission entry of their own.

use async_trait::async_trait;
use iii_sdk::IIIClient;
use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::commit_draft;
use crate::config::{CommitMessagesConfig, CommitThinking};

pub const CONFIG_FN_ID: &str = "shell::scm::commit-message-config";
pub const COMMIT_MESSAGE_FN_ID: &str = "shell::scm::commit-message";

/// Longest `changes` text sent to the model, in characters.
pub const MAX_CHANGES_CHARS: usize = 60_000;
const TRUNCATED_MARKER: &str = "[diff truncated]";
const MAX_OUTPUT_TOKENS: u64 = 1024;
/// A reasoning model over a 60k-char diff can think for a while.
const COMPLETE_TIMEOUT_MS: u64 = 120_000;

/// No model configured and none passed by the caller, or none that can write
/// right now.
pub const CODE_NO_MODEL: &str = "NO_MODEL";
/// A level only the model's provider knows, for a model named without one.
pub const CODE_LEVEL_NEEDS_PROVIDER: &str = "LEVEL_NEEDS_PROVIDER";
/// `changes` was empty or whitespace.
pub const CODE_EMPTY_CHANGES: &str = "EMPTY_CHANGES";
/// `router::complete` or `router::draft` failed, or the model's turn ended in
/// an error.
pub const CODE_ROUTER_FAILED: &str = "ROUTER_FAILED";
/// The model answered with no usable text.
pub const CODE_EMPTY_MESSAGE: &str = "EMPTY_MESSAGE";

const PROMPT_INTRO: &str = "You write git commit messages for the change the user shows you.
Reply with the commit message only: no preamble, no quotes, no Markdown fences.";
/// What a good message is, whoever writes it.
pub const MESSAGE_RULES: &str = "First line: an imperative summary of at most 72 characters.
If the change needs explaining, add a blank line and a short body wrapped at 72 characters that says what changed and why.
Match the style of the repository's recent subjects when they are given.";

// Like every request type here (see `ListRequest`), NOT `deny_unknown_fields`:
// the engine injects `_caller_worker_id` into every call's payload, so a
// strict struct would reject every call.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitMessageConfigRequest {}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CommitMessageConfigResponse {
    /// Configured `commit_messages.model`, trimmed; null when unset.
    pub model: Option<String>,
    /// Configured reasoning effort: `default` or one of the model's levels.
    pub thinking: CommitThinking,
    /// Configured `commit_messages.instructions`.
    pub instructions: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommitMessageRequest {
    /// Diff text prepared by the UI (stat + unified diff). Capped at 60000
    /// characters; the rest is cut and marked `[diff truncated]`.
    pub changes: String,
    /// Recent commit subjects of the repository, for style.
    #[serde(default)]
    pub recent_subjects: Option<Vec<String>>,
    /// Where the message belongs, from general to specific, such as
    /// `["project:prj_1", "repo:owner/name"]`: the router's `writing`
    /// settings for these count.
    #[serde(default)]
    pub scope: Option<Vec<String>>,
    /// `provider::model` (or bare model id) used when
    /// `commit_messages.model` is unset and there is no `router::draft`: the
    /// chat's default model.
    #[serde(default)]
    pub fallback_model: Option<String>,
    /// A message to change instead of writing a new one.
    #[serde(default)]
    pub previous: Option<String>,
    /// What to do with `previous`; ignored without one.
    #[serde(default)]
    pub change: Option<MessageChange>,
}

impl CommitMessageRequest {
    /// `previous`, unless it is blank.
    pub fn previous(&self) -> Option<&str> {
        self.previous.as_deref().filter(|m| !m.trim().is_empty())
    }
}

// The values of `router::draft`. Plain comments on the variants keep the
// published schema a flat `enum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MessageChange {
    Shorter,
    // Another version of the same message.
    Again,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct CommitMessageResponse {
    /// The commit message: summary line, and a body when the change needs one.
    pub message: String,
    /// The model that wrote it.
    pub model: String,
}

/// The calls to a model, behind a seam so tests run without an engine.
#[async_trait]
pub trait Router: Send + Sync {
    /// `router::complete`
    async fn complete(&self, payload: Value) -> Result<Value, Error>;
    /// `router::draft`
    async fn draft(&self, payload: Value) -> Result<Value, Error>;
}

pub struct IiiRouter(pub IIIClient);

#[async_trait]
impl Router for IiiRouter {
    async fn complete(&self, payload: Value) -> Result<Value, Error> {
        self.0
            .call(CallRequest {
                function_id: "router::complete".to_string(),
                payload,
                action: None,
                timeout_ms: Some(COMPLETE_TIMEOUT_MS),
            })
            .await
    }

    async fn draft(&self, payload: Value) -> Result<Value, Error> {
        self.0
            .call(CallRequest {
                function_id: commit_draft::DRAFT_FN_ID.to_string(),
                payload,
                action: None,
                timeout_ms: Some(commit_draft::DRAFT_TIMEOUT_MS),
            })
            .await
    }
}

pub(super) fn fail(code: &str, message: impl Into<String>) -> Error {
    Error::Remote {
        code: code.to_string(),
        message: message.into(),
        stacktrace: None,
    }
}

pub fn commit_message_config(cfg: &CommitMessagesConfig) -> CommitMessageConfigResponse {
    CommitMessageConfigResponse {
        model: cfg.model_id().map(str::to_string),
        thinking: cfg.thinking.clone(),
        instructions: cfg.instructions.clone(),
    }
}

/// The configured model, else the caller's fallback, else `NO_MODEL`.
pub fn resolve_model(cfg: &CommitMessagesConfig, fallback: Option<&str>) -> Result<String, Error> {
    cfg.model_id()
        .or_else(|| fallback.map(str::trim).filter(|m| !m.is_empty()))
        .map(str::to_string)
        .ok_or_else(|| {
            fail(
                CODE_NO_MODEL,
                "no model for commit messages: set commit_messages.model in the IDE settings or \
                 pick a chat model",
            )
        })
}

/// `provider::model` → `(Some(provider), model)`; a bare id → `(None, id)`.
/// Splits on the FIRST `::` (model ids may contain `:` or further `::`); a
/// half-empty pair is not a provider split, so the whole id stays the model.
pub fn split_model(id: &str) -> (Option<&str>, &str) {
    match id.split_once("::") {
        Some((provider, model)) if !provider.is_empty() && !model.is_empty() => {
            (Some(provider), model)
        }
        _ => (None, id),
    }
}

/// `changes` cut to `MAX_CHANGES_CHARS` characters (never mid-character) with a
/// `[diff truncated]` line appended when something was cut.
pub fn cap_changes(changes: &str) -> String {
    match changes.char_indices().nth(MAX_CHANGES_CHARS) {
        None => changes.to_string(),
        Some((cut, _)) => {
            let kept = &changes[..cut];
            let sep = if kept.ends_with('\n') { "" } else { "\n" };
            format!("{kept}{sep}{TRUNCATED_MARKER}")
        }
    }
}

pub fn system_prompt(instructions: &str) -> String {
    let prompt = format!("{PROMPT_INTRO}\n{MESSAGE_RULES}");
    let instructions = instructions.trim();
    if instructions.is_empty() {
        return prompt;
    }
    format!(
        "{prompt}\n\nThe repository's own instructions win over the rules above:\n{instructions}"
    )
}

/// The user turn: recent subjects (blank ones dropped), then the change.
pub fn user_text(recent_subjects: &[String], changes: &str) -> String {
    let mut text = String::new();
    let subjects: Vec<&str> = recent_subjects
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if !subjects.is_empty() {
        text.push_str("Recent commit subjects in this repository:\n");
        for subject in subjects {
            text.push_str(&format!("- {subject}\n"));
        }
        text.push('\n');
    }
    text.push_str("The change to describe:\n");
    text.push_str(changes);
    text
}

/// The end of the user turn when there is a message to change.
fn previous_text(previous: &str, change: Option<MessageChange>) -> String {
    let wish = match change {
        Some(MessageChange::Shorter) => {
            "Make this previous message clearly shorter and keep its most important points:"
        }
        Some(MessageChange::Again) => {
            "Write another version of this previous message, with the same facts in other words:"
        }
        None => "Change this previous message to follow your rules and keep what is right:",
    };
    format!("\n\n{wish}\n{previous}")
}

/// The `router::complete` request. The level goes in the model's own word to
/// its provider, and as `thinking_level` where that has one; `default` sends
/// neither, so the model's own default applies.
pub fn build_payload(
    model_id: &str,
    thinking: &CommitThinking,
    system_prompt: &str,
    user_text: &str,
    timestamp_ms: u64,
) -> Value {
    let (provider, model) = split_model(model_id);
    let mut payload = json!({
        "model": model,
        "system_prompt": system_prompt,
        "messages": [{
            "role": "user",
            "content": [{ "type": "text", "text": user_text }],
            "timestamp": timestamp_ms,
        }],
        "max_output_tokens": MAX_OUTPUT_TOKENS,
    });
    if let Some(level) = thinking.shared() {
        payload["thinking_level"] = json!(level);
    }
    if let Some(provider) = provider {
        payload["provider"] = json!(provider);
        if let Some(level) = thinking.level().filter(|level| *level != "off") {
            payload["provider_options"] = json!({ provider: { "reasoning_effort": level } });
        }
    }
    payload
}

/// The `text` blocks of a `router::complete` answer, concatenated.
pub fn extract_text(answer: &Value) -> String {
    answer
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<String>()
        })
        .unwrap_or_default()
}

/// Models still wrap the message now and then despite the prompt: trim it,
/// unwrap one whole-text ``` fence (with or without a language tag), then one
/// pair of wrapping quotes.
pub fn clean_message(raw: &str) -> String {
    let text = strip_fence(raw.trim()).trim();
    strip_quotes(text).trim().to_string()
}

fn strip_fence(text: &str) -> &str {
    let Some(body) = text
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    else {
        return text;
    };
    // Two separate fences ("```a``` and ```b```") are not one wrapper.
    if body.contains("```") {
        return text;
    }
    match body.split_once('\n') {
        // A first line that is one bare word is the language tag; any other
        // first line is the message itself.
        Some((tag, rest)) if !tag.contains(char::is_whitespace) => rest,
        _ => body,
    }
}

pub(super) fn strip_quotes(text: &str) -> &str {
    for (open, close) in [('"', '"'), ('\'', '\''), ('\u{201c}', '\u{201d}')] {
        if let Some(inner) = text
            .strip_prefix(open)
            .and_then(|rest| rest.strip_suffix(close))
        {
            // `"fix a" and "fix b"` is two quotes, not one wrapper.
            if !inner.contains(open) && !inner.contains(close) {
                return inner;
            }
        }
    }
    text
}

/// A turn the router ended in error answers `Ok` with `stop_reason: "error"`
/// rather than failing the call; surface that as a router failure.
fn router_error_message(answer: &Value) -> Option<String> {
    let message = answer.get("message")?;
    if message.get("stop_reason").and_then(Value::as_str) != Some("error") {
        return None;
    }
    Some(
        message
            .get("error_message")
            .and_then(Value::as_str)
            .unwrap_or("the model ended its turn with an error")
            .to_string(),
    )
}

pub async fn commit_message(
    cfg: &CommitMessagesConfig,
    router: &dyn Router,
    req: CommitMessageRequest,
    now_ms: u64,
) -> Result<CommitMessageResponse, Error> {
    if req.changes.trim().is_empty() {
        return Err(fail(
            CODE_EMPTY_CHANGES,
            "changes is empty: pass the diff text of the files to commit",
        ));
    }
    // A model set for commit messages is the person's choice: no other writes.
    if cfg.model_id().is_none()
        && let Some(written) = commit_draft::write(cfg, router, &req).await?
    {
        return Ok(written);
    }
    let model = resolve_model(cfg, req.fallback_model.as_deref())?;
    if let Some(level) = cfg.thinking.level()
        && cfg.thinking.shared().is_none()
        && split_model(&model).0.is_none()
    {
        return Err(fail(
            CODE_LEVEL_NEEDS_PROVIDER,
            format!(
                "the thinking level {level} goes to the model's provider by name: set commit_messages.model to provider::{model}"
            ),
        ));
    }
    let mut text = user_text(
        req.recent_subjects.as_deref().unwrap_or_default(),
        &cap_changes(&req.changes),
    );
    if let Some(previous) = req.previous() {
        text.push_str(&previous_text(previous, req.change));
    }
    let payload = build_payload(
        &model,
        &cfg.thinking,
        &system_prompt(&cfg.instructions),
        &text,
        now_ms,
    );

    let answer = router.complete(payload).await.map_err(|e| {
        let detail = match &e {
            Error::Remote { message, .. } => message.clone(),
            other => other.to_string(),
        };
        fail(
            CODE_ROUTER_FAILED,
            format!("router::complete failed for model {model}: {detail}"),
        )
    })?;
    if let Some(detail) = router_error_message(&answer) {
        return Err(fail(
            CODE_ROUTER_FAILED,
            format!("router::complete failed for model {model}: {detail}"),
        ));
    }

    let message = clean_message(&extract_text(&answer));
    if message.is_empty() {
        return Err(fail(
            CODE_EMPTY_MESSAGE,
            format!(
                "model {model} returned no commit message text; try again or pick another model"
            ),
        ));
    }
    Ok(CommitMessageResponse { message, model })
}

#[cfg(test)]
#[path = "scm_tests.rs"]
mod tests;

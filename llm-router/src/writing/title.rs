//! `router::title`: a title for any text.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::writing::ask::{self, Ask};
use crate::writing::config::WritingConfig;
use crate::writing::error::WritingError;
use crate::writing::kinds::{CHAT, TITLE, is_kind};
use crate::writing::router::Router;
use crate::writing::title_prompt::{self, MAX_TITLE_CHARS};
use crate::writing::usage::Usage;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TitleRequest {
    /// What the text is, as one short lowercase word, such as `capture`,
    /// `note` or `email`. `chat` is the first message of a chat with an agent.
    #[schemars(regex(pattern = r"^[a-z][a-z0-9-]{0,39}$"))]
    pub kind: String,
    /// The text to name. A long one is shortened, never refused.
    #[schemars(length(min = 1))]
    pub text: String,
    /// Where the text belongs, from general to specific, such as
    /// `["project:prj_1", "repo:owner/name"]`. The person can have settings
    /// for each.
    pub scope: Option<Vec<String>>,
    /// The title a conversation has now. `text` is then that conversation, in
    /// USER and ASSISTANT sections, best at most 8,000 characters: of a longer
    /// one, only the end is read. The answer is the same title when it still
    /// fits.
    pub previous_title: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct TitleResponse {
    /// One line of at most 60 characters, never empty.
    pub title: String,
    /// The model that wrote it, as `provider::model`.
    pub model: String,
    /// Left out when the router reported nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// Read a call, so that a missing field is `router/invalid_request` as well.
pub fn parse(payload: Value) -> Result<TitleRequest, WritingError> {
    // Not serde's message: it quotes the value, which can be the text.
    let request: TitleRequest = serde_json::from_value(payload).map_err(|_| {
        WritingError::InvalidRequest(
            "expected { kind, text, scope?, previous_title? }: strings, with scope a list of strings"
                .into(),
        )
    })?;
    check(&request.kind, &request.text)?;
    Ok(request)
}

/// What every text needs.
pub fn check(kind: &str, text: &str) -> Result<(), WritingError> {
    if !is_kind(kind) {
        return Err(WritingError::InvalidRequest(
            "kind must be one short lowercase word, such as \"capture\"".into(),
        ));
    }
    if text.trim().is_empty() {
        return Err(WritingError::InvalidRequest("text is empty".into()));
    }
    Ok(())
}

pub async fn write(
    router: &impl Router,
    config: &WritingConfig,
    small_models: &[String],
    request: &TitleRequest,
    now_ms: i64,
) -> Result<TitleResponse, WritingError> {
    // Apart from `chat`, `request.kind` says what the text is, and what gets
    // written is a title: the settings for writing an email don't count.
    let kind = if request.kind == CHAT { CHAT } else { TITLE };
    let rules = config.rules(kind, request.scope.as_deref().unwrap_or_default());
    // Callers have room for 60 characters, so a setting can only make it less.
    let max_chars = rules
        .max_chars
        .map_or(MAX_TITLE_CHARS, |max| max.min(MAX_TITLE_CHARS));
    let previous = request
        .previous_title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty());
    let ask = Ask {
        purpose: "writing-title",
        system_prompt: title_prompt::title_prompt(&request.kind, &rules, max_chars, previous),
        message: match previous {
            Some(_) => title_prompt::conversation_message(&request.text),
            None => title_prompt::title_message(&request.text),
        },
    };
    let read = |answer: &str| title_prompt::read_title(answer, max_chars);
    let written = ask::write(router, &rules, small_models, &ask, read, now_ms).await?;
    Ok(TitleResponse {
        title: written.text,
        model: written.model,
        usage: written.usage,
    })
}

#[cfg(test)]
#[path = "title_tests.rs"]
mod tests;

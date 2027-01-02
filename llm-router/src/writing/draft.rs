//! `router::draft`: a text of any kind, in the person's style.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::writing::ask::{self, Ask};
use crate::writing::config::WritingConfig;
use crate::writing::draft_prompt::{DraftPrompt, MAX_PREVIOUS_CHARS, draft_message, read_draft};
use crate::writing::error::WritingError;
use crate::writing::kinds::{Refused, Registry};
use crate::writing::router::Router;
use crate::writing::title;
use crate::writing::usage::Usage;

/// Material read for a kind that names no limit: a large diff.
const MAX_INPUT_CHARS: usize = 60_000;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DraftRequest {
    /// What to write, as the id of a kind from `router::kinds`, such as
    /// `commit`. A kind nobody brings needs `instructions`.
    #[schemars(regex(pattern = r"^[a-z][a-z0-9-]{0,39}$"))]
    pub kind: String,
    /// The material: a diff, notes, a conversation. A long one is shortened,
    /// never refused.
    #[schemars(length(min = 1))]
    pub text: String,
    /// A text by somebody else that this one answers. It is kept apart from the
    /// material, which alone is the person speaking.
    pub answering: Option<String>,
    /// Where the text belongs, from general to specific, such as
    /// `["project:prj_1", "repo:owner/name"]`. The person can have settings
    /// for each.
    pub scope: Option<Vec<String>>,
    /// Extra rules for this one text.
    pub instructions: Option<String>,
    /// The draft to change. Without `change`, it is changed to follow
    /// `instructions`.
    pub previous: Option<String>,
    /// What to do with `previous`, which it needs. Only `style` works without:
    /// it then rewrites `text`, and refuses one that is too long to keep whole.
    pub change: Option<Change>,
}

// Plain comments on the variants keep the published schema a flat `enum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Shorter,
    // Another version of the same text.
    Again,
    // The same text in the person's own style.
    Style,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct DraftResponse {
    /// The draft, never empty. Nothing was sent or saved.
    pub text: String,
    /// The model that wrote it, as `provider::model`.
    pub model: String,
    /// Left out when the router reported nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// Read a call, so that a missing field is `router/invalid_request` as well.
pub fn parse(payload: Value) -> Result<DraftRequest, WritingError> {
    // Not serde's message: it quotes the value, which can be the text.
    let mut request: DraftRequest = serde_json::from_value(payload).map_err(|_| {
        WritingError::InvalidRequest(
            "expected { kind, text, answering?, scope?, instructions?, previous?, change? }: strings, \
             with scope a list of strings and change \"shorter\", \"again\" or \"style\""
                .into(),
        )
    })?;
    title::check(&request.kind, &request.text)?;
    request.previous = request.previous.filter(|draft| !draft.trim().is_empty());
    request.answering = request.answering.filter(|text| !text.trim().is_empty());
    if matches!(request.change, Some(Change::Shorter | Change::Again)) && request.previous.is_none()
    {
        return Err(WritingError::InvalidRequest(
            "shorter and again need previous, the draft to change".into(),
        ));
    }
    Ok(request)
}

pub async fn write(
    router: &impl Router,
    registry: &Registry,
    config: &WritingConfig,
    small_models: &[String],
    request: &DraftRequest,
    now_ms: i64,
) -> Result<DraftResponse, WritingError> {
    let mut rules = config.rules(&request.kind, request.scope.as_deref().unwrap_or_default());
    if request.change == Some(Change::Style) && !rules.has_style() {
        return Err(WritingError::InvalidRequest(
            "no style is set for this text: add one, an example or a word you never write to the \
             settings for titles and short texts"
                .into(),
        ));
    }
    let mut listed = registry.running(router, Some(&request.kind)).await;
    // An everyday kind of the router stands in only when nobody brings a
    // better one, and that isn't known while the engine is silent.
    let kind = listed
        .kinds
        .remove(&request.kind)
        .filter(|running| listed.complete || !running.is_everyday())
        .map(|running| running.kind);
    // The person must not take a draft without the kind's rules for one that
    // has them, so a caller says itself what an unknown kind is.
    let described = request
        .instructions
        .as_deref()
        .is_some_and(|instructions| !instructions.trim().is_empty());
    if kind.is_none() && !listed.complete {
        // It may run, with rules nobody would miss in the draft.
        return Err(WritingError::NoModel(
            "the engine didn't list the kinds of text".into(),
        ));
    }
    let broken = |row: &&Refused| row.id.as_deref() == Some(&*request.kind);
    if kind.is_none()
        && let Some(row) = listed.refused.iter().find(broken)
    {
        // Its rules are there, but can't be read. The caller's own
        // instructions don't stand in for them.
        return Err(WritingError::UnknownKind(format!(
            "the writing_kind \"{}\" of {} is invalid: {}",
            request.kind, row.function, row.problem
        )));
    }
    if kind.is_none() && !described {
        return Err(WritingError::UnknownKind(format!(
            "no running worker brings the kind \"{}\": start it, or send instructions that say \
             what to write",
            request.kind
        )));
    }
    let mut max_input_chars = MAX_INPUT_CHARS;
    if let Some(kind) = &kind {
        rules.max_chars = rules.max_chars.or(kind.max_chars).filter(|max| *max > 0);
        max_input_chars = kind
            .max_input_chars
            .filter(|max| *max > 0)
            .unwrap_or(max_input_chars);
    }
    let previous = request.previous.as_deref();
    let answering = request.answering.as_deref();
    if request.change == Some(Change::Style) {
        // Elsewhere a long text loses its middle. Here it is the text itself
        // that would go out without it.
        let (source, max) = match previous {
            Some(previous) => (previous, MAX_PREVIOUS_CHARS),
            None => (request.text.as_str(), max_input_chars),
        };
        if source.trim().chars().count() > max {
            return Err(WritingError::InvalidRequest(format!(
                "the text is too long to rewrite: send at most {max} characters at a time"
            )));
        }
    }
    let ask = Ask {
        system_prompt: DraftPrompt {
            label: kind
                .as_ref()
                .map_or(request.kind.as_str(), |kind| kind.label.as_str()),
            kind: kind.as_ref().map(|kind| kind.instructions.as_str()),
            kind_template: kind
                .as_ref()
                .and_then(|kind| kind.template.as_deref())
                .filter(|_| rules.template.is_none()),
            rules: &rules,
            once: request.instructions.as_deref(),
            is_answer: answering.is_some(),
            has_previous: previous.is_some(),
            change: request.change,
        }
        .system(),
        message: draft_message(&request.text, answering, previous, max_input_chars),
    };
    let read = |answer: &str| match (request.change, rules.max_chars) {
        // Cut to the limit, a rewrite would lose its end.
        (Some(Change::Style), Some(max)) => {
            read_draft(answer, None).filter(|text| text.chars().count() <= max)
        }
        (_, max) => read_draft(answer, max),
    };
    let written = ask::write(router, &rules, small_models, &ask, read, now_ms).await?;
    Ok(DraftResponse {
        text: written.answer,
        model: written.model,
        usage: written.usage,
    })
}

#[cfg(test)]
#[path = "draft_tests.rs"]
mod tests;

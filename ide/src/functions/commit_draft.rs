//! The commit message as a draft of `llm-router`, whose small model writes in
//! the person's style, and the call to it.
//!
//! The `ide` brings the kind of text, the router the model and the style. An
//! older router can't draft: then the caller asks a model itself (`scm.rs`).

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::scm::{
    CODE_EMPTY_MESSAGE, CODE_NO_MODEL, CODE_ROUTER_FAILED, CommitMessageRequest,
    CommitMessageResponse, MAX_CHANGES_CHARS, MESSAGE_RULES, Router, clean_message, fail,
    user_text,
};
use crate::config::CommitMessagesConfig;

pub const DRAFT_FN_ID: &str = "router::draft";
/// The router ends a draft by itself within 105 seconds.
pub const DRAFT_TIMEOUT_MS: u64 = 120_000;
const KIND: &str = "commit";

/// The metadata of `shell::scm::commit-message`. The router finds the kind in
/// the engine's list of functions, so nothing has to be registered with it.
pub fn metadata() -> Value {
    json!({
        "internal": true,
        "writing_kind": {
            "id": KIND,
            "label": "Commit message",
            "instructions": MESSAGE_RULES,
            "max_input_chars": MAX_CHANGES_CHARS,
        },
    })
}

pub(super) struct Draft {
    pub text: String,
    pub model: String,
}

pub(super) enum Failed {
    /// No `router::draft`: no router runs, or an older one.
    NoWriter,
    With(Error),
}

/// Asks the router for a draft.
pub(super) async fn draft(router: &dyn Router, payload: Value) -> Result<Draft, Failed> {
    match router.draft(payload).await {
        Ok(answer) => Ok(Draft {
            text: answer["text"].as_str().unwrap_or_default().to_string(),
            model: answer["model"].as_str().unwrap_or_default().to_string(),
        }),
        Err(Error::Remote { code, .. }) if code == "function_not_found" => Err(Failed::NoWriter),
        Err(error) => Err(Failed::With(explain(&error))),
    }
}

/// `None` when there is no `router::draft`.
pub async fn write(
    cfg: &CommitMessagesConfig,
    router: &dyn Router,
    req: &CommitMessageRequest,
) -> Result<Option<CommitMessageResponse>, Error> {
    let written = match draft(router, payload(cfg, req)).await {
        Ok(written) => written,
        Err(Failed::NoWriter) => return Ok(None),
        Err(Failed::With(error)) => return Err(error),
    };
    let message = clean_message(&written.text);
    if message.is_empty() {
        return Err(no_text());
    }
    Ok(Some(CommitMessageResponse {
        message,
        model: written.model,
    }))
}

/// The subjects go with the material, because they are the repository's words
/// and not the person's. The change isn't cut here: the router keeps the
/// start and the end of a long one.
fn payload(cfg: &CommitMessagesConfig, req: &CommitMessageRequest) -> Value {
    let subjects = req.recent_subjects.as_deref().unwrap_or_default();
    let mut payload = json!({ "kind": KIND, "text": user_text(subjects, &req.changes) });
    if let Some(scope) = req.scope.as_ref().filter(|scope| !scope.is_empty()) {
        payload["scope"] = json!(scope);
    }
    let instructions = cfg.instructions.trim();
    if !instructions.is_empty() {
        payload["instructions"] = json!(instructions);
    }
    if let Some(previous) = req.previous() {
        payload["previous"] = json!(previous);
        if let Some(change) = req.change {
            payload["change"] = json!(change);
        }
    }
    payload
}

/// Never the message of an error: one from the way there may quote the diff.
fn explain(error: &Error) -> Error {
    let why = match error {
        Error::Remote { code, .. } => match code.as_str() {
            "router/no_model" => {
                return fail(
                    CODE_NO_MODEL,
                    "nothing can write this right now: sign in to a provider, check \
                     `writing` and `small_models` in llm-router's configuration entry, or try \
                     again later",
                );
            }
            "router/bad_answer" => return no_text(),
            code => code,
        },
        Error::Timeout => "it took too long",
        _ => "the call failed",
    };
    fail(
        CODE_ROUTER_FAILED,
        format!("llm-router couldn't write the text ({why}); try again"),
    )
}

pub(super) fn no_text() -> Error {
    fail(
        CODE_EMPTY_MESSAGE,
        "the model gave no usable text; try again, or write it yourself",
    )
}

#[cfg(test)]
#[path = "commit_draft_tests.rs"]
mod tests;

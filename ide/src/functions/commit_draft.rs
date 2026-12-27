//! The commit message as a draft of the shared `writing` worker, whose one
//! small model writes in the person's style.
//!
//! The `ide` brings the kind of text, `writing` the model and the style. It
//! may be missing: then the caller asks a model itself (`scm.rs`).

use iii_sdk::errors::Error;
use serde_json::{Value, json};

use super::scm::{
    CODE_EMPTY_MESSAGE, CODE_NO_MODEL, CODE_ROUTER_FAILED, CommitMessageRequest,
    CommitMessageResponse, MAX_CHANGES_CHARS, MESSAGE_RULES, Router, clean_message, fail,
    user_text,
};
use crate::config::CommitMessagesConfig;

pub const DRAFT_FN_ID: &str = "writing::draft";
/// `writing` ends by itself within 105 seconds.
pub const DRAFT_TIMEOUT_MS: u64 = 120_000;
const KIND: &str = "commit";

/// The metadata of `shell::scm::commit-message`. `writing` finds the kind in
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

/// `None` when no `writing` worker runs.
pub async fn write(
    cfg: &CommitMessagesConfig,
    router: &dyn Router,
    req: &CommitMessageRequest,
) -> Result<Option<CommitMessageResponse>, Error> {
    let answer = match router.draft(payload(cfg, req)).await {
        Ok(answer) => answer,
        Err(Error::Remote { code, .. }) if code == "function_not_found" => return Ok(None),
        Err(error) => return Err(explain(&error)),
    };
    let message = clean_message(answer["text"].as_str().unwrap_or_default());
    if message.is_empty() {
        return Err(no_text());
    }
    Ok(Some(CommitMessageResponse {
        message,
        model: answer["model"].as_str().unwrap_or_default().to_string(),
    }))
}

/// The subjects go with the material, because they are the repository's words
/// and not the person's. The change isn't cut here: `writing` keeps the start
/// and the end of a long one.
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
            "writing/no_model" => {
                return fail(
                    CODE_NO_MODEL,
                    "nothing can write a commit message right now: sign in to a provider, set \
                     commit_messages.model in the IDE settings, or try again later",
                );
            }
            "writing/bad_answer" => return no_text(),
            code => code,
        },
        Error::Timeout => "it took too long",
        _ => "the call failed",
    };
    fail(
        CODE_ROUTER_FAILED,
        format!("the writing worker couldn't write the message ({why}); try again"),
    )
}

fn no_text() -> Error {
    fail(
        CODE_EMPTY_MESSAGE,
        "the model gave no usable commit message; try again, or write it yourself",
    )
}

#[cfg(test)]
#[path = "commit_draft_tests.rs"]
mod tests;

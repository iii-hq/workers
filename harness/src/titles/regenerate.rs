//! `harness::regenerate-title`: a new title for a conversation, on request.
//!
//! It reads the whole conversation, not only its first message, and keeps the
//! title when that still fits. A person's rename meanwhile wins.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{NoTitle, conversation, forget, mark, request, store, write};
use crate::clients::session::{SessionClient, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;

pub const ID: &str = "harness::regenerate-title";
pub const DESC: &str = "Internal: write a conversation's title again, from the whole \
conversation, with the small writing model. Replaces any title, a typed one too, unless someone \
renames the conversation meanwhile. Can take up to 100 seconds.";

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RegenerateTitleRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Renamed,
    /// The title still fits.
    Unchanged,
    /// Someone renamed the conversation meanwhile; that name stays.
    Superseded,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RegenerateTitleResponse {
    pub status: Status,
}

pub async fn handle(
    deps: &Deps,
    req: RegenerateTitleRequest,
) -> Result<RegenerateTitleResponse, HarnessError> {
    let id = req.session_id.as_str();
    let refused = |code: &str, message: &str| {
        HarnessError::rejected(code, message, json!({ "session_id": id }))
    };
    // The person sees the sentence, the log says why.
    let broken = |error: HarnessError| {
        tracing::warn!(session_id = id, %error, "could not regenerate the title");
        refused(
            "unavailable",
            "The chat could not be read or saved. Try again.",
        )
    };
    let session = deps.session().await;
    let summary = session.summary(id).await.map_err(broken)?;
    let summary = summary.ok_or_else(|| refused("not_found", "This chat no longer exists."))?;
    if deps.titling.contains(id) {
        return Err(refused(
            "title_running",
            "A title is already being written.",
        ));
    }
    let running = deps.titling.enter(id);
    let entries = session.messages_without_images(id).await.map_err(broken)?;
    let Some(text) = conversation::text_of(&entries) else {
        return Err(refused(
            "no_messages",
            "This chat has no messages to name yet.",
        ));
    };

    mark(&session, id).await;
    let mut payload = request(&summary, &text);
    // An untitled conversation gets its first title, by the same rules.
    payload["previous_title"] = json!(summary.title);
    let status = match write(deps, id, payload).await {
        Ok(title) => replace(&session, &summary, &title).await.map_err(broken),
        Err(why) => {
            tracing::warn!(session_id = id, error = %why.message, "could not regenerate the title");
            Err(refused("no_title", said(&why)))
        }
    };
    // A stored title took the mark with it.
    if !matches!(status, Ok(Status::Renamed | Status::Unchanged)) {
        forget(&session, id).await;
    }
    drop(running);
    super::schedule_branch(deps, id);
    status.map(|status| RegenerateTitleResponse { status })
}

/// Store `title` unless somebody renamed the conversation meanwhile. The title
/// is read again for a session-manager that ignores `expected_title`. One that
/// stays is stored too: it is no provisional one any more.
async fn replace(
    session: &SessionClient,
    before: &SessionSummary,
    title: &str,
) -> Result<Status, HarnessError> {
    let id = before.session_id.as_str();
    let now = session.summary(id).await?;
    let same = now.is_some_and(|now| now.title == before.title);
    if !same || !store(session, id, title, &before.title).await? {
        return Ok(Status::Superseded);
    }
    Ok(if title == before.title {
        Status::Unchanged
    } else {
        Status::Renamed
    })
}

/// Why there is no title, for the person who asked.
fn said(why: &NoTitle) -> &'static str {
    match why.code.as_str() {
        "router/bad_answer" => "The small model gave no usable title. Try again.",
        "function_not_found" => "Titles need a running llm-router that is up to date.",
        _ => "No model can write a title right now. Try again later.",
    }
}

//! `harness::go-back`: a chat goes on from before one of the person's messages,
//! or from where it was before that. Nothing is deleted: session-manager keeps
//! both ways, and an entry on each leads to the other (`session::go-back`).
//!
//! The agent must not remember what was left. iii's own loop reads the way the
//! chat is on; another harness's worker ends its agent session, and the next
//! message starts one that gets the messages of this way as text. What a person
//! picked for the agent stays. Files stay as they are.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::LoadedEntry;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::fresh::{self, LettingGo};
use crate::functions::harnesses::{Route, resolve_route};
use crate::functions::send::{is_read_only, last_turn};
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

pub const ID: &str = "harness::go-back";
pub const DESC: &str = "Internal control-plane: go on from before one of the person's messages, { session_id, before_entry_id }, or bring back what that left, { session_id, marker_id } -> { entry_id, messages }. Nothing is deleted; entry_id is the went_back entry that leads to the other way. Between turns only; queued messages are held, and the agent no longer knows what was left. Refused as go_back_refused with a reason: turn_running, open_card, compacting, not_here, not_found, not_theirs, agent_busy or release_failed.";

pub const POINTS_ID: &str = "harness::go-back::points";
pub const POINTS_DESC: &str = "Internal control-plane: which of up to 500 entries on this chat's way are the person's messages? { session_id, entry_ids } -> { entry_ids }. Reads only.";

const GO_BACK_FN: &str = "session::go-back";

/// The entry that stands where a way was left (session-manager's).
pub(crate) const WENT_BACK: &str = "went_back";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GoBackRequest {
    pub session_id: String,
    /// Go on from before this message of the person, which the chat shows.
    /// Exactly one of `before_entry_id` / `marker_id`.
    pub before_entry_id: Option<String>,
    /// Bring back what this `went_back` entry left.
    pub marker_id: Option<String>,
    /// The same key goes back once.
    pub idempotency_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GoBackResponse {
    /// The `went_back` entry the chat ends with now. As `marker_id` it undoes this.
    pub entry_id: String,
    /// How many messages the way that was left has from there on.
    pub messages: u64,
}

fn refused(session_id: &str, reason: &str, message: impl Into<String>) -> HarnessError {
    HarnessError::rejected(
        "go_back_refused",
        message.into(),
        json!({ "reason": reason, "session_id": session_id }),
    )
}

/// Whether a way was left on `path` at `at_ms` or later: a turn from before that is
/// not run again.
pub(crate) fn left_since(path: &[LoadedEntry], at_ms: i64) -> bool {
    path.iter()
        .filter_map(|entry| entry.custom.as_ref())
        .filter(|custom| custom.custom_type == WENT_BACK)
        .filter_map(|custom| custom.data["timestamp"].as_i64())
        .any(|left| left >= at_ms)
}

/// As in handoff, the person's prompts (including imports) have no origin.
/// Commands and transcript-only notices are custom rows. Some histories put
/// tool results under the user role. Child chats are excluded by may_go_back.
fn is_theirs(entry: &LoadedEntry) -> bool {
    let Some(AgentMessage::User(user)) = &entry.message else {
        return false;
    };
    entry.custom.is_none()
        && entry.origin.is_none()
        && !user.content.is_empty()
        && user.content.iter().all(|block| {
            matches!(
                block,
                ContentBlock::Text { .. } | ContentBlock::Image { .. } | ContentBlock::File { .. }
            )
        })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PointsRequest {
    pub session_id: String,
    #[schemars(length(max = 500))]
    pub entry_ids: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PointsResponse {
    pub entry_ids: Vec<String>,
}

pub async fn points(deps: &Deps, req: PointsRequest) -> Result<PointsResponse, HarnessError> {
    if req.entry_ids.len() > 500 {
        return Err(HarnessError::InvalidRequest("at most 500 entry_ids".into()));
    }
    let session = deps.session().await;
    let id = &req.session_id;
    let metadata = session.metadata_of(id).await?;
    if metadata
        .as_ref()
        .is_none_or(|meta| may_go_back(id, meta).is_err())
    {
        return Ok(PointsResponse { entry_ids: vec![] });
    }
    let entries = session.go_back_entries(id, &req.entry_ids).await?;
    let entry_ids = entries
        .into_iter()
        .filter(is_theirs)
        .map(|e| e.entry_id)
        .collect();
    Ok(PointsResponse { entry_ids })
}

fn may_go_back(session_id: &str, metadata: &Map<String, Value>) -> Result<(), HarnessError> {
    let refuse = |message: &str| Err(refused(session_id, "not_here", message));
    if is_read_only(metadata) {
        return refuse("This chat is read-only, so it can't go back.");
    }
    let links = ["parent_session_id", crate::side_chat::SIDE_CHAT_OF];
    if links.iter().any(|link| metadata.contains_key(*link)) {
        return refuse("This chat belongs to another one, so it can't go back.");
    }
    Ok(())
}

pub async fn handle(deps: &Deps, req: GoBackRequest) -> Result<GoBackResponse, HarnessError> {
    let id = req.session_id.as_str();
    let at = match (&req.before_entry_id, &req.marker_id) {
        (Some(id), None) | (None, Some(id)) => id,
        _ => {
            return Err(HarnessError::InvalidRequest(
                "exactly one of `before_entry_id` / `marker_id`".into(),
            ));
        }
    };
    let refuse = |reason: &str, message: &str| Err(refused(id, reason, message));
    let marker = match &req.idempotency_key {
        Some(key) => format!("{}_back", crate::ids::idem_user_entry_id(key)),
        None => crate::ids::back_entry_id(),
    };

    // A running turn holds the lock for as long as its functions run.
    let (route, _) = resolve_route(deps, None, Some(id)).await?;
    let target = match &route {
        Route::Foreign(target) => Some(target),
        Route::Iii => None,
    };
    let working = "This chat is still working. Stop the turn first.";
    if last_turn(deps, id, target)
        .await?
        .is_some_and(|last| last.running)
    {
        return refuse("turn_running", working);
    }

    let _guard = deps.locks.guard(id).await;
    // As for a fresh session: a message on its way lands behind this, not in between.
    let _going = deps.clearing.enter(id);
    crate::functions::delete_session_tree::ensure_live(deps, id).await?;
    let session = deps.session().await;
    let metadata = session.metadata_of(id).await?;
    let metadata = metadata.ok_or_else(|| crate::side_chat::not_found(&format!("session {id}")))?;
    may_go_back(id, &metadata)?;
    let running = last_turn(deps, id, target)
        .await?
        .is_some_and(|last| last.running);
    if running || deps.arriving.contains(id) {
        return refuse("turn_running", working);
    }
    if deps.function_known_absent(GO_BACK_FN).await {
        // Said before the agent lets go of anything.
        let message =
            format!("session-manager has no {GO_BACK_FN}; update it to go back in a chat");
        return Err(HarnessError::Dependency(message));
    }
    // Held to the end: the summary of one that ran meanwhile would land on the new way.
    let Some(_compacting) = deps.compactions.begin(id, &marker) else {
        let message = "This chat is being compacted. Wait until that is done, then go back.";
        return refuse("compacting", message);
    };
    if session.entry(id, &marker).await?.is_none() {
        let entries = session
            .go_back_entries(id, std::slice::from_ref(at))
            .await?;
        let here = entries.iter().find(|e| e.entry_id == *at);
        let Some(entry) = here.filter(|e| {
            req.marker_id.is_none()
                || e.custom
                    .as_ref()
                    .is_some_and(|c| c.custom_type == WENT_BACK && c.data["leaf"].is_string())
        }) else {
            let message = "This chat has moved on. Look at it again, then go back.";
            return refuse("not_found", message);
        };
        if req.before_entry_id.is_some() && !is_theirs(entry) {
            return refuse(
                "not_theirs",
                "You can only go back to one of your own messages.",
            );
        }
        if crate::ask_store::open_count(deps, id).await? > 0 {
            let message = "This chat waits for your answer. Answer or dismiss it first.";
            return refuse("open_card", message);
        }
        match target {
            Some(target) if target.go_back => {
                let letting_go = LettingGo {
                    keeps_options: true,
                    then: "go back",
                    refused: &|reason, message| refused(id, reason, message),
                };
                fresh::let_go(deps, id, target, letting_go).await?;
            }
            Some(target) => {
                let message = format!("{} can't forget a part of a chat yet.", target.name);
                return refuse("not_here", &message);
            }
            None => fresh::forget_known(deps, id).await?,
        }
        crate::held_queue::leave_behind(deps, id).await?;
        let timeout = deps.cfg().await.session_timeout_ms;
        if let Err(error) = crate::context_snapshot::delete(&deps.iii, id, timeout).await {
            tracing::debug!(session_id = id, %error, "the context size from before is still shown");
        }
    }
    let answer = session
        .call_raw(
            GO_BACK_FN,
            json!({ "session_id": id, "before_entry_id": req.before_entry_id,
                    "marker_id": req.marker_id, "entry_id": marker }),
        )
        .await?;
    let answer: GoBackResponse = serde_json::from_value(answer)
        .map_err(|error| HarnessError::Dependency(format!("session::go-back: {error}")))?;
    crate::functions::metrics::forget_usage(id);
    let on = |labels: &str| {
        format!(
            "Still running from the part of this chat that was left: {labels}. What they report here may be about something that isn't in this conversation."
        )
    };
    if let Err(error) = fresh::tell_what_goes_on(deps, id, &marker, WENT_BACK, on).await {
        tracing::warn!(session_id = id, %error, "the agent was not told what still runs from before");
    }
    Ok(answer)
}

#[cfg(test)]
#[path = "go_back_tests.rs"]
mod tests;

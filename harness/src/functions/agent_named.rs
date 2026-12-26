//! `harness::agent-named`: another harness's agent names its own
//! conversation. Claude Code and Codex title their sessions; the worker that
//! runs the agent passes the title on, each time it changes.
//!
//! The name takes the place of a client's provisional title or of the last
//! name the agent gave here, never of one a person typed, the harness wrote
//! or an older client left unmarked. The write keeps the conversation's place
//! in the list (`touch: false`).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::{MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::text::one_line;
use crate::titles::MAX_TITLE_CHARS;

pub const ID: &str = "harness::agent-named";
pub const DESC: &str = "Internal: the owning harness worker passes on the name its agent \
gave a conversation. A name the person typed, or the harness wrote, stays; { title } says whether \
it was written.";

/// Metadata key: the last title written here. While it equals the
/// conversation's own, nobody changed it since, and the agent's next one may
/// replace it.
const AGENT_TITLE: &str = "agent_title";

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`, and an
// older provider worker still sends a `description`, which is ignored.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AgentNamedRequest {
    pub session_id: String,
    /// The agent's name for the conversation, cut to 60 characters.
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AgentNamedResponse {
    /// The title was written.
    pub title: bool,
}

pub async fn handle(
    deps: &Deps,
    req: AgentNamedRequest,
) -> Result<AgentNamedResponse, HarnessError> {
    let session = deps.session().await;
    let Some(stored) = session.stored(&req.session_id).await? else {
        return Ok(AgentNamedResponse::default());
    };
    let harness =
        super::harnesses::session_harness(stored.harness.as_deref(), Some(&stored.metadata));
    if harness == super::harnesses::III {
        return Err(HarnessError::rejected(
            "not_foreign_session",
            format!(
                "Session {} runs in the iii harness, which names it itself.",
                req.session_id
            ),
            json!({ "session_id": req.session_id }),
        ));
    }
    // Read last, right before the write: a rename in between is the same
    // one-call window `titles.rs` has.
    let Some(current) = session.summary(&req.session_id).await? else {
        return Ok(AgentNamedResponse::default());
    };
    let patch = patch(&req, &current);
    let written = AgentNamedResponse {
        title: patch.title.is_some(),
    };
    if !patch.set.is_empty() {
        session.patch_meta(&req.session_id, &patch).await?;
    }
    Ok(written)
}

/// What to write of `req` over the conversation as stored: nothing for a
/// sub-agent's or a side chat's.
fn patch(req: &AgentNamedRequest, current: &SessionSummary) -> MetaPatch {
    let mut patch = MetaPatch::default().quiet();
    if current.meta_str("parent_session_id").is_some()
        || current.meta_str(crate::side_chat::SIDE_CHAT_OF).is_some()
    {
        return patch;
    }
    let empty = Map::new();
    let metadata = current.metadata.as_ref().unwrap_or(&empty);
    let title = req
        .title
        .as_deref()
        .map(|title| one_line(title, MAX_TITLE_CHARS))
        .filter(|title| !title.is_empty());
    let Some(title) = title else {
        return patch;
    };
    if metadata.get("title_manual").and_then(Value::as_bool) == Some(true) {
        return patch;
    }
    let provisional =
        metadata.get("title_by").and_then(Value::as_str) == Some(crate::titles::CLIENT);
    // Empty, or still what the agent wrote here last.
    let free = current.title.trim().is_empty()
        || metadata.get(AGENT_TITLE).and_then(Value::as_str) == Some(current.title.as_str());
    let same = title == current.title;
    // The same words over a provisional title: the agent chose them, so they
    // are its own now, and a client's heading does not replace them.
    if !(provisional || free && !same) {
        return patch;
    }
    // Without `touch` on an older session-manager (`patch_meta`'s fallback)
    // the write moves the conversation up the list, as every quiet one does.
    patch.set.insert("title_by".into(), json!("agent"));
    patch.set.insert(AGENT_TITLE.into(), json!(title));
    patch.title = (!same).then_some(title);
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(title: &str, metadata: Value) -> SessionSummary {
        SessionSummary {
            session_id: "s1".into(),
            title: title.into(),
            metadata: metadata.as_object().cloned(),
            ..SessionSummary::default()
        }
    }

    fn req(title: &str) -> AgentNamedRequest {
        AgentNamedRequest {
            session_id: "s1".into(),
            title: Some(title.into()),
        }
    }

    fn title_over(title: &str, metadata: Value) -> Option<String> {
        patch(&req("Retry delays"), &stored(title, metadata)).title
    }

    #[test]
    fn a_name_replaces_only_a_provisional_one_or_the_agents_last() {
        let named = Some("Retry delays".to_string());
        assert_eq!(title_over("", json!({})), named);
        assert_eq!(
            title_over("Read src…", json!({"title_by": "client"})),
            named
        );
        assert_eq!(
            title_over("Old", json!({"title_by": "agent", "agent_title": "Old"})),
            named
        );
        for (title, metadata) in [
            ("Mine", json!({"title_by": "client", "title_manual": true})),
            // Renamed after the agent named it, by a client that marks nothing.
            ("Mine", json!({"title_by": "agent", "agent_title": "Old"})),
            ("Theirs", json!({"title_by": "harness"})),
            ("An older client's", json!({})),
            ("Retry delays", json!({"title_by": "client"})),
            ("", json!({"parent_session_id": "s0"})),
            ("", json!({"side_chat_of": "s0"})),
        ] {
            assert_eq!(
                title_over(title, metadata.clone()),
                None,
                "{title} {metadata}"
            );
        }
    }

    #[test]
    fn a_write_is_marked_and_keeps_the_place_in_the_list() {
        let patch = patch(
            &req("  Retry\ndelays "),
            &stored("Read…", json!({"title_by": "client"})),
        );
        assert_eq!(patch.title.as_deref(), Some("Retry delays"));
        assert!(!patch.touch);
        assert_eq!(
            Value::Object(patch.set),
            json!({"title_by": "agent", "agent_title": "Retry delays"})
        );
    }

    // Prevents: a client's own heading over a name the agent chose that
    // equals the provisional one.
    #[test]
    fn the_same_name_becomes_the_agents_own() {
        let named = |metadata: Value| {
            let patch = patch(&req("Retry delays"), &stored("Retry delays", metadata));
            assert_eq!(patch.title, None);
            Value::Object(patch.set)
        };
        assert_eq!(
            named(json!({"title_by": "client"})),
            json!({"title_by": "agent", "agent_title": "Retry delays"})
        );
        for metadata in [
            json!({"title_by": "client", "title_manual": true}),
            json!({"title_by": "agent", "agent_title": "Retry delays"}),
            json!({}),
        ] {
            assert_eq!(named(metadata), json!({}));
        }
    }

    // Prevents: a refused name, or a description written again, for an older
    // provider worker that still sends the agent's summary.
    #[test]
    fn a_description_is_accepted_and_ignored() {
        let named = |request: Value| {
            let request: AgentNamedRequest = serde_json::from_value(request).unwrap();
            patch(&request, &stored("", json!({})))
        };
        let both = named(json!({"session_id": "s1", "title": "Retry delays",
            "description": "Reading retry.ts", "_caller_worker_id": "w"}));
        assert_eq!(both.title.as_deref(), Some("Retry delays"));
        assert_eq!(both.description, None);
        assert_eq!(
            Value::Object(both.set),
            json!({"title_by": "agent", "agent_title": "Retry delays"})
        );
        let alone = named(json!({"session_id": "s1", "description": "Reading retry.ts"}));
        assert_eq!((alone.title, alone.description), (None, None));
        assert!(alone.set.is_empty());
    }
}

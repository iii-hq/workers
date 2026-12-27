//! `harness::agent-named`: another harness's agent names its own
//! conversation. Claude Code and Codex title their sessions, and Claude Code
//! keeps a one-line summary of the work; the worker that runs the agent
//! passes both on, each time they change.
//!
//! The name takes the place of a client's provisional title or of the last
//! name the agent gave here, never of one a person typed, the harness wrote
//! or an older client left unmarked. The description follows the same rule
//! and `descriptions.agent_writes`. The write keeps the conversation's place
//! in the list (`touch: false`) and leaves `description_history` alone: an
//! agent's summary changes many times in one turn.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::clients::session::{MetaPatch, SessionSummary};
use crate::deps::Deps;
use crate::description::{MAX_DESCRIPTION_CHARS, MAX_TITLE_CHARS, one_line};
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

pub const ID: &str = "harness::agent-named";
pub const DESC: &str = "Internal: the owning harness worker passes on the name and the one-line \
summary its agent gave a conversation. A name the person typed, or the harness wrote, stays; \
{ title, description } say what was written.";

/// Metadata keys: the last title and description written here. While one
/// equals the conversation's own, nobody changed it since, and the agent's
/// next one may replace it.
pub(crate) const AGENT_TITLE: &str = "agent_title";
pub(crate) const AGENT_DESCRIPTION: &str = "agent_description";

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct AgentNamedRequest {
    pub session_id: String,
    /// The agent's name for the conversation, cut to 60 characters.
    #[serde(default)]
    pub title: Option<String>,
    /// What the agent says it is doing, cut to 140 characters.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AgentNamedResponse {
    /// The title was written.
    pub title: bool,
    /// The description was written.
    pub description: bool,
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
    let agent_writes = deps.cfg().await.descriptions.agent_writes;
    let patch = patch(&req, &current, agent_writes, AgentMessage::now_ms());
    let written = AgentNamedResponse {
        title: patch.title.is_some(),
        description: patch.description.is_some(),
    };
    if !patch.set.is_empty() {
        session.patch_meta(&req.session_id, &patch).await?;
    }
    Ok(written)
}

/// What to write of `req` over the conversation as stored: nothing for a
/// sub-agent's or a side chat's.
fn patch(
    req: &AgentNamedRequest,
    current: &SessionSummary,
    agent_writes: bool,
    now_ms: i64,
) -> MetaPatch {
    let mut patch = MetaPatch::default().quiet();
    if current.meta_str("parent_session_id").is_some()
        || current.meta_str(crate::side_chat::SIDE_CHAT_OF).is_some()
    {
        return patch;
    }
    let empty = Map::new();
    let metadata = current.metadata.as_ref().unwrap_or(&empty);
    let given = |raw: &Option<String>, max: usize, now: &str| {
        raw.as_deref()
            .map(|raw| one_line(raw, max))
            .filter(|line| !line.is_empty() && line != now)
    };
    // Empty, or still what the agent wrote here last.
    let free = |now: &str, last: &str, manual: &str| {
        metadata.get(manual).and_then(Value::as_bool) != Some(true)
            && (now.trim().is_empty() || metadata.get(last).and_then(Value::as_str) == Some(now))
    };
    // Without `touch` on an older session-manager (`patch_meta`'s fallback)
    // the write moves the conversation up the list, as every quiet one does.
    let provisional = metadata.get("title_manual").and_then(Value::as_bool) != Some(true)
        && metadata.get("title_by").and_then(Value::as_str) == Some(crate::titles::CLIENT);
    // A copied agent session can still have the name of the one it was copied from.
    let named = given(&req.title, MAX_TITLE_CHARS, &current.title)
        .filter(|title| !crate::fork::is_the_originals(&current.title, title));
    if (provisional || free(&current.title, AGENT_TITLE, "title_manual"))
        && let Some(title) = named
    {
        patch.set.insert("title_by".into(), json!("agent"));
        patch.set.insert(AGENT_TITLE.into(), json!(title));
        patch.title = Some(title);
    } else if provisional
        && !current.title.is_empty()
        && (req.title.as_deref())
            .is_some_and(|title| one_line(title, MAX_TITLE_CHARS) == current.title)
    {
        // The agent chose the words already there: they are its own now, so a
        // client's heading does not replace them.
        patch.set.insert("title_by".into(), json!("agent"));
        patch.set.insert(AGENT_TITLE.into(), json!(current.title));
    }
    if agent_writes
        && free(
            &current.description,
            AGENT_DESCRIPTION,
            "description_manual",
        )
        && let Some(description) = given(
            &req.description,
            MAX_DESCRIPTION_CHARS,
            &current.description,
        )
    {
        patch.set.insert("description_by".into(), json!("agent"));
        patch.set.insert("description_at_ms".into(), json!(now_ms));
        patch
            .set
            .insert(AGENT_DESCRIPTION.into(), json!(description));
        patch.description = Some(description);
    }
    patch
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(title: &str, description: &str, metadata: Value) -> SessionSummary {
        SessionSummary {
            session_id: "s1".into(),
            title: title.into(),
            description: description.into(),
            metadata: metadata.as_object().cloned(),
            ..SessionSummary::default()
        }
    }

    fn req(title: &str, description: &str) -> AgentNamedRequest {
        AgentNamedRequest {
            session_id: "s1".into(),
            title: Some(title.into()),
            description: Some(description.into()),
        }
    }

    fn title_over(title: &str, metadata: Value) -> Option<String> {
        patch(
            &req("Retry delays", ""),
            &stored(title, "", metadata),
            true,
            7,
        )
        .title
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
            // A fork, whose agent's copied session has the original's name.
            ("Retry delays (fork)", json!({"title_by": "client"})),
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
            &req("  Retry\ndelays ", "Reading  retry.ts"),
            &stored("Read…", "", json!({"title_by": "client"})),
            true,
            7,
        );
        assert_eq!(patch.title.as_deref(), Some("Retry delays"));
        assert_eq!(patch.description.as_deref(), Some("Reading retry.ts"));
        assert!(!patch.touch);
        assert_eq!(
            Value::Object(patch.set),
            json!({"title_by": "agent", "agent_title": "Retry delays", "description_by": "agent",
                "description_at_ms": 7, "agent_description": "Reading retry.ts"})
        );
    }

    // Prevents: a client's own heading over a name the agent chose that
    // equals the provisional one.
    #[test]
    fn the_same_name_becomes_the_agents_own() {
        let named = |metadata: Value| {
            let current = stored("Retry delays", "", metadata);
            let patch = patch(&req("Retry delays", ""), &current, true, 7);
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

    #[test]
    fn a_description_follows_the_same_rule_and_the_setting() {
        let over = |description: &str, metadata: Value, agent_writes: bool| {
            let current = stored("T", description, metadata);
            patch(&req("", "New"), &current, agent_writes, 7).description
        };
        let new = Some("New".to_string());
        assert_eq!(over("", json!({}), true), new);
        assert_eq!(over("Old", json!({"agent_description": "Old"}), true), new);
        assert_eq!(over("", json!({}), false), None);
        assert_eq!(
            over("Mine", json!({"agent_description": "Old"}), true),
            None
        );
        assert_eq!(over("", json!({"description_manual": true}), true), None);
    }
}

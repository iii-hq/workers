//! The Execution Context of a session (local control plane, ARCHITECTURE §2).
//!
//! A session is an activity of kind `agent.session`; its id is minted here
//! from the session id, so the turn can put it in the baggage before the
//! control plane knows the activity. What the session was created under (a
//! workflow node, a parent session) is stored once in the session's metadata
//! under [`METADATA_KEY`] and restored for every turn step, because a turn
//! runs long after the call that created the session ended.

use iii_activity::ExecutionContext;
use serde_json::{Map, Value};

/// Session metadata key holding the creator's [`ExecutionContext`] (JSON).
pub const METADATA_KEY: &str = "activity_context";
/// Kind of the activity a session is.
pub const KIND: &str = "agent.session";
/// Provider id: the prefix of `harness::activities::*`.
pub const PROVIDER: &str = "harness";

/// `"<namespace>:harness:agent.session:<session_id>"`.
pub fn session_activity_id(session_id: &str) -> String {
    iii_activity::activity_id(
        &crate::clients::engine::own_namespace(),
        PROVIDER,
        KIND,
        session_id,
    )
}

/// What a session's creator's context reduces to when stored: the ids that
/// name the creator (activity, root, project, workflow run and node). The
/// creator's session and turn are not kept: the session's own are its id and
/// its turns', and a parent session is already `parent_session_id`.
pub fn creation_context(current: &ExecutionContext) -> ExecutionContext {
    ExecutionContext {
        session_id: None,
        turn_id: None,
        ..current.clone()
    }
}

/// The context stored in `metadata`, empty when none is or it does not parse.
pub fn stored(metadata: &Map<String, Value>) -> ExecutionContext {
    metadata
        .get(METADATA_KEY)
        .cloned()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

/// The JSON a session stores for the context it is created under, `None`
/// when that context is empty (a person's own session is a root).
pub fn creation_value(current: &ExecutionContext) -> Option<Value> {
    let context = creation_context(current);
    (!context.is_empty())
        .then(|| serde_json::to_value(context).ok())
        .flatten()
}

/// `metadata` with the creation context of the current invocation added
/// under [`METADATA_KEY`], unless it already names one or there is none.
pub fn with_creation_context(metadata: Option<Value>, current: &ExecutionContext) -> Option<Value> {
    let Some(context) = creation_value(current) else {
        return metadata;
    };
    let mut object = metadata
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    object.entry(METADATA_KEY).or_insert(context);
    Some(Value::Object(object))
}

/// Where a session sits in the causality tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lineage {
    /// The activity that created the session; `None` for a root.
    pub parent_id: Option<String>,
    pub root_id: String,
}

/// The lineage of `session_id` from the context it was created under: its
/// parent is the creator's activity, its root the creator's root (else the
/// creator itself), and a session without a creator is its own root.
pub fn lineage(session_id: &str, creator: &ExecutionContext) -> Lineage {
    Lineage {
        parent_id: creator.activity_id.clone(),
        root_id: creator
            .root_activity_id
            .clone()
            .or_else(|| creator.activity_id.clone())
            .unwrap_or_else(|| session_activity_id(session_id)),
    }
}

/// The three baggage entries of a turn step: the session's activity, the
/// root of its tree, and its project (omitted when `none` or unset). Owned
/// pairs, for `run_with_baggage`.
pub fn turn_baggage(
    session_id: &str,
    metadata: &Map<String, Value>,
) -> Vec<(&'static str, String)> {
    let creator = stored(metadata);
    let mut entries = vec![
        (
            iii_activity::context::BAGGAGE_ACTIVITY_ID,
            session_activity_id(session_id),
        ),
        (
            iii_activity::context::BAGGAGE_ACTIVITY_ROOT,
            lineage(session_id, &creator).root_id,
        ),
    ];
    if let Some(project) = project_id(metadata) {
        entries.push((iii_activity::context::BAGGAGE_PROJECT_ID, project));
    }
    entries
}

/// The session's project id, none for `none` or a missing key.
pub fn project_id(metadata: &Map<String, Value>) -> Option<String> {
    metadata
        .get(crate::projects::METADATA_KEY)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && *id != "none")
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node() -> ExecutionContext {
        ExecutionContext {
            activity_id: Some("default:workflow:workflow.node:r_1:build".into()),
            root_activity_id: Some("default:harness:agent.session:s_0".into()),
            session_id: Some("s_0".into()),
            turn_id: Some("t_0".into()),
            workflow_run_id: Some("r_1".into()),
            workflow_node_id: Some("build".into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_session_created_in_a_call_stores_the_baggage_of_that_call() {
        let stored = iii_activity::with_context(&node(), async {
            with_creation_context(None, &ExecutionContext::current())
        })
        .await
        .unwrap();
        let context = stored[METADATA_KEY].clone();
        assert_eq!(
            context["activity_id"],
            "default:workflow:workflow.node:r_1:build"
        );
        assert_eq!(context["workflow_node_id"], "build");
        assert!(context.get("session_id").is_none());
        // Outside any call there is nothing to store.
        assert_eq!(
            with_creation_context(None, &ExecutionContext::current()),
            None
        );
    }

    #[tokio::test]
    async fn the_turn_step_restores_the_activity_for_its_calls() {
        let metadata =
            json!({ METADATA_KEY: { "activity_id": "default:harness:agent.session:s_0" } });
        let baggage = turn_baggage("s_1", metadata.as_object().unwrap());
        let pairs: Vec<(&str, &str)> = baggage.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let seen = iii_helpers::observability::run_with_baggage(&pairs, async {
            ExecutionContext::current()
        })
        .await;
        assert_eq!(
            seen.activity_id.as_deref(),
            Some("default:harness:agent.session:s_1")
        );
        assert_eq!(
            seen.root_activity_id.as_deref(),
            Some("default:harness:agent.session:s_0")
        );
    }

    #[test]
    fn the_activity_id_is_minted_from_the_session_id() {
        assert_eq!(
            session_activity_id("s_1"),
            "default:harness:agent.session:s_1"
        );
    }

    #[test]
    fn a_creation_context_keeps_the_creator_and_drops_its_session_and_turn() {
        let metadata = with_creation_context(Some(json!({ "depth": 1 })), &node()).unwrap();
        let stored = stored(metadata.as_object().unwrap());
        assert_eq!(stored.activity_id, node().activity_id);
        assert_eq!(stored.workflow_run_id.as_deref(), Some("r_1"));
        assert_eq!(stored.session_id, None);
        assert_eq!(stored.turn_id, None);
        assert_eq!(metadata["depth"], 1, "other keys stay");
    }

    #[test]
    fn nothing_is_stored_without_a_creator_or_over_a_stored_one() {
        assert_eq!(
            with_creation_context(None, &ExecutionContext::default()),
            None
        );
        let only_ids = ExecutionContext {
            session_id: Some("s".into()),
            turn_id: Some("t".into()),
            ..Default::default()
        };
        assert_eq!(creation_value(&only_ids), None);
        let first = json!({ METADATA_KEY: { "activity_id": "first" } });
        let kept = with_creation_context(Some(first.clone()), &node()).unwrap();
        assert_eq!(kept, first, "the context a session was created under stays");
    }

    #[test]
    fn a_session_made_inside_a_workflow_node_has_the_node_as_parent() {
        let lineage = lineage("s_1", &creation_context(&node()));
        assert_eq!(
            lineage.parent_id.as_deref(),
            Some("default:workflow:workflow.node:r_1:build")
        );
        assert_eq!(lineage.root_id, "default:harness:agent.session:s_0");
    }

    #[test]
    fn a_creator_without_a_root_is_the_root() {
        let creator = ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_0".into()),
            ..Default::default()
        };
        let lineage = lineage("s_1", &creator);
        assert_eq!(lineage.root_id, "default:harness:agent.session:s_0");
    }

    #[test]
    fn a_session_without_a_creator_is_its_own_root() {
        let lineage = lineage("s_1", &ExecutionContext::default());
        assert_eq!(lineage.parent_id, None);
        assert_eq!(lineage.root_id, "default:harness:agent.session:s_1");
    }

    #[test]
    fn turn_baggage_names_the_session_its_root_and_its_project() {
        let metadata = json!({
            "project_id": "prj_1",
            METADATA_KEY: { "activity_id": "default:harness:agent.session:s_0" },
        });
        let entries = turn_baggage("s_1", metadata.as_object().unwrap());
        assert_eq!(
            entries,
            vec![
                (
                    "iii.activity.id",
                    "default:harness:agent.session:s_1".to_string()
                ),
                (
                    "iii.activity.root",
                    "default:harness:agent.session:s_0".to_string()
                ),
                ("iii.project.id", "prj_1".to_string()),
            ]
        );
    }

    #[test]
    fn a_project_of_none_is_left_out_of_the_baggage() {
        let metadata = json!({ "project_id": "none" });
        let entries = turn_baggage("s_1", metadata.as_object().unwrap());
        assert!(entries.iter().all(|(key, _)| *key != "iii.project.id"));
        assert_eq!(entries[1].1, "default:harness:agent.session:s_1");
    }
}

//! Who is calling (ARCHITECTURE §5.2). The authority is built from what the
//! engine stamps and an agent cannot forge, never from the payload:
//!
//! * the baggage key `iii.session.id` (the call was born in an agent's chain:
//!   a harness tool, a workflow node, any worker those called), or
//! * the call metadata `__harness_session`, which the harness stamps on the
//!   calls it dispatches;
//! * anything else is the person (`local`): the Console, the CLI, their code.
//!
//! `cloud` exists only on `remote::execute`, and only after the caller check
//! of §5.3 (phase 7), so it is never produced here.

use iii_activity::{Actor, Authority, ExecutionContext, Origin, Via};
use serde_json::Value;

use crate::store::Store;
use crate::store::rows;

/// The metadata key the harness stamps on the calls made for a session.
pub const SESSION_STAMP: &str = "__harness_session";

/// What a reader may see: an agent sees its own project plus infrastructure.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope {
    pub project_id: Option<String>,
}

impl Scope {
    pub fn allows(&self, project_id: Option<&str>, kind: &str) -> bool {
        crate::graph::INFRASTRUCTURE_KINDS.contains(&kind)
            || (self.project_id.is_some() && self.project_id.as_deref() == project_id)
    }
}

/// The authority from the parts of an invocation (pure, for tests).
pub fn build(session: Option<String>, activity: Option<String>, via: Via) -> Authority {
    match session {
        Some(session_id) => Authority {
            origin: Origin::Agent,
            actor: Actor {
                kind: "agent".into(),
                id: None,
                session_id: Some(session_id),
                activity_id: activity,
                person: None,
                machine_grant: None,
            },
            via: Some(via),
        },
        None => Authority {
            origin: Origin::Local,
            actor: Actor::user(),
            via: Some(via),
        },
    }
}

/// The authority of the invocation the handler is running for.
pub fn current() -> Authority {
    let invocation = iii_sdk::current_invocation();
    let context = ExecutionContext::current();
    let stamped = invocation
        .as_ref()
        .and_then(|i| i.metadata.as_ref())
        .and_then(|m| m.get(SESSION_STAMP))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let caller = invocation.and_then(|i| i.caller);
    let via = Via {
        worker_name: caller.as_ref().and_then(|c| c.worker_name.clone()),
        worker_id: caller.as_ref().and_then(|c| c.worker_id.clone()),
        function_id: None,
    };
    build(context.session_id.or(stamped), context.activity_id, via)
}

/// The agent's session activity and project, from the store. The session id
/// alone is what the caller proved; the rest is looked up.
pub fn resolve_agent(store: &Store, authority: &mut Authority) -> Option<String> {
    let session_id = authority.actor.session_id.clone()?;
    let found = store
        .with_conn(|conn| {
            conn.query_row(
                "SELECT id, project_id FROM activities WHERE kind = 'agent.session' AND session_id = ?1
                 ORDER BY (observed_state IN ('stopped','completed','failed')), updated_at DESC LIMIT 1",
                [&session_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
        })
        .ok()
        .flatten();
    match found {
        Some((activity_id, project)) => {
            authority.actor.activity_id = Some(activity_id);
            project
        }
        None => None,
    }
}

/// What the caller may read: nothing is hidden from the person.
pub fn scope(store: &Store, authority: &mut Authority) -> Option<Scope> {
    match authority.origin {
        Origin::Agent => {
            let from_store = resolve_agent(store, authority);
            let project = from_store.or_else(|| ExecutionContext::current().project_id);
            Some(Scope {
                project_id: project,
            })
        }
        Origin::Cloud | Origin::Local | Origin::Channel => None,
    }
}

/// Whether `id` is the agent's session or below it (the agent's own tree).
pub fn in_agent_tree(store: &Store, session_activity_id: &str, id: &str) -> bool {
    if id == session_activity_id {
        return true;
    }
    store
        .with_conn(|conn| {
            let mut current = rows::parent_info(conn, id).and_then(|p| p.parent_id);
            for _ in 0..32 {
                match current {
                    Some(parent) if parent == session_activity_id => return Ok(true),
                    Some(parent) => {
                        current = rows::parent_info(conn, &parent).and_then(|p| p.parent_id)
                    }
                    None => break,
                }
            }
            Ok(false)
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_in_the_baggage_or_the_stamp_makes_an_agent_and_nothing_else_does() {
        let agent = build(Some("s1".into()), Some("act".into()), Via::default());
        assert_eq!(agent.origin, Origin::Agent);
        assert_eq!(agent.actor.session_id.as_deref(), Some("s1"));
        let person = build(None, None, Via::default());
        assert_eq!(person.origin, Origin::Local);
        assert_eq!(person.actor, Actor::user());
    }

    #[test]
    fn an_agent_reads_its_project_and_infrastructure_only() {
        let scope = Scope {
            project_id: Some("prj_1".into()),
        };
        assert!(scope.allows(Some("prj_1"), "shell.job"));
        assert!(!scope.allows(Some("prj_2"), "shell.job"));
        assert!(!scope.allows(None, "shell.job"));
        assert!(scope.allows(None, "worker.instance"));
        let none = Scope::default();
        assert!(
            !none.allows(None, "shell.job"),
            "no project: not even the unassigned"
        );
        assert!(none.allows(Some("prj_9"), "process.listener"));
    }

    #[test]
    fn the_agent_tree_is_the_session_and_what_descends_from_it() {
        let store = Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (id, parent) in [("s", None), ("run", Some("s")), ("job", Some("run")), ("other", None)] {
                    c.execute(
                        "INSERT INTO activities (id, kind, parent_id, observed_state) VALUES (?1, 'x', ?2, 'running')",
                        rusqlite::params![id, parent],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        assert!(in_agent_tree(&store, "s", "s"));
        assert!(in_agent_tree(&store, "s", "job"));
        assert!(!in_agent_tree(&store, "s", "other"));
    }
}

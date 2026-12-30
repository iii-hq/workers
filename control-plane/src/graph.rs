//! What the control plane derives from a record and the parent chain
//! (ARCHITECTURE §1.2 ownership, §1.3 relations, §1.5 priority). Pure
//! functions over a lookup, so the rules are testable without a database.

use std::collections::HashSet;

use iii_activity::ActivityRecord;

/// What the walk up the parent chain needs to know about an ancestor.
#[derive(Debug, Clone)]
pub struct ParentInfo {
    pub kind: String,
    pub parent_id: Option<String>,
    pub root_id: Option<String>,
    pub project_id: Option<String>,
}

pub const AGENT_SESSION: &str = "agent.session";
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    /// `(owner_type, owner_id)`.
    pub owner: (String, String),
    pub priority: String,
    pub root_id: String,
    pub project_id: Option<String>,
}

/// Owner, priority and root of `record`. `lookup` finds a stored activity by id.
///
/// * An activity created inside an agent session belongs to the nearest
///   `agent.session` above it (the session itself is not its own owner).
/// * No agent above: workers own their schedules and instances, internal
///   providers are `system`, everything else is the person (`user`, `local`).
pub fn derive(record: &ActivityRecord, lookup: &dyn Fn(&str) -> Option<ParentInfo>) -> Derived {
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(record.id.clone());
    let mut agent: Option<String> = None;
    let mut top: Option<String> = None;
    let mut project = record.context.project_id.clone();
    let mut next = record.parent_id.clone();
    for _ in 0..MAX_DEPTH {
        let Some(id) = next else { break };
        if !seen.insert(id.clone()) {
            break;
        }
        top = Some(id.clone());
        match lookup(&id) {
            Some(parent) => {
                if project.is_none() {
                    project = parent.project_id.clone();
                }
                if agent.is_none() && parent.kind == AGENT_SESSION {
                    agent = Some(id.clone());
                }
                next = parent.parent_id;
            }
            None => break,
        }
    }
    let owner = match agent {
        Some(session) => ("agent".to_owned(), session),
        None => match record.kind.as_str() {
            "schedule" => ("worker".to_owned(), record.provider.clone()),
            "worker.instance" => (
                "worker".to_owned(),
                record
                    .external_id
                    .rsplit('/')
                    .next()
                    .unwrap_or(&record.external_id)
                    .to_owned(),
            ),
            _ if record.provider == "engine" || record.provider == "ports" => {
                ("system".to_owned(), record.provider.clone())
            }
            _ => ("user".to_owned(), "local".to_owned()),
        },
    };
    let priority = match owner.0.as_str() {
        "agent" => "agent_initiated",
        "worker" => "background",
        "system" => "maintenance",
        _ => "user_initiated",
    }
    .to_owned();
    let root_id = record
        .root_id
        .clone()
        .or(top)
        .unwrap_or_else(|| record.id.clone());
    Derived {
        owner,
        priority,
        root_id,
        project_id: project,
    }
}

/// The relations a record implies: `(target_id, relation)` from the record.
pub fn implied_relations(
    record: &ActivityRecord,
    derived: &Derived,
) -> Vec<(String, &'static str)> {
    let mut relations = Vec::new();
    if let Some(parent) = &record.parent_id {
        relations.push((parent.clone(), "spawned_by"));
    }
    if derived.owner.0 == "agent" && derived.owner.1 != record.id {
        relations.push((derived.owner.1.clone(), "owned_by"));
    }
    relations
}

/// Infrastructure kinds, which agents may always read (§5.2, D35).
pub const INFRASTRUCTURE_KINDS: [&str; 4] = [
    "worker.instance",
    "process.listener",
    "process.outside",
    "container",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn rec(id: &str, kind: &str, parent: Option<&str>) -> ActivityRecord {
        let mut r = ActivityRecord::new("default", "p", kind, id, id);
        r.id = id.into();
        r.parent_id = parent.map(str::to_owned);
        r
    }

    fn lookup(rows: &[(&str, &str, Option<&str>)]) -> impl Fn(&str) -> Option<ParentInfo> {
        let map: HashMap<String, ParentInfo> = rows
            .iter()
            .map(|(id, kind, parent)| {
                (
                    id.to_string(),
                    ParentInfo {
                        kind: kind.to_string(),
                        parent_id: parent.map(str::to_owned),
                        root_id: None,
                        project_id: None,
                    },
                )
            })
            .collect();
        move |id| map.get(id).cloned()
    }

    #[test]
    fn a_job_under_a_workflow_under_an_agent_belongs_to_the_agent() {
        let find = lookup(&[
            ("s1", "agent.session", None),
            ("run", "workflow.run", Some("s1")),
            ("node", "workflow.node", Some("run")),
        ]);
        let d = derive(&rec("job", "shell.job", Some("node")), &find);
        assert_eq!(d.owner, ("agent".into(), "s1".into()));
        assert_eq!(d.priority, "agent_initiated");
        assert_eq!(d.root_id, "s1");
    }

    #[test]
    fn a_subagent_belongs_to_its_parent_session_not_to_itself() {
        let find = lookup(&[("s1", "agent.session", None)]);
        let d = derive(&rec("s2", "agent.session", Some("s1")), &find);
        assert_eq!(d.owner, ("agent".into(), "s1".into()));
        let root = derive(&rec("s1", "agent.session", None), &find);
        assert_eq!(root.owner, ("user".into(), "local".into()));
        assert_eq!(root.root_id, "s1");
    }

    #[test]
    fn no_agent_and_no_parent_is_the_person_and_workers_own_theirs() {
        let none = |_: &str| None;
        assert_eq!(
            derive(&rec("j", "shell.job", None), &none).owner,
            ("user".into(), "local".into())
        );
        let mut schedule = rec("c", "schedule", None);
        schedule.provider = "cron".into();
        assert_eq!(
            derive(&schedule, &none).owner,
            ("worker".into(), "cron".into())
        );
        let mut worker = rec("w", "worker.instance", None);
        worker.provider = "engine".into();
        worker.external_id = "default/ide".into();
        let d = derive(&worker, &none);
        assert_eq!(d.owner, ("worker".into(), "ide".into()));
        assert_eq!(d.priority, "background");
        let mut port = rec("p", "process.listener", None);
        port.provider = "ports".into();
        assert_eq!(derive(&port, &none).owner.0, "system");
    }

    #[test]
    fn a_cycle_in_the_parent_chain_terminates() {
        let find = lookup(&[("a", "x", Some("b")), ("b", "x", Some("a"))]);
        let d = derive(&rec("c", "shell.job", Some("a")), &find);
        assert_eq!(d.owner.0, "user");
    }

    #[test]
    fn relations_are_spawned_by_and_owned_by() {
        let find = lookup(&[("s1", "agent.session", None)]);
        let r = rec("job", "shell.job", Some("s1"));
        let d = derive(&r, &find);
        assert_eq!(
            implied_relations(&r, &d),
            vec![
                ("s1".to_string(), "spawned_by"),
                ("s1".to_string(), "owned_by")
            ]
        );
    }
}

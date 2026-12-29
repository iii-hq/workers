//! `workflow::start { from_run }`: a new run settles, at start, every node an
//! earlier run finished that it would run again unchanged.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::{
    dag,
    functions::{status, tick},
    ids,
    types::{NodeCheckpoint, NodeDef, NodeState, OnError, WorkflowDef, WorkflowRunRecord},
};

/// `node` as far as its result goes: display fields and failed-attempt handling
/// blanked (only a Done node is reused, so they cannot change its result), and its
/// effective policy and folder filled in. Pure.
fn canonical(node: &NodeDef, def: &WorkflowDef, caller_fs_root: Option<&String>) -> NodeDef {
    let mut n = node.clone();
    (n.label, n.phase, n.timeout_ms, n.retries) = (None, None, None, None);
    (n.read_only, n.on_error) = (false, OnError::Fail);
    // The policy as dispatch sends it, so `["x"]` and `{"allow":["x"]}` compare equal.
    n.agent.functions = tick::normalize_functions(Some(tick::node_functions(node, def)));
    // A deny list means the same in any order, and an earlier version of the worker
    // stored its own denies elsewhere among the caller's.
    if let Some(deny) = n
        .agent
        .functions
        .as_mut()
        .and_then(|policy| policy.get_mut("deny"))
        .and_then(Value::as_array_mut)
    {
        deny.sort_by_cached_key(Value::to_string);
        deny.dedup();
    }
    n.agent.filesystem_root = node
        .agent
        .filesystem_root
        .clone()
        .or_else(|| caller_fs_root.cloned());
    n
}

/// The node receives the run `input`: a source that is neither a node nor the
/// item of a fanout copy (a plain node's `fanout_item` is the run `input`).
fn reads_run_input(node: &NodeDef) -> bool {
    node.input
        .from
        .sources()
        .iter()
        .any(|s| !s.starts_with("node:") && (s != "fanout_item" || node.fanout.is_none()))
}

/// The node's profile may serve other content than at `src`'s start: `src` read a
/// digest of it and `record`'s start read another or none. A source without
/// one (stored before digests, or its read failed) compares as before. Pure.
fn profile_changed(node: &NodeDef, record: &WorkflowRunRecord, src: &WorkflowRunRecord) -> bool {
    node.agent.profile.as_ref().is_some_and(|p| {
        src.profile_digests
            .get(p)
            .is_some_and(|digest| record.profile_digests.get(p) != Some(digest))
    })
}

/// Settles in `record` (a new run: `run_id`, `input`, `caller_fs_root` and
/// `profile_digests` set, no checkpoints) every node `src` finished that still
/// matches: outside any loop, the same canonical definition and profile content,
/// every dependency reused, and the same run `input` when it reads it. A fanout that matches takes the source's frozen items, and
/// each copy Done there is reused; the others stay Pending. A matching node `src`
/// skipped is skipped again, as the tick would decide from the same inputs, so
/// its readers can be reused. Returns uid → result, for the caller to store under
/// the new run before it writes the record. Pure.
pub fn reuse_finished(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    src_def: &WorkflowDef,
    src: &WorkflowRunRecord,
    src_results: &BTreeMap<String, Value>,
    now: i64,
) -> BTreeMap<String, Value> {
    let (groups, src_groups) = (dag::loop_groups(def), dag::loop_groups(src_def));
    let mut order: Vec<(&str, u32)> = status::node_depths(def).into_iter().collect();
    order.sort_by_key(|&(_, depth)| depth);
    // Nodes whose every uid was reused: only their readers can be.
    let mut whole: BTreeSet<&str> = BTreeSet::new();
    let mut copied = BTreeMap::new();
    for (id, _) in order {
        let node = &def.nodes[id];
        let Some(src_node) = src_def.nodes.get(id) else {
            continue;
        };
        if groups.contains_key(id)
            || src_groups.contains_key(id)
            || !node.depends_on.iter().all(|d| whole.contains(d.as_str()))
            || (reads_run_input(node) && record.input != src.input)
            || profile_changed(node, record, src)
            || canonical(node, def, record.caller_fs_root.as_ref())
                != canonical(src_node, src_def, src.caller_fs_root.as_ref())
        {
            continue;
        }
        if src
            .nodes
            .get(id)
            // A `when` decides the same from the same inputs; a person's skip may not.
            .is_some_and(|cp| cp.state == NodeState::Skipped && !cp.manual_skip)
        {
            record
                .nodes
                .insert(id.to_string(), dag::skipped_checkpoint());
            if let Some(items) = src.fanout_src.get(id) {
                record.fanout_src.insert(id.to_string(), items.clone());
            }
            whole.insert(id);
            continue;
        }
        let uids: Vec<String> = match node.fanout {
            None => vec![id.to_string()],
            // Expanded in the source, and not as a failed or skipped expansion.
            Some(_) => match src
                .fanout_src
                .get(id)
                .filter(|_| !src.nodes.contains_key(id))
            {
                Some(items) => {
                    record.fanout_src.insert(id.to_string(), items.clone());
                    dag::fanned_uids(src, id)
                }
                None => continue,
            },
        };
        let mut all = true;
        for uid in uids {
            let done = src
                .nodes
                .get(&uid)
                .is_some_and(|cp| cp.state == NodeState::Done);
            match src_results.get(&uid).filter(|_| done) {
                Some(result) => {
                    let cp = NodeCheckpoint {
                        state: NodeState::Done,
                        result_ref: Some(ids::node_result_key(&record.run_id, &uid)),
                        finished_at: Some(now),
                        reused: true,
                        ..Default::default()
                    };
                    record.nodes.insert(uid.clone(), cp);
                    copied.insert(uid, result.clone());
                }
                None => {
                    all = false;
                    // A copy of a pre-expanded fanout runs as the tick would expand it.
                    if node.fanout.is_some() {
                        record.nodes.insert(uid, NodeCheckpoint::default());
                    }
                }
            }
        }
        if all {
            whole.insert(id);
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::start::{CallerPolicy, clamp_to_caller};
    use serde_json::json;

    /// A run stored before `harness::message` was denied to nodes, and the same
    /// request sent again from the same chat.
    // Prevents: an update making `from_run` repeat finished, paid nodes.
    #[test]
    fn a_node_stored_before_a_new_deny_is_reused_whatever_the_callers_denies() {
        let def = |default_functions: Value, own: Value| -> WorkflowDef {
            serde_json::from_value(json!({
                "nodes": {
                    "a": { "agent": { "model": "m" }, "input": { "from": "run_input" } },
                    "b": {
                        "agent": { "model": "m", "functions": own },
                        "input": { "from": "node:a" },
                        "depends_on": ["a"],
                    },
                },
                "output": { "from": "b" },
                "default_functions": default_functions,
            }))
            .unwrap()
        };
        let record = |nodes: Value| -> WorkflowRunRecord {
            serde_json::from_value(json!({
                "run_id": "r", "step": 0, "status": "running", "def_ref": "r", "input": {},
                "nodes": nodes, "created_at": 0, "updated_at": 0,
            }))
            .unwrap()
        };
        let results = BTreeMap::from([("a".into(), json!("a out")), ("b".into(), json!("b out"))]);
        let done = json!({ "a": { "state": "done" }, "b": { "state": "done" } });
        let own = json!(["web::fetch"]);

        let theirs = ["approval::resolve", "shell::rm"];
        let caller = CallerPolicy {
            allow: vec!["*".into()],
            deny: theirs.map(String::from).to_vec(),
        };
        // As the worker stored it then: its own denies, then the caller's.
        let old = def(
            json!({
                "allow": ["*"],
                "deny": [
                    "workflow::*", "configuration::*", "approval::*", "harness::hook::*",
                    "harness::send", "router::chat", "router::complete", theirs[0], theirs[1],
                ],
            }),
            json!({
                "allow": ["web::fetch"],
                "deny": ["router::chat", "router::complete", theirs[0], theirs[1]],
            }),
        );
        let mut new = def(Value::Null, own.clone());
        clamp_to_caller(&mut new, &caller);

        let mut resumed = record(json!({}));
        let copied = reuse_finished(&new, &mut resumed, &old, &record(done.clone()), &results, 5);
        assert_eq!(copied, results);
        assert!(resumed.nodes.values().all(|cp| cp.reused), "{resumed:?}");

        // A caller with another deny is another policy: both nodes run again.
        let mut narrower = def(Value::Null, own);
        let caller = CallerPolicy {
            deny: vec![theirs[0].into(), theirs[1].into(), "web::fetch".into()],
            ..caller
        };
        clamp_to_caller(&mut narrower, &caller);
        let mut resumed = record(json!({}));
        let copied = reuse_finished(&narrower, &mut resumed, &old, &record(done), &results, 5);
        assert!(copied.is_empty(), "{copied:?}");
    }

    #[test]
    fn only_a_fanout_copy_reads_its_item_instead_of_the_run_input() {
        let node = |v: Value| -> NodeDef { serde_json::from_value(v).unwrap() };
        let item = serde_json::json!({"agent": {"model": "m"}, "input": {"from": "fanout_item"}});
        assert!(reads_run_input(&node(item.clone())));
        let mut copy = item;
        copy["fanout"] = serde_json::json!({"items": ["x"]});
        assert!(!reads_run_input(&node(copy)));
    }
}

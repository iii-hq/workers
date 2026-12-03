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
    n.agent.functions = Some(tick::node_functions(node, def));
    n.agent.filesystem_root = node
        .agent
        .filesystem_root
        .clone()
        .or_else(|| caller_fs_root.cloned());
    n
}

/// The node receives the run `input` (any source but a node or its fanout item).
fn reads_run_input(node: &NodeDef) -> bool {
    node.input
        .from
        .sources()
        .iter()
        .any(|s| !s.starts_with("node:") && s != "fanout_item")
}

/// Settles in `record` (a new run: `run_id`, `input` and `caller_fs_root` set, no
/// checkpoints) every node `src` finished that still matches: outside any loop, the
/// same canonical definition, every dependency reused, and the same run `input`
/// when it reads it. A fanout that matches takes the source's frozen items, and
/// each copy Done there is reused; the others stay Pending. Returns uid → result,
/// for the caller to store under the new run before it writes the record. Pure.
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
            || canonical(node, def, record.caller_fs_root.as_ref())
                != canonical(src_node, src_def, src.caller_fs_root.as_ref())
        {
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

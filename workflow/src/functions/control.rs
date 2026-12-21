//! `workflow::pause`, `workflow::resume` and `workflow::skip`: hold a run's
//! frontier, release it, or settle one node as skipped. Like `workflow::stop`
//! they check no caller: node sessions are denied `workflow::*` by default.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::functions::{Deps, start};
use crate::types::{NodeState, WorkflowDef, WorkflowRunRecord};
use crate::{dag, ids, state};

pub const PAUSE_ID: &str = "workflow::pause";
pub const RESUME_ID: &str = "workflow::resume";
pub const SKIP_ID: &str = "workflow::skip";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PauseRequest {
    pub run_id: String,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct PauseResponse {
    pub run_id: String,
    pub paused: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SkipRequest {
    pub run_id: String,
    /// A node id (its last loop pass; every unfinished copy of an expanded
    /// fanout), a fanout copy `<id>#<i>`, a loop pass `<id>#it<k>`, or a fanout
    /// copy in a pass `<id>#it<k>#<i>`. For a fanout in a loop, `<id>#it<k>` is
    /// that pass's fanout.
    pub node: String,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct SkipResponse {
    pub run_id: String,
    /// The node uids settled as skipped.
    pub skipped: Vec<String>,
}

fn refuse(function_id: &str, why: impl std::fmt::Display) -> Error {
    Error::Handler(format!("{function_id}: {why}"))
}

/// `completed`, `done`: the one-word wire name of a run status or node state.
fn name(state: impl std::fmt::Debug) -> String {
    format!("{state:?}").to_lowercase()
}

/// A person may pause, resume or skip in `record`: it has not finished and is
/// not stopping. Pure.
pub fn check_open(record: &WorkflowRunRecord) -> Result<(), String> {
    let run_id = &record.run_id;
    if record.status.is_terminal() {
        return Err(format!(
            "run '{run_id}' has finished ({})",
            name(record.status)
        ));
    }
    if record.abort {
        return Err(format!("run '{run_id}' is stopping"));
    }
    Ok(())
}

/// The run's record, refused when it is unknown or `check_open` fails.
async fn open_run(
    deps: &Deps,
    function_id: &str,
    run_id: &str,
) -> Result<WorkflowRunRecord, Error> {
    let record = state::get_run(&deps.iii, run_id)
        .await?
        .ok_or_else(|| refuse(function_id, format!("no run '{run_id}'")))?;
    check_open(&record).map_err(|why| refuse(function_id, why))?;
    Ok(record)
}

/// The tick after a write that may ready nodes; the sweep re-ticks a lost one.
async fn follow_up_tick(deps: &Deps, record: &WorkflowRunRecord) {
    if let Err(e) = start::enqueue_tick(&deps.iii, &record.run_id, record.step + 1).await {
        tracing::warn!(run_id = %record.run_id, error = %e, "follow-up tick enqueue failed");
    }
}

/// The old sessions of refires not yet fired: each Pending node whose stored
/// session is not its current attempt's. Pure.
pub fn refired_sessions(record: &WorkflowRunRecord) -> Vec<String> {
    record
        .nodes
        .iter()
        .filter(|(_, cp)| cp.state == NodeState::Pending)
        .filter_map(|(uid, cp)| {
            let current = ids::attempt_session_id(&record.run_id, uid, cp.retries);
            cp.session_id.clone().filter(|sid| *sid != current)
        })
        .collect()
}

/// `workflow::pause` (`paused: true`) or `workflow::resume`; a repeat is a
/// no-op. A resume enqueues a tick to start the held nodes.
pub async fn set_paused(
    deps: &Deps,
    function_id: &str,
    run_id: String,
    paused: bool,
) -> Result<PauseResponse, Error> {
    let _g = deps.locks.guard(&run_id).await;
    let mut record = open_run(deps, function_id, &run_id).await?;
    if record.paused != paused {
        record.paused = paused;
        record.updated_at = deps.now_ms();
        state::put_run(&deps.iii, &record).await?;
        if paused {
            // A paused tick holds a refire the sweep marked before the pause, so it never
            // stops the old session: stop it here, after the write, as the sweep does.
            let dispatch_timeout_ms = deps.cfg().await.dispatch_timeout_ms;
            for sid in refired_sessions(&record) {
                super::harness_stop_session(deps, &sid, dispatch_timeout_ms).await;
            }
        } else {
            follow_up_tick(deps, &record).await;
        }
    }
    Ok(PauseResponse { run_id, paused })
}

/// The uids `node` names in the run, or why it cannot be skipped. A bare id is
/// its last loop pass, and for a fanout the node itself (in a loop, its group
/// `<id>#it<k>`) until it expands, then each copy that has not ended. Pure.
pub fn skip_targets(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    node: &str,
) -> Result<Vec<String>, String> {
    let unknown = || format!("run '{}' has no node '{node}'", record.run_id);
    let ended = |uid: &str| {
        record
            .nodes
            .get(uid)
            .filter(|cp| cp.state.has_ended())
            .map(|cp| format!("node '{uid}' has already finished ({})", name(cp.state)))
    };
    let base = node.split('#').next().unwrap_or(node);
    let node_def = def.nodes.get(base).ok_or_else(unknown)?;
    let (id, k, copy) = ids::split_uid(node);
    if id != base {
        return Err(unknown());
    }
    if node_def.fanout.is_some() {
        let groups = dag::fanout_groups(record, &dag::loop_groups(def), base);
        let group = if node == base {
            groups.last().cloned()
        } else {
            Some(ids::iter_uid(id, k)).filter(|g| groups.contains(g))
        }
        .ok_or_else(unknown)?;
        if copy.is_some() {
            // A copy: it must have been expanded.
            let uid = ids::node_uid(&group, copy);
            if !dag::fanned_uids(record, &group).contains(&uid) {
                return Err(unknown());
            }
            return ended(&uid).map_or(Ok(vec![uid]), Err);
        }
        // A group checkpoint: the fanout was skipped or failed to expand.
        if let Some(why) = ended(&group) {
            return Err(why);
        }
        if !record.fanout_src.contains_key(&group) {
            return Ok(vec![group]);
        }
        let open: Vec<String> = dag::fanned_uids(record, &group)
            .into_iter()
            .filter(|uid| ended(uid).is_none())
            .collect();
        if open.is_empty() {
            return Err(format!("fanout '{group}' has no unfinished copy"));
        }
        return Ok(open);
    }
    if copy.is_some() {
        return Err(unknown());
    }
    let uid = if node == base {
        dag::last_uid(record, base)
    } else {
        ids::iter_uid(id, k)
    };
    if k > 0 && !record.nodes.contains_key(&uid) {
        return Err(unknown());
    }
    ended(&uid).map_or(Ok(vec![uid]), Err)
}

/// Settle each of `uids` (from `skip_targets`) as Skipped, whatever its
/// `on_error`, and return the sessions of the live ones to stop. The attempt's
/// session and send times stay, so the next write counts its usage and stamps
/// `finished_at`. Pure.
pub fn apply_skip(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    uids: &[String],
) -> Vec<String> {
    let mut live = Vec::new();
    for uid in uids {
        let (id, _, copy) = ids::split_uid(uid);
        if copy.is_none() && def.nodes.get(id).is_some_and(|n| n.fanout.is_some()) {
            // An unexpanded fanout (group) skips whole, as `expand_ready_fanouts` skips one.
            record.fanout_src.insert(uid.clone(), vec![]);
        }
        let cp = record.nodes.entry(uid.clone()).or_default();
        if cp.is_live() {
            live.extend(cp.session_id.clone());
        }
        cp.state = NodeState::Skipped;
        cp.manual_skip = true;
        cp.result_ref = None;
        cp.result_error = None;
        cp.submitted = false;
        cp.retry_at = None;
        cp.send_failed_at = None;
    }
    live
}

/// `workflow::skip`: written before the stops, so a late result or failure of
/// the stopped turn finds the node already Skipped and is ignored.
pub async fn skip(deps: &Deps, req: SkipRequest) -> Result<SkipResponse, Error> {
    let _g = deps.locks.guard(&req.run_id).await;
    let mut record = open_run(deps, SKIP_ID, &req.run_id).await?;
    let def = state::get_def(&deps.iii, &req.run_id)
        .await?
        .ok_or_else(|| refuse(SKIP_ID, format!("run '{}' has no definition", req.run_id)))?;
    let skipped = skip_targets(&def, &record, &req.node).map_err(|why| refuse(SKIP_ID, why))?;
    let sessions = apply_skip(&def, &mut record, &skipped);
    record.updated_at = deps.now_ms();
    state::put_run(&deps.iii, &record).await?;
    let dispatch_timeout_ms = deps.cfg().await.dispatch_timeout_ms;
    for sid in &sessions {
        // Also disposes the tree's observers, which retires a parked node's observers.
        super::harness_stop_session(deps, sid, dispatch_timeout_ms).await;
    }
    follow_up_tick(deps, &record).await;
    Ok(SkipResponse {
        run_id: req.run_id,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{NodeCheckpoint, RunStatus};
    use serde_json::json;

    fn def() -> WorkflowDef {
        serde_json::from_value(json!({
            "nodes": {"j": {"agent": {"model": "m", "output": {"type": "json"}},
                            "input": {"from": "run_input"}}},
            "output": {"from": "node:j"}
        }))
        .unwrap()
    }

    fn record() -> WorkflowRunRecord {
        serde_json::from_value(json!({
            "run_id": "r", "step": 0, "status": "awaiting_nodes", "def_ref": "r",
            "input": {}, "created_at": 0, "updated_at": 0
        }))
        .unwrap()
    }

    #[test]
    fn check_open_refuses_a_finished_or_stopping_run() {
        let mut r = record();
        assert_eq!(check_open(&r), Ok(()));
        r.paused = true;
        assert_eq!(check_open(&r), Ok(()), "a paused run stays open");
        r.abort = true;
        assert_eq!(check_open(&r).unwrap_err(), "run 'r' is stopping");
        r.status = RunStatus::Cancelled;
        assert_eq!(
            check_open(&r).unwrap_err(),
            "run 'r' has finished (cancelled)"
        );
    }

    #[test]
    fn a_skipped_node_refuses_its_late_submit() {
        let def = def();
        let mut r = record();
        r.nodes.insert(
            "j".into(),
            NodeCheckpoint {
                state: NodeState::Running,
                session_id: Some("wf_r_j@r0".into()),
                submitted: true,
                result_ref: Some("r/j".into()),
                ..Default::default()
            },
        );
        assert!(super::super::submit::submitting_node(&r, &def, "wf_r_j@r0").is_ok());
        let uids = skip_targets(&def, &r, "j").unwrap();
        assert_eq!(apply_skip(&def, &mut r, &uids), ["wf_r_j@r0"]);
        let cp = &r.nodes["j"];
        assert_eq!(cp.state, NodeState::Skipped);
        assert!(cp.manual_skip, "a person's skip, not a `when` skip");
        // A value submitted before the skip is not read: only Done nodes load results.
        assert!(!cp.submitted && cp.result_ref.is_none());
        assert_eq!(cp.session_id.as_deref(), Some("wf_r_j@r0"));
        assert_eq!(
            super::super::submit::submitting_node(&r, &def, "wf_r_j@r0").unwrap_err(),
            "this session is not a live attempt of a node of its run"
        );
        assert_eq!(
            skip_targets(&def, &r, "j").unwrap_err(),
            "node 'j' has already finished (skipped)"
        );
    }

    #[test]
    fn skip_targets_name_a_pass_and_a_copy_of_a_body_fanout() {
        let def: WorkflowDef = serde_json::from_value(json!({
            "nodes": {
                "find": {"agent": {"model": "m"}, "input": {"from": "fanout_item"},
                         "fanout": {"items": ["a", "b"]}},
                "v": {"agent": {"model": "m", "output": {"type": "json"}},
                      "input": {"from": "node:find"}, "depends_on": ["find"],
                      "loop": {"body": ["find"], "while": {"field": "again", "is": true},
                               "max_repeats": 2}}
            },
            "output": {"from": "node:v"}
        }))
        .unwrap();
        let done = || NodeCheckpoint {
            state: NodeState::Done,
            ..Default::default()
        };
        let mut r = record();
        r.fanout_src
            .insert("find".into(), vec![json!("a"), json!("b")]);
        for uid in ["find#0", "find#1", "v"] {
            r.nodes.insert(uid.into(), done());
        }
        r.nodes.insert("v#it1".into(), NodeCheckpoint::default());
        // Pass 1 has not expanded: the bare id and its pass name its group.
        assert_eq!(skip_targets(&def, &r, "find").unwrap(), ["find#it1"]);
        assert_eq!(skip_targets(&def, &r, "find#it1").unwrap(), ["find#it1"]);
        assert_eq!(
            skip_targets(&def, &r, "find#it0#1").unwrap_err(),
            "node 'find#1' has already finished (done)"
        );
        for unknown in ["find#it9", "find#it1#0", "find#x", "v#0"] {
            assert_eq!(
                skip_targets(&def, &r, unknown).unwrap_err(),
                format!("run 'r' has no node '{unknown}'")
            );
        }
        let mut skipped = r.clone();
        apply_skip(&def, &mut skipped, &["find#it1".into()]);
        assert_eq!(
            skipped.fanout_src["find#it1"],
            Vec::<serde_json::Value>::new()
        );
        assert_eq!(skipped.nodes["find#it1"].state, NodeState::Skipped);

        // Expanded: the unfinished copies of the last pass.
        r.fanout_src
            .insert("find#it1".into(), vec![json!("c"), json!("d")]);
        r.nodes.insert("find#it1#0".into(), done());
        r.nodes
            .insert("find#it1#1".into(), NodeCheckpoint::default());
        assert_eq!(skip_targets(&def, &r, "find").unwrap(), ["find#it1#1"]);
        assert_eq!(
            skip_targets(&def, &r, "find#it1#1").unwrap(),
            ["find#it1#1"]
        );
        assert_eq!(
            skip_targets(&def, &r, "find#it1#7").unwrap_err(),
            "run 'r' has no node 'find#it1#7'"
        );
    }

    #[test]
    fn a_pause_stops_only_the_old_session_of_an_unfired_refire() {
        let reserved = |state, sid: &str| NodeCheckpoint {
            state,
            session_id: Some(sid.into()),
            ..Default::default()
        };
        let mut r = record();
        // Timed out and marked for refire by the sweep before the pause.
        let mut refired = reserved(NodeState::Running, "wf_r_a@r0");
        crate::timeout::mark_refire(&mut refired, 1);
        r.nodes.insert("a".into(), refired);
        // Its attempt's own reservation (a probe or send retry), a running node,
        // and a node never reserved: none is stale.
        r.nodes
            .insert("b".into(), reserved(NodeState::Pending, "wf_r_b@r0"));
        r.nodes
            .insert("c".into(), reserved(NodeState::Running, "wf_r_c@r0"));
        r.nodes.insert("d".into(), NodeCheckpoint::default());
        assert_eq!(refired_sessions(&r), ["wf_r_a@r0"]);

        // Once the resumed tick reserves attempt 1, nothing is stale.
        assert_eq!(
            super::super::tick::reserve(&mut r, "a"),
            super::super::tick::Reserve::Replaces("wf_r_a@r0".into())
        );
        assert!(refired_sessions(&r).is_empty());
    }
}

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    error::WorkflowError,
    holds::{self, Holds, PendingCall},
    ids::split_uid,
    state,
    types::{
        Acceptance, LoopEnd, NodeDef, NodeState, RunStatus, Usage, WorkflowDef, WorkflowRunRecord,
    },
};

use super::Deps;

/// Timeout of each live `harness::metrics` / `harness::status` read.
const LIVE_TIMEOUT_MS: u64 = 5_000;
/// Live node reads in flight at once; also the profile reads of a start.
pub(crate) const LIVE_CONCURRENCY: usize = 16;
/// Most nodes `node_details` describes.
const MAX_DETAIL_NODES: usize = 100;

// ---------------------------------------------------------------------------
// Request / Response
// ---------------------------------------------------------------------------

/// Read a single snapshot of a workflow run's status.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct StatusRequest {
    /// The `run_id` returned by `workflow::start`.
    pub run_id: String,
    /// Also return `node_details` (at most 100 nodes: running first, then pending,
    /// failed, cancelled, done, skipped). Reads each node's usage and harness status live,
    /// and the running nodes' approval holds, and adds the running attempts' usage to `usage`.
    #[serde(default)]
    pub details: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StatusResponse {
    pub run_id: String,
    pub status: RunStatus,
    /// `workflow::pause` holds the run: no new node starts until `workflow::resume`.
    /// Omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// The run's display title, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The run that `workflow::start`'s `from_run` named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_run: Option<String>,
    /// Node uids settled `done` at start with their result in `from_run`: they did
    /// not run in this run and add no usage. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reused_nodes: Vec<String>,
    /// Per-node state keyed by node uid. Definition nodes that have not started
    /// are `pending`; an unexpanded fanout is listed once under its node id (in a
    /// loop, each unexpanded pass under `<id>#it<k>`), and so is a skipped one. `skipped`: the node's `when` did not hold (or it passed on
    /// a skip, as a function node does when a node it reads was skipped), or
    /// `workflow::skip` settled it, maybe partway through its run; it is neither
    /// failed nor cancelled, and its readers get `null`.
    pub nodes: BTreeMap<String, NodeState>,
    /// Errors for nodes that failed, keyed by node uid — e.g. "no provider
    /// registered for model …". Present so a caller can diagnose a `failed` run
    /// without digging into stored state. Omitted when no node carries an error.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_errors: BTreeMap<String, String>,
    /// Nodes that have a stored result: node uid → result_ref (its key in state).
    /// Fetch the value with `workflow::node-result { run_id, node_uid }`. Lets a
    /// caller recover partial work from a run that failed partway (the run-level
    /// `result` is only set on a Completed run). Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_results: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Run-level failure summary (set when `status == failed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Node uid counts per definition `phase` (`failed` includes `cancelled`, and
    /// never `skipped`); nodes without a phase are left out. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub phases: BTreeMap<String, PhaseCounts>,
    /// Usage summed over every node and attempt: the stored total of the ended
    /// attempts plus, with `details: true`, the live usage of the sent ones still
    /// running. Without details a running attempt is left out and `complete` is
    /// false; with them its read is a snapshot, which can be complete once its turns settle.
    pub usage: Usage,
    /// Only with `details: true`: per-node detail keyed by node uid.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub node_details: BTreeMap<String, NodeDetail>,
    /// `node_details` was cut at 100 nodes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub details_truncated: bool,
    /// Only for a run started with `max_total_tokens` or `max_cost_usd`: the
    /// limits and, once a node was sent, the run ledger's `total`, `used`,
    /// `reserved` and `remaining` tokens and US dollars, read live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<crate::budget::BudgetStatus>,
    /// Once the run ended: why each loop ended, on its last pass. Only `condition`
    /// passed; `max_repeats`, `stall`, `node_cap`, `pass_failed` and `run_ended`
    /// gave up, whatever the last result says. Omitted for a run without a loop.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loop_ends: Vec<LoopEnd>,
    /// Once the run ended, for a request with `accept`: `accepted`,
    /// `conditions_met` (no reviewer named) or `not_accepted` with `unmet`, and
    /// `reviewed`, the passes the last verdict was about. A completed run can be
    /// `not_accepted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<Acceptance>,
    /// Passes and retries beyond each node's first attempt, summed over the
    /// run. Omitted when all are 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counters: Option<Counters>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Counters {
    /// Loop passes after the first, of every loop node.
    pub loop_repeats: u32,
    /// New attempts the sweep started for nodes that timed out.
    pub refires: u32,
    /// Messages sent for a JSON answer that did not parse or match its schema,
    /// in each node's latest attempt: a refire starts its count again.
    pub corrections: u32,
    /// Continues sent after a transient provider failure.
    pub transient_retries: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PhaseCounts {
    pub total: u32,
    pub done: u32,
    /// Failed and cancelled nodes.
    pub failed: u32,
    /// The cancelled ones among `failed`.
    pub cancelled: u32,
    pub running: u32,
    /// Nodes that never ran because their `when` did not hold.
    #[serde(default)]
    pub skipped: u32,
}

/// One node in `node_details`. Definition fields come from the run's definition;
/// `harness_status`, `observing` (with `expects_wake`), `last_generate_at`, `usage` and an observed
/// `model` are read live and omitted when that read fails.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NodeDetail {
    pub state: NodeState,
    /// Settled at start with its result in `from_run`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// The model the node session last ran; for a node without a profile, the
    /// definition's model until one is observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The current attempt's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// 0 for the first attempt; each timeout refire adds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    /// Epoch ms of the current attempt's send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<i64>,
    /// Epoch ms the node ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    /// Ms the current attempt has run: `finished_at`, or now while it runs, minus
    /// `started_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<i64>,
    /// `harness::status` turn status; running nodes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_status: Option<String>,
    /// Epoch ms the continue of the node's transient provider failure is due;
    /// while set, `harness_status` reads the failed turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<i64>,
    /// The session is observing (waits on an observer's notification); running nodes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observing: Option<bool>,
    /// Deprecated alias of `observing`, kept for readers built before the rename:
    /// always the same value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expects_wake: Option<bool>,
    /// Epoch ms of the last model request anywhere in the node's session tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_generate_at: Option<i64>,
    /// `harness::metrics` totals of the current attempt's session tree, plus
    /// `complete`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Value>,
    /// The longest `depends_on` path from a source to the node in the definition:
    /// 0 for a node with no dependencies, and without the definition.
    #[serde(default)]
    pub depth: u32,
    /// A call of the node's session, or of a direct sub-agent, waits for a
    /// person in an approval-gate hold; running nodes only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub waiting_approval: bool,
    /// The held calls, from `approval::list-pending`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_calls: Vec<PendingCall>,
}

/// What the live harness and approval-gate reads gave for one node session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveNode {
    pub model: Option<String>,
    pub last_generate_at: Option<i64>,
    pub usage: Option<Value>,
    pub harness_status: Option<String>,
    pub observing: Option<bool>,
    pub pending_calls: Vec<PendingCall>,
}

// ---------------------------------------------------------------------------
// Pure assembly
// ---------------------------------------------------------------------------

/// The definition node of `uid` (a fanout item `<id>#<i>` or a loop pass
/// `<id>#it<k>` maps to `<id>`).
fn node_def<'a>(def: Option<&'a WorkflowDef>, uid: &str) -> Option<&'a NodeDef> {
    def?.nodes.get(uid.split('#').next()?)
}

/// The longest `depends_on` path from a source to each definition node (a source
/// is 0). A dependency missing from the definition counts as a source, and a cycle
/// (refused at start) ends the walk. Pure; an explicit stack, since a valid chain
/// can be as deep as the node cap.
pub(crate) fn node_depths(def: &WorkflowDef) -> BTreeMap<&str, u32> {
    let mut memo: BTreeMap<&str, u32> = BTreeMap::new();
    let mut on_path: BTreeSet<&str> = BTreeSet::new();
    // (node, next dependency index, deepest dependency so far + 1)
    let mut stack: Vec<(&str, usize, u32)> = Vec::new();
    for root in def.nodes.keys() {
        if memo.contains_key(root.as_str()) {
            continue;
        }
        on_path.insert(root);
        stack.push((root, 0, 0));
        while let Some(&(id, i, depth)) = stack.last() {
            let Some(dep) = def.nodes[id].depends_on.get(i).map(String::as_str) else {
                stack.pop();
                on_path.remove(id);
                memo.insert(id, depth);
                if let Some(parent) = stack.last_mut() {
                    parent.2 = parent.2.max(depth + 1);
                }
                continue;
            };
            let top = stack.last_mut().expect("non-empty");
            top.1 += 1;
            if let Some(&d) = memo.get(dep) {
                top.2 = top.2.max(d + 1);
            } else if def.nodes.contains_key(dep) && on_path.insert(dep) {
                stack.push((dep, 0, 0));
            } else {
                top.2 = top.2.max(1);
            }
        }
    }
    memo
}

/// Every checkpoint's state, plus each definition node with no checkpoint as
/// Pending. An expanded fanout is listed only through its items (none for an
/// empty array) or its failed-expansion checkpoint; in a loop, an unexpanded pass
/// of a fanout is listed once under its group uid `<id>#it<k>`.
pub(super) fn node_states(
    record: &WorkflowRunRecord,
    def: Option<&WorkflowDef>,
) -> BTreeMap<String, NodeState> {
    let mut nodes: BTreeMap<String, NodeState> = record
        .nodes
        .iter()
        .map(|(uid, cp)| (uid.clone(), cp.state))
        .collect();
    let Some(def) = def else {
        return nodes;
    };
    let groups = crate::dag::loop_groups(def);
    for (id, node) in &def.nodes {
        let unexpanded = match node.fanout {
            None => vec![id.clone()],
            Some(_) => crate::dag::fanout_groups(record, &groups, id)
                .into_iter()
                .filter(|group| !record.fanout_src.contains_key(group))
                .collect(),
        };
        for uid in unexpanded {
            nodes.entry(uid).or_insert(NodeState::Pending);
        }
    }
    nodes
}

fn phase_counts(
    nodes: &BTreeMap<String, NodeState>,
    def: Option<&WorkflowDef>,
) -> BTreeMap<String, PhaseCounts> {
    let mut phases: BTreeMap<String, PhaseCounts> = BTreeMap::new();
    for (uid, state) in nodes {
        let Some(phase) = node_def(def, uid).and_then(|n| n.phase.as_ref()) else {
            continue;
        };
        let c = phases.entry(phase.clone()).or_default();
        c.total += 1;
        match state {
            NodeState::Done => c.done += 1,
            NodeState::Failed => c.failed += 1,
            NodeState::Cancelled => {
                c.failed += 1;
                c.cancelled += 1;
            }
            NodeState::Running => c.running += 1,
            NodeState::Skipped => c.skipped += 1,
            NodeState::Pending => {}
        }
    }
    phases
}

/// The uids `node_details` covers, in order, and whether the list was cut.
fn detail_uids(nodes: &BTreeMap<String, NodeState>) -> (Vec<&String>, bool) {
    let rank = |s: NodeState| match s {
        NodeState::Running => 0,
        NodeState::Pending => 1,
        NodeState::Failed => 2,
        NodeState::Cancelled => 3,
        NodeState::Done => 4,
        NodeState::Skipped => 5,
    };
    let mut uids: Vec<&String> = nodes.keys().collect();
    // Within a state: by node id, then a loop's passes and fanout copies by number
    // (`v#it2` before `v#it10`, `map#2` before `map#10`).
    uids.sort_by_key(|uid| (rank(nodes[*uid]), split_uid(uid)));
    let truncated = uids.len() > MAX_DETAIL_NODES;
    uids.truncate(MAX_DETAIL_NODES);
    (uids, truncated)
}

fn node_detail(
    uid: &str,
    state: NodeState,
    record: &WorkflowRunRecord,
    def: Option<&WorkflowDef>,
    live: Option<&LiveNode>,
    depth: u32,
    now: i64,
) -> NodeDetail {
    let node = node_def(def, uid);
    let cp = record.nodes.get(uid);
    let session_id = cp.and_then(|cp| cp.session_id.clone());
    let live = live.cloned().unwrap_or_default();
    let running = state == NodeState::Running;
    let pending_calls = if running {
        live.pending_calls
    } else {
        Vec::new()
    };
    // A profile may pin another model, so its definition model is not shown as fact.
    let def_model = node
        .filter(|n| n.agent.profile.is_none() && !n.agent.model.is_empty())
        .map(|n| n.agent.model.clone());
    NodeDetail {
        state,
        reused: cp.is_some_and(|cp| cp.reused),
        label: node.and_then(|n| n.label.clone()),
        phase: node.and_then(|n| n.phase.clone()),
        model: live.model.or(def_model),
        profile: node.and_then(|n| n.agent.profile.clone()),
        attempt: session_id.as_ref().and(cp.map(|cp| cp.retries)),
        session_id,
        started_at: cp.and_then(|cp| cp.pending_at),
        finished_at: cp.and_then(|cp| cp.finished_at),
        // A refired node waiting for a slot keeps its timed-out attempt's `pending_at`.
        elapsed_ms: cp
            .filter(|_| state != NodeState::Pending)
            .and_then(|cp| Some((cp.finished_at.unwrap_or(now) - cp.pending_at?).max(0))),
        harness_status: live.harness_status,
        retry_at: cp.filter(|_| running).and_then(|cp| cp.retry_at),
        observing: live.observing,
        expects_wake: live.observing,
        last_generate_at: live.last_generate_at,
        usage: live.usage,
        depth,
        waiting_approval: !pending_calls.is_empty(),
        pending_calls,
    }
}

/// The status snapshot of `record`. Without `def` (missing definition) it lists
/// the checkpoints only, with no phases or definition fields. Pure.
pub fn build_status(
    record: WorkflowRunRecord,
    def: Option<&WorkflowDef>,
    live: &BTreeMap<String, LiveNode>,
    details: bool,
    now: i64,
) -> StatusResponse {
    let nodes = node_states(&record, def);
    let phases = phase_counts(&nodes, def);
    let usage = run_usage(&record, live);
    let (node_details, details_truncated) = if details {
        let (uids, truncated) = detail_uids(&nodes);
        let depths = def.map(node_depths).unwrap_or_default();
        let detail = |uid: &String| {
            let depth = uid.split('#').next().and_then(|id| depths.get(id));
            let depth = depth.copied().unwrap_or(0);
            node_detail(uid, nodes[uid], &record, def, live.get(uid), depth, now)
        };
        (
            uids.into_iter()
                .map(|uid| (uid.clone(), detail(uid)))
                .collect(),
            truncated,
        )
    } else {
        (BTreeMap::new(), false)
    };
    let node_errors = record
        .nodes
        .iter()
        .filter_map(|(uid, cp)| cp.result_error.clone().map(|e| (uid.clone(), e)))
        .collect();
    let node_results = record
        .nodes
        .iter()
        .filter_map(|(uid, cp)| cp.result_ref.clone().map(|r| (uid.clone(), r)))
        .collect();
    let reused_nodes = record
        .nodes
        .iter()
        .filter(|(_, cp)| cp.reused)
        .map(|(uid, _)| uid.clone())
        .collect();
    let counters = counters(&record, def);

    StatusResponse {
        run_id: record.run_id,
        status: record.status,
        // The flag stays stored when a paused run ends; a finished run is not held.
        paused: record.paused && !record.status.is_terminal(),
        title: record.title,
        from_run: record.from_run,
        reused_nodes,
        nodes,
        node_errors,
        node_results,
        result: record.result,
        result_error: record.result_error,
        created_at: record.created_at,
        updated_at: record.updated_at,
        phases,
        usage,
        node_details,
        details_truncated,
        budget: None,
        counters,
        loop_ends: record.loop_ends,
        acceptance: record.acceptance,
    }
}

/// The record's [`Counters`]; `None` when all are 0. Without the definition no
/// loop node is known, so `loop_repeats` is 0. Pure.
fn counters(record: &WorkflowRunRecord, def: Option<&WorkflowDef>) -> Option<Counters> {
    let nodes = def.into_iter().flat_map(|def| &def.nodes);
    let mut counters = Counters {
        loop_repeats: nodes
            .filter(|(_, node)| node.loop_spec.is_some())
            .map(|(id, _)| crate::dag::last_pass(record, id))
            .sum(),
        ..Counters::default()
    };
    for cp in record.nodes.values() {
        counters.refires += cp.retries;
        counters.corrections += cp.corrections;
        counters.transient_retries += cp.transient_retries;
    }
    (counters != Counters::default()).then_some(counters)
}

/// One attempt's usage from its live read: nothing counted and incomplete when
/// there is none. A running attempt's read is incomplete until its turns settle,
/// which keeps the run's total a lower bound. Pure.
fn attempt_usage(live: Option<&LiveNode>) -> Usage {
    live.and_then(|live| live.usage.as_ref())
        .map(Usage::from_metrics)
        .unwrap_or_default()
}

/// The run's stored total plus the live usage of each sent attempt that has not
/// ended (a refired node's old attempt counts until the tick replaces it). Pure.
fn run_usage(record: &WorkflowRunRecord, live: &BTreeMap<String, LiveNode>) -> Usage {
    let mut total = record.usage.clone();
    for (uid, cp) in &record.nodes {
        if !cp.state.has_ended() && cp.was_sent() && cp.session_id.is_some() {
            total.add(&attempt_usage(live.get(uid)));
        }
    }
    total
}

/// `harness::metrics {session_id, subtree, omit_traces}` → usage (totals without
/// `by_model`, plus `complete`), the node session's `context.model`, and the
/// latest `context.timestamp` over the whole tree. Pure.
fn parse_metrics(resp: &Value, sid: &str) -> LiveNode {
    let rows = resp["by_session"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let usage = resp["totals"].as_object().map(|totals| {
        let mut usage = totals.clone();
        usage.remove("by_model");
        usage.insert("complete".into(), resp["complete"].clone());
        Value::Object(usage)
    });
    LiveNode {
        model: rows
            .iter()
            .find(|row| row["session_id"] == sid)
            .and_then(|row| row["context"]["model"].as_str())
            .map(str::to_string),
        last_generate_at: rows
            .iter()
            .filter_map(|row| row["context"]["timestamp"].as_i64())
            .max(),
        usage,
        ..Default::default()
    }
}

/// `harness::status` → (turn status, observing); both `None` for an unknown
/// session (`null`). An older harness's `expects_wake` reads as `observing`. Pure.
fn parse_harness_status(resp: &Value) -> (Option<String>, Option<bool>) {
    (
        resp["status"].as_str().map(str::to_string),
        crate::reconcile::observing_flag(resp),
    )
}

// ---------------------------------------------------------------------------
// Live reads
// ---------------------------------------------------------------------------

/// A node session to read live: (uid, session_id, running).
pub(crate) type LiveTarget = (String, String, bool);

fn live_targets(record: &WorkflowRunRecord, def: Option<&WorkflowDef>) -> Vec<LiveTarget> {
    let nodes = node_states(record, def);
    detail_uids(&nodes)
        .0
        .into_iter()
        .filter_map(|uid| {
            let cp = record.nodes.get(uid)?;
            // Only a send that reached the harness stamps `pending_at`; a refused one made no session.
            Some((
                uid.clone(),
                cp.pending_at.and(cp.session_id.clone())?,
                cp.state == NodeState::Running,
            ))
        })
        .collect()
}

async fn fetch_one(iii: &iii_sdk::IIIClient, sid: &str, running: bool) -> LiveNode {
    let call = |function_id: &str, payload: Value| {
        iii.call(iii_sdk::CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(LIVE_TIMEOUT_MS),
        })
    };
    let metrics = call(
        "harness::metrics",
        json!({ "session_id": sid, "subtree": true, "omit_traces": true }),
    );
    let status = async {
        if running {
            call("harness::status", json!({ "session_id": sid }))
                .await
                .ok()
        } else {
            None
        }
    };
    let (metrics, status) = tokio::join!(metrics, status);
    let mut live = metrics
        .map(|resp| parse_metrics(&resp, sid))
        .unwrap_or_default();
    if let Some(resp) = status {
        (live.harness_status, live.observing) = parse_harness_status(&resp);
    }
    live
}

/// Live reads for `targets`, [`LIVE_CONCURRENCY`] at a time. A failed read leaves
/// its fields out; nothing is persisted.
async fn fetch_live(deps: &Deps, targets: Vec<LiveTarget>) -> BTreeMap<String, LiveNode> {
    let mut live = BTreeMap::new();
    for chunk in targets.chunks(LIVE_CONCURRENCY) {
        let mut set = tokio::task::JoinSet::new();
        for (uid, sid, running) in chunk.iter().cloned() {
            let iii = deps.iii.clone();
            set.spawn(async move { (uid, fetch_one(&iii, &sid, running).await) });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((uid, node)) = joined {
                live.insert(uid, node);
            }
        }
    }
    live
}

/// Copies the held calls of each running `(uid, session_id)` into its live entry;
/// `holds` `None` (a failed read) adds nothing. Pure.
fn add_holds(
    live: &mut BTreeMap<String, LiveNode>,
    running: Vec<(String, String)>,
    holds: Option<&Holds>,
) {
    for (uid, sid) in running {
        if let Some(calls) = holds.and_then(|h| h.get(&sid)) {
            live.entry(uid).or_default().pending_calls = calls.clone();
        }
    }
}

/// Adds the usage of ended attempts' sessions to the run's total, read as
/// `node_details` reads it; a failed read leaves the total incomplete.
pub(crate) async fn record_usage(
    deps: &Deps,
    record: &mut WorkflowRunRecord,
    ended: Vec<LiveTarget>,
) {
    if ended.is_empty() {
        return;
    }
    let uids: Vec<String> = ended.iter().map(|(uid, ..)| uid.clone()).collect();
    let live = fetch_live(deps, ended).await;
    for uid in &uids {
        record.usage.add(&attempt_usage(live.get(uid)));
    }
}

// ---------------------------------------------------------------------------
// Handler
// ---------------------------------------------------------------------------

pub async fn handle(
    deps: &Deps,
    req: StatusRequest,
) -> Result<Option<StatusResponse>, WorkflowError> {
    let Some(record) = state::get_run(&deps.iii, &req.run_id).await? else {
        return Ok(None);
    };
    // A missing definition (the GC window: `delete_run` drops it before the run) falls
    // back to the checkpoints; a read error propagates, as for `get_run`.
    let def = state::get_def(&deps.iii, &req.run_id).await?;
    let live = if req.details {
        let targets = live_targets(&record, def.as_ref());
        let running: Vec<(String, String)> = targets
            .iter()
            .filter(|(.., running)| *running)
            .map(|(uid, sid, _)| (uid.clone(), sid.clone()))
            .collect();
        // One approval-hold read per request, alongside the harness reads.
        let holds = async {
            if running.is_empty() {
                None
            } else {
                holds::fetch(&deps.iii, LIVE_TIMEOUT_MS).await
            }
        };
        let (mut live, holds) = tokio::join!(fetch_live(deps, targets), holds);
        add_holds(&mut live, running, holds.as_ref());
        live
    } else {
        BTreeMap::new()
    };
    let budget = match &record.budget {
        Some(budget) => Some(crate::budget::status(
            budget,
            crate::budget::read(deps, &record).await,
        )),
        None => None,
    };
    // Read after the live reads, so elapsed is as of the reply.
    let mut status = build_status(record, def.as_ref(), &live, req.details, deps.now_ms());
    status.budget = budget;
    Ok(Some(status))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::NodeCheckpoint;
    use serde_json::json;

    fn response(nodes: BTreeMap<String, NodeState>) -> StatusResponse {
        StatusResponse {
            run_id: "r_xyz".to_string(),
            status: RunStatus::Running,
            paused: false,
            title: Some("Writing tests".to_string()),
            from_run: None,
            reused_nodes: Vec::new(),
            nodes,
            node_errors: BTreeMap::new(),
            node_results: BTreeMap::new(),
            result: None,
            result_error: None,
            created_at: 1,
            updated_at: 2,
            phases: BTreeMap::new(),
            usage: Usage::default(),
            node_details: BTreeMap::new(),
            details_truncated: false,
            budget: None,
            loop_ends: Vec::new(),
            acceptance: None,
            counters: None,
        }
    }

    #[test]
    fn status_response_serde_round_trip() {
        let mut nodes = BTreeMap::new();
        nodes.insert("plan".to_string(), NodeState::Done);
        nodes.insert("read".to_string(), NodeState::Running);

        let mut resp = response(nodes);
        resp.status = RunStatus::AwaitingNodes;
        resp.node_errors
            .insert("read".to_string(), "boom".to_string());
        resp.node_results.insert(
            "plan".to_string(),
            "workflow_node_result/r_abc123/plan".to_string(),
        );
        resp.result = Some(json!({"summary": "hello"}));
        resp.result_error = Some("node 'read': boom".to_string());
        resp.phases.insert(
            "code".to_string(),
            PhaseCounts {
                total: 2,
                done: 1,
                failed: 0,
                cancelled: 0,
                running: 1,
                skipped: 0,
            },
        );
        resp.node_details.insert(
            "read".to_string(),
            NodeDetail {
                state: NodeState::Running,
                label: Some("Read".to_string()),
                usage: Some(json!({"turns": 3, "complete": true})),
                waiting_approval: true,
                pending_calls: vec![PendingCall {
                    session_id: "wf_r_xyz_read@r0".to_string(),
                    function_call_id: "c1".to_string(),
                    function_id: "shell::run".to_string(),
                    pending_at: 7,
                }],
                ..Default::default()
            },
        );
        resp.node_details.insert(
            "plan".to_string(),
            NodeDetail {
                state: NodeState::Done,
                reused: true,
                ..Default::default()
            },
        );
        resp.details_truncated = true;
        resp.paused = true;
        resp.from_run = Some("r_src".to_string());
        resp.reused_nodes = vec!["plan".to_string()];
        resp.budget = Some(crate::budget::BudgetStatus {
            objective: None,
            max_total_tokens: Some(1000),
            max_cost_usd: None,
            tokens: None,
            cost_usd: None,
            stranded: None,
            max_parallel: None,
            open: None,
        });

        let serialized = serde_json::to_string(&resp).expect("serialize StatusResponse");
        let decoded: StatusResponse =
            serde_json::from_str(&serialized).expect("deserialize StatusResponse");

        assert_eq!(decoded.run_id, resp.run_id);
        assert_eq!(decoded.status, resp.status);
        assert_eq!(decoded.nodes, resp.nodes);
        assert_eq!(decoded.node_errors, resp.node_errors);
        assert_eq!(decoded.node_results, resp.node_results);
        assert_eq!(decoded.result, resp.result);
        assert_eq!(decoded.result_error, resp.result_error);
        assert_eq!((decoded.created_at, decoded.updated_at), (1, 2));
        assert_eq!(decoded.phases, resp.phases);
        assert_eq!(decoded.node_details, resp.node_details);
        assert!(decoded.details_truncated);
        assert_eq!(decoded.budget, resp.budget);
        // Every wave-3 field serializes beside the others (MOT-6023, 6022, 6013, 6010).
        assert!(decoded.paused);
        assert_eq!(decoded.from_run.as_deref(), Some("r_src"));
        assert_eq!(decoded.reused_nodes, ["plan"]);
        let out = serde_json::to_value(&resp).unwrap();
        for key in ["budget", "paused", "from_run", "reused_nodes"] {
            assert!(out.get(key).is_some(), "{key}: {out}");
        }
        assert_eq!(out["node_details"]["plan"]["reused"], json!(true));
        assert_eq!(out["node_details"]["read"]["waiting_approval"], json!(true));
        assert_eq!(
            out["node_details"]["read"]["pending_calls"][0]["function_call_id"],
            json!("c1")
        );
    }

    #[test]
    fn status_response_omits_empty_diagnostics() {
        let serialized = serde_json::to_value(response(BTreeMap::new())).expect("serialize");
        for key in [
            "result",
            "result_error",
            "node_results",
            "node_errors",
            "phases",
            "node_details",
            "details_truncated",
            "from_run",
            "reused_nodes",
            "budget",
            "paused",
            "counters",
        ] {
            assert!(serialized.get(key).is_none(), "{key} omitted when empty");
        }
        assert_eq!(serialized["created_at"], json!(1));
        assert_eq!(serialized["updated_at"], json!(2));
    }

    #[test]
    fn counters_sum_the_records_retries_and_repeats_and_are_absent_when_zero() {
        // `v` loops over `w`; `x` stands alone.
        let def: WorkflowDef = serde_json::from_value(json!({
            "nodes": {
                "w": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
                "v": {"agent": {"model": "m"}, "input": {"from": "node:w"}, "depends_on": ["w"],
                      "loop": {"body": ["w"], "while": {"field": "verdict", "equals": "reject"},
                               "max_repeats": 3}},
                "x": {"agent": {"model": "m"}, "input": {"from": "run_input"}}
            },
            "output": {"from": "node:v"}
        }))
        .expect("def");
        let first_pass = record(json!({"w": {"state": "done"}, "v": {"state": "running"}}));
        let quiet = build_status(first_pass, Some(&def), &BTreeMap::new(), false, 100);
        assert_eq!(quiet.counters, None);
        assert!(
            serde_json::to_value(&quiet)
                .unwrap()
                .get("counters")
                .is_none()
        );

        // Two passes after the first; refires on a pass and on `x`; a correction
        // and a transient retry.
        let rec = record(json!({
            "w": {"state": "done"},
            "v": {"state": "done", "corrections": 1},
            "w#it1": {"state": "done", "retries": 1, "transient_retries": 1},
            "v#it1": {"state": "done"},
            "w#it2": {"state": "running"},
            "v#it2": {"state": "pending"},
            "x": {"state": "running", "retries": 2}
        }));
        let resp = build_status(rec, Some(&def), &BTreeMap::new(), false, 100);
        assert_eq!(
            serde_json::to_value(&resp).unwrap()["counters"],
            json!({"loop_repeats": 2, "refires": 3, "corrections": 1, "transient_retries": 1})
        );
    }

    /// `plan` → fanout `read` over it → `sum`; `plan` and `read` in phase `code`.
    fn def() -> WorkflowDef {
        serde_json::from_value(json!({
            "nodes": {
                "plan": {"agent": {"model": "m"}, "label": "Plan", "phase": "code",
                         "input": {"from": "run_input"}},
                "read": {"agent": {"profile": "reader", "model": "m"}, "phase": "code",
                         "input": {"from": "fanout_item"}, "depends_on": ["plan"],
                         "fanout": {"over": "node:plan.items"}},
                "sum": {"agent": {"model": "m"}, "input": {"from": "node:read"},
                        "depends_on": ["read"]}
            },
            "output": {"from": "node:sum"}
        }))
        .expect("def")
    }

    fn record(nodes: Value) -> WorkflowRunRecord {
        serde_json::from_value(json!({
            "run_id": "r_1", "step": 1, "status": "awaiting_nodes", "def_ref": "r_1",
            "input": {}, "nodes": nodes, "created_at": 1, "updated_at": 2
        }))
        .expect("record")
    }

    fn states(resp: &StatusResponse) -> Vec<(&str, NodeState)> {
        resp.nodes.iter().map(|(k, v)| (k.as_str(), *v)).collect()
    }

    #[test]
    fn build_status_lists_unstarted_nodes_as_pending() {
        let rec = record(json!({"plan": {"state": "running", "session_id": "s"}}));
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), false, 100);
        assert_eq!(
            states(&resp),
            vec![
                ("plan", NodeState::Running),
                ("read", NodeState::Pending),
                ("sum", NodeState::Pending)
            ]
        );
        assert_eq!((resp.created_at, resp.updated_at), (1, 2));
        assert!(!resp.paused);

        let mut rec = record(json!({}));
        rec.paused = true;
        let resp = build_status(rec.clone(), Some(&def()), &BTreeMap::new(), false, 100);
        assert_eq!(serde_json::to_value(&resp).unwrap()["paused"], json!(true));

        rec.status = RunStatus::Completed;
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), false, 100);
        assert!(!resp.paused, "a run that ended while paused is not held");
    }

    #[test]
    fn build_status_empty_expanded_fanout_is_not_pending() {
        let mut rec = record(json!({"plan": {"state": "done"}}));
        rec.fanout_src.insert("read".into(), vec![]);
        let resp = build_status(rec.clone(), Some(&def()), &BTreeMap::new(), false, 100);
        assert_eq!(
            states(&resp),
            vec![("plan", NodeState::Done), ("sum", NodeState::Pending)]
        );

        // Expanded items replace the base id.
        rec.fanout_src
            .insert("read".into(), vec![json!(1), json!(2)]);
        rec.nodes.insert("read#0".into(), NodeCheckpoint::default());
        rec.nodes.insert("read#1".into(), NodeCheckpoint::default());
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), false, 100);
        assert!(!resp.nodes.contains_key("read"));
        assert_eq!(resp.nodes["read#1"], NodeState::Pending);
    }

    #[test]
    fn build_status_counts_phases() {
        let mut rec = record(json!({
            "plan": {"state": "done"},
            "read#0": {"state": "running"},
            "read#1": {"state": "cancelled"},
            "read#2": {"state": "pending"}
        }));
        rec.fanout_src
            .insert("read".into(), vec![json!(0), json!(1), json!(2)]);
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), false, 100);
        assert_eq!(resp.phases.len(), 1, "sum has no phase: {:?}", resp.phases);
        assert_eq!(
            resp.phases["code"],
            PhaseCounts {
                total: 4,
                done: 1,
                failed: 1,
                cancelled: 1,
                running: 1,
                skipped: 0
            }
        );
    }

    #[test]
    fn a_skipped_node_is_its_own_state_and_ranks_last_in_details() {
        let mut rec = record(json!({
            "plan": {"state": "done", "result_ref": "r_1/plan"},
            "read": {"state": "skipped"},
            "sum": {"state": "skipped"}
        }));
        rec.fanout_src.insert("read".into(), vec![]);
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), true, 100);
        assert_eq!(
            states(&resp),
            vec![
                ("plan", NodeState::Done),
                ("read", NodeState::Skipped),
                ("sum", NodeState::Skipped)
            ]
        );
        assert_eq!(
            serde_json::to_value(&resp).unwrap()["nodes"]["sum"],
            "skipped"
        );
        assert_eq!(
            resp.phases["code"],
            PhaseCounts {
                total: 2,
                done: 1,
                skipped: 1,
                ..Default::default()
            }
        );
        assert!(resp.node_errors.is_empty(), "{:?}", resp.node_errors);
        assert_eq!(resp.node_details["sum"].state, NodeState::Skipped);
        // A stored phase count from before `skipped` still reads.
        let old: PhaseCounts = serde_json::from_value(
            json!({"total": 1, "done": 1, "failed": 0, "cancelled": 0, "running": 0}),
        )
        .unwrap();
        assert_eq!(old.skipped, 0);

        let nodes = BTreeMap::from([
            ("a".to_string(), NodeState::Skipped),
            ("b".to_string(), NodeState::Done),
            ("c".to_string(), NodeState::Pending),
        ]);
        assert_eq!(detail_uids(&nodes).0, ["c", "b", "a"]);
    }

    #[test]
    fn status_lists_each_pass_uid_and_counts_its_phase() {
        let mut rec = record(json!({
            "plan": {"state": "done", "result_ref": "r_1/plan"},
            "plan#it1": {"state": "failed", "result_error": "boom"},
            "plan#it2": {"state": "running", "session_id": "wf_r_1_plan#it2@r0"}
        }));
        rec.fanout_src.insert("read".into(), vec![]);
        let resp = build_status(rec, Some(&def()), &BTreeMap::new(), true, 100);
        assert_eq!(
            states(&resp),
            vec![
                ("plan", NodeState::Done),
                ("plan#it1", NodeState::Failed),
                ("plan#it2", NodeState::Running),
                ("sum", NodeState::Pending)
            ]
        );
        assert_eq!(
            resp.phases["code"],
            PhaseCounts {
                total: 3,
                done: 1,
                failed: 1,
                cancelled: 0,
                running: 1,
                skipped: 0
            }
        );
        assert_eq!(resp.node_errors["plan#it1"], "boom");
        assert_eq!(resp.node_results["plan"], "r_1/plan");
        let pass = &resp.node_details["plan#it2"];
        assert_eq!(pass.label.as_deref(), Some("Plan"));
        assert_eq!(pass.phase.as_deref(), Some("code"));
        assert_eq!(pass.model.as_deref(), Some("m"));
        assert_eq!(pass.session_id.as_deref(), Some("wf_r_1_plan#it2@r0"));
    }

    #[test]
    fn build_status_details_only_when_asked() {
        let rec = record(json!({
            "plan": {"state": "done", "session_id": "wf_r_1_plan@r0", "pending_at": 5,
                     "finished_at": 9, "result_ref": "r_1/plan"}
        }));
        let live = BTreeMap::from([(
            "plan".to_string(),
            LiveNode {
                usage: Some(json!({"turns": 2})),
                ..Default::default()
            },
        )]);
        let resp = build_status(rec.clone(), Some(&def()), &live, false, 100);
        assert!(resp.node_details.is_empty());
        assert!(
            serde_json::to_value(&resp)
                .unwrap()
                .get("node_details")
                .is_none()
        );

        let resp = build_status(rec, Some(&def()), &live, true, 100);
        assert_eq!(
            resp.node_details["plan"],
            NodeDetail {
                state: NodeState::Done,
                label: Some("Plan".into()),
                phase: Some("code".into()),
                model: Some("m".into()),
                session_id: Some("wf_r_1_plan@r0".into()),
                attempt: Some(0),
                started_at: Some(5),
                finished_at: Some(9),
                // Once finished, `now` is ignored.
                elapsed_ms: Some(4),
                usage: Some(json!({"turns": 2})),
                ..Default::default()
            }
        );
        // Unstarted: state, label, phase from the definition; nothing live.
        let sum = &resp.node_details["sum"];
        assert_eq!(sum.state, NodeState::Pending);
        assert_eq!((sum.session_id.as_ref(), sum.attempt), (None, None));
        assert!(!resp.details_truncated);
    }

    #[test]
    fn a_running_node_with_held_calls_is_waiting_approval() {
        let rec = record(json!({
            "plan": {"state": "running", "session_id": "wf_r_1_plan@r0", "pending_at": 5},
            "read#0": {"state": "done", "session_id": "wf_r_1_read#0@r0", "pending_at": 5},
            "read#1": {"state": "running", "session_id": "wf_r_1_read#1@r0", "pending_at": 5}
        }));
        let call = PendingCall {
            session_id: "sub".into(),
            function_call_id: "c1".into(),
            function_id: "shell::run".into(),
            pending_at: 7,
        };
        let held = LiveNode {
            pending_calls: vec![call],
            ..Default::default()
        };
        // A stale hold on a node that is no longer running is not shown.
        let live = BTreeMap::from([("plan".into(), held.clone()), ("read#0".into(), held)]);
        let resp = serde_json::to_value(build_status(rec, Some(&def()), &live, true, 9)).unwrap();
        let details = &resp["node_details"];
        assert_eq!(details["plan"]["waiting_approval"], true);
        assert_eq!(
            details["plan"]["pending_calls"],
            json!([{"session_id": "sub", "function_call_id": "c1",
                    "function_id": "shell::run", "pending_at": 7}])
        );
        for uid in ["read#0", "read#1"] {
            assert!(details[uid].get("waiting_approval").is_none(), "{uid}");
            assert!(details[uid].get("pending_calls").is_none(), "{uid}");
        }
    }

    #[test]
    fn add_holds_copies_a_running_sessions_calls_into_its_live_entry() {
        let holds = holds::index(&[json!({
            "session_id": "sub", "function_call_id": "c1", "function_id": "shell::run",
            "pending_at": 7, "session_metadata": {"parent_session_id": "wf_r_1_plan@r0"}
        })]);
        let running = || {
            vec![
                ("plan".to_string(), "wf_r_1_plan@r0".to_string()),
                ("read#1".to_string(), "wf_r_1_read#1@r0".to_string()),
            ]
        };
        let read = LiveNode {
            model: Some("m".into()),
            ..Default::default()
        };
        let mut live = BTreeMap::from([("plan".to_string(), read.clone())]);
        add_holds(&mut live, running(), Some(&holds));
        // The harness read stays; a node with no hold gets no entry.
        assert_eq!(live["plan"].model.as_deref(), Some("m"));
        assert_eq!(live["plan"].pending_calls, holds["sub"]);
        assert!(!live.contains_key("read#1"));

        // A failed read adds nothing.
        let mut live = BTreeMap::from([("plan".to_string(), read.clone())]);
        add_holds(&mut live, running(), None);
        assert_eq!(live, BTreeMap::from([("plan".to_string(), read)]));
    }

    #[test]
    fn run_usage_adds_attempts_still_in_flight_to_the_stored_total() {
        let mut rec = record(json!({
            "plan": {"state": "done", "session_id": "wf_r_1_plan@r1", "pending_at": 5, "retries": 1},
            "read#0": {"state": "running", "session_id": "wf_r_1_read#0@r0", "pending_at": 7},
            // Refired, waiting for a slot: the old attempt still counts live.
            "read#1": {"state": "pending", "session_id": "wf_r_1_read#1@r0", "pending_at": 6, "retries": 1},
            "read#2": {"state": "pending", "session_id": "wf_r_1_read#2@r0"}
        }));
        // A record from before the total existed reads incomplete.
        assert!(
            !build_status(rec.clone(), None, &BTreeMap::new(), false, 9)
                .usage
                .complete
        );
        rec.usage = Usage {
            input_tokens: Some(100),
            cost_usd: Some(1.0),
            complete: true,
            ..Default::default()
        };
        let live = |usage: Value| LiveNode {
            usage: Some(usage),
            ..Default::default()
        };
        let mut reads = BTreeMap::from([
            // Ended: already in the stored total.
            (
                "plan".to_string(),
                live(json!({"input_tokens": 1_000, "complete": true})),
            ),
            // Reads of running attempts are partial snapshots: the total is a bound.
            (
                "read#0".to_string(),
                live(
                    json!({"input_tokens": 5, "cost_usd": 0.5, "complete": false,
                            "unreported_generations": 1}),
                ),
            ),
            (
                "read#1".to_string(),
                live(json!({"input_tokens": 2, "complete": false})),
            ),
        ]);
        let usage = build_status(rec.clone(), None, &reads, true, 9).usage;
        assert_eq!(
            (usage.input_tokens, usage.cost_usd, usage.complete),
            (Some(107), Some(1.5), false)
        );
        assert_eq!(
            serde_json::to_value(&usage).unwrap()["output_tokens"],
            Value::Null
        );
        // Running attempts whose turns have settled leave the total complete.
        let settled = [
            ("read#0", json!({"input_tokens": 5, "complete": true})),
            ("read#1", json!({"input_tokens": 2, "complete": true})),
        ];
        for (uid, usage) in settled {
            reads.insert(uid.to_string(), live(usage));
        }
        let usage = build_status(rec.clone(), None, &reads, true, 9).usage;
        assert_eq!((usage.input_tokens, usage.complete), (Some(107), true));

        // A send that failed after it went out may have started a turn: with no
        // read of it the total is a bound.
        let mut unsure = rec.clone();
        unsure.nodes.insert(
            "read#3".into(),
            serde_json::from_value(json!({"state": "pending", "session_id": "wf_r_1_read#3@r0",
                "sent_at": 8, "send_failed_at": 8, "result_error": "send failed: timeout"}))
            .unwrap(),
        );
        assert!(!build_status(unsure, None, &reads, true, 9).usage.complete);

        // An attempt in flight without a read (no details, or the read failed).
        reads.remove("read#1");
        let usage = build_status(rec.clone(), None, &reads, true, 9).usage;
        assert_eq!((usage.input_tokens, usage.complete), (Some(105), false));
        let usage = build_status(rec, None, &BTreeMap::new(), false, 9).usage;
        assert_eq!((usage.input_tokens, usage.complete), (Some(100), false));
    }

    #[test]
    fn an_attempt_counts_its_read_as_it_is() {
        let read = |usage: Value| LiveNode {
            usage: Some(usage),
            ..Default::default()
        };
        let done = read(json!({"input_tokens": 3, "cost_usd": 0.5, "complete": true}));
        let usage = attempt_usage(Some(&done));
        assert_eq!(
            (usage.input_tokens, usage.cost_usd, usage.complete),
            (Some(3), Some(0.5), true)
        );
        // A generation without usage, or a read the harness calls partial (an
        // unsettled turn or a session it failed to read), is a bound.
        let cut = read(json!({"input_tokens": 3, "complete": true, "unreported_generations": 1}));
        assert!(!attempt_usage(Some(&cut)).complete);
        let partial = read(json!({"input_tokens": 3, "complete": false}));
        assert!(!attempt_usage(Some(&partial)).complete);
        assert!(!attempt_usage(None).complete);
    }

    #[test]
    fn reused_nodes_are_marked_and_add_no_usage() {
        let mut rec = record(json!({
            "plan": {"state": "done", "result_ref": "r_1/plan", "finished_at": 1, "reused": true},
            "read#0": {"state": "running", "session_id": "wf_r_1_read#0@r0", "pending_at": 7}
        }));
        rec.from_run = Some("r_0".into());
        rec.usage = Usage {
            input_tokens: Some(10),
            complete: true,
            ..Default::default()
        };
        assert_eq!(
            live_targets(&rec, Some(&def())),
            [("read#0".to_string(), "wf_r_1_read#0@r0".to_string(), true)]
        );
        let reads = BTreeMap::from([(
            "read#0".to_string(),
            LiveNode {
                usage: Some(json!({"input_tokens": 5, "complete": true})),
                ..Default::default()
            },
        )]);
        let resp = build_status(rec, Some(&def()), &reads, true, 9);
        assert_eq!(resp.from_run.as_deref(), Some("r_0"));
        assert_eq!(resp.reused_nodes, ["plan"]);
        assert!(resp.node_details["plan"].reused);
        assert!(!resp.node_details["read#0"].reused);
        assert_eq!(
            (resp.usage.input_tokens, resp.usage.complete),
            (Some(15), true)
        );
        let out = serde_json::to_value(&resp).unwrap();
        assert_eq!(out["reused_nodes"], json!(["plan"]));
        assert!(
            out["node_details"]["read#0"].get("reused").is_none(),
            "{out}"
        );
    }

    /// A definition of `(id, depends_on)` nodes.
    fn deps_def(nodes: &[(&str, &[&str])]) -> WorkflowDef {
        WorkflowDef {
            version: 1,
            nodes: nodes
                .iter()
                .map(|(id, deps)| {
                    let node = NodeDef {
                        depends_on: deps.iter().map(|d| d.to_string()).collect(),
                        ..Default::default()
                    };
                    (id.to_string(), node)
                })
                .collect(),
            output: crate::types::OutputRef {
                from: nodes[0].0.into(),
            },
            default_functions: None,
            max_concurrency: None,
            accept: None,
        }
    }

    #[test]
    fn node_depths_count_the_longest_path_from_a_source() {
        // work ⇄ verify (a loop), then plan → map (a fanout) → critic (also reads
        // verify) → a_report, as `add_read_dependencies` stores them.
        let def = deps_def(&[
            ("work", &[]),
            ("verify", &["work"]),
            ("plan", &["verify"]),
            ("map", &["plan"]),
            ("critic", &["map", "verify"]),
            ("a_report", &["critic"]),
        ]);
        assert_eq!(
            node_depths(&def),
            BTreeMap::from([
                ("work", 0),
                ("verify", 1),
                ("plan", 2),
                ("map", 3),
                ("critic", 4),
                ("a_report", 5)
            ])
        );
    }

    #[test]
    fn node_depths_survive_a_cycle_and_a_missing_node() {
        let def = deps_def(&[("a", &["b"]), ("b", &["a"]), ("c", &["gone"])]);
        let depths = node_depths(&def);
        assert_eq!(depths.keys().copied().collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(depths["c"], 1);
    }

    #[test]
    fn node_depths_walk_a_chain_as_long_as_the_node_cap_on_a_small_stack() {
        let n = 10_000; // the node cap `workflow::start` enforces
        // n00000 → n00001 → … → n09999: the first key walked is the deep end.
        let mut def = deps_def(&[(&format!("n{:05}", n - 1), &[])]);
        for i in 0..n - 1 {
            let node = NodeDef {
                depends_on: vec![format!("n{:05}", i + 1)],
                ..Default::default()
            };
            def.nodes.insert(format!("n{i:05}"), node);
        }
        let deepest = std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(move || node_depths(&def)["n00000"])
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(deepest as usize, n - 1);
    }

    #[test]
    fn node_details_carry_the_depth_of_their_definition_node() {
        let mut rec = record(json!({
            "plan": {"state": "done"},
            "plan#it1": {"state": "running", "session_id": "s"},
            "read#0": {"state": "pending"}
        }));
        rec.fanout_src.insert("read".into(), vec![json!(0)]);
        let resp = build_status(rec.clone(), Some(&def()), &BTreeMap::new(), true, 100);
        let depth = |uid: &str| resp.node_details[uid].depth;
        assert_eq!(
            [
                depth("plan"),
                depth("plan#it1"),
                depth("read#0"),
                depth("sum")
            ],
            [0, 0, 1, 2]
        );
        assert_eq!(
            serde_json::to_value(&resp.node_details["sum"]).unwrap()["depth"],
            json!(2)
        );
        // Without the definition every node reads 0.
        let resp = build_status(rec, None, &BTreeMap::new(), true, 100);
        assert!(resp.node_details.values().all(|d| d.depth == 0));
    }

    #[test]
    fn a_node_waiting_for_its_transient_retry_runs_without_an_error() {
        let rec = record(json!({
            "plan": {"state": "running", "session_id": "wf_r_1_plan@r0", "pending_at": 5,
                     "transient_retries": 1, "retry_at": 60_005}
        }));
        let live = BTreeMap::from([(
            "plan".to_string(),
            LiveNode {
                harness_status: Some("failed".into()),
                ..Default::default()
            },
        )]);
        let resp = build_status(rec, Some(&def()), &live, true, 100);
        assert_eq!(resp.nodes["plan"], NodeState::Running);
        assert_eq!(resp.phases["code"].running, 1);
        assert!(resp.node_errors.is_empty(), "{:?}", resp.node_errors);
        let plan = &resp.node_details["plan"];
        assert_eq!(plan.retry_at, Some(60_005));
        assert_eq!(plan.harness_status.as_deref(), Some("failed"));
    }

    #[test]
    fn elapsed_ms_runs_to_now_until_the_node_ends() {
        let rec = record(json!({
            "run": {"state": "running", "session_id": "wf_r_1_run@r0", "pending_at": 40},
            "skew": {"state": "running", "session_id": "wf_r_1_skew@r0", "pending_at": 500},
            "unsent": {"state": "pending"},
            "refired": {"state": "pending", "session_id": "wf_r_1_refired@r0", "pending_at": 10, "retries": 1}
        }));
        let resp = build_status(rec, None, &BTreeMap::new(), true, 100);
        assert_eq!(resp.node_details["run"].elapsed_ms, Some(60));
        // A send stamped after `now` (clock skew) reads 0, never negative.
        assert_eq!(resp.node_details["skew"].elapsed_ms, Some(0));
        assert_eq!(resp.node_details["unsent"].elapsed_ms, None);
        // A refire waiting for a slot has not started its new attempt.
        assert_eq!(resp.node_details["refired"].elapsed_ms, None);
    }

    #[test]
    fn build_status_truncates_details_running_first() {
        let mut nodes = serde_json::Map::new();
        for i in 0..MAX_DETAIL_NODES {
            nodes.insert(format!("d{i:03}"), json!({"state": "done"}));
        }
        nodes.insert("z_run".into(), json!({"state": "running"}));
        nodes.insert("y_fail".into(), json!({"state": "failed"}));
        let resp = build_status(
            record(Value::Object(nodes)),
            None,
            &BTreeMap::new(),
            true,
            100,
        );
        assert!(resp.details_truncated);
        assert_eq!(resp.node_details.len(), MAX_DETAIL_NODES);
        assert!(resp.node_details.contains_key("z_run"));
        assert!(resp.node_details.contains_key("y_fail"));
        // Two non-done nodes took two of the slots; the last done uids were cut.
        assert!(!resp.node_details.contains_key("d099"));
        assert!(!resp.node_details.contains_key("d098"));
        assert!(resp.node_details.contains_key("d097"));
    }

    #[test]
    fn details_keep_loop_passes_in_number_order_when_truncated() {
        let mut nodes = serde_json::Map::new();
        for k in 0..=MAX_DETAIL_NODES {
            nodes.insert(
                crate::ids::iter_uid("v", k as u32),
                json!({"state": "done"}),
            );
        }
        let states = node_states(&record(Value::Object(nodes)), None);
        let (uids, truncated) = detail_uids(&states);
        assert!(truncated);
        assert_eq!(uids[..3], ["v", "v#it1", "v#it2"]);
        assert_eq!(uids[10], "v#it10");
        assert_eq!(
            uids.last().unwrap().as_str(),
            "v#it99",
            "the newest pass is cut"
        );
    }

    #[test]
    fn an_unexpanded_pass_of_a_body_fanout_is_listed_pending() {
        let def: WorkflowDef = serde_json::from_value(json!({
            "nodes": {
                "find": {"agent": {"model": "m"}, "input": {"from": "fanout_item"},
                         "fanout": {"items": ["a", "b"]}},
                "v": {"agent": {"model": "m", "output": {"type": "json"}},
                      "input": {"from": "node:find"}, "depends_on": ["find"],
                      "loop": {"body": ["find"], "while": {"field": "again", "is": true},
                               "max_repeats": 3}}
            },
            "output": {"from": "node:v"}
        }))
        .expect("def");
        let mut rec = record(json!({
            "find#0": {"state": "done"}, "find#1": {"state": "done"}, "v": {"state": "done"},
            "find#it1#10": {"state": "done"}, "find#it1#2": {"state": "done"},
            "v#it1": {"state": "done"}, "v#it2": {"state": "pending"}
        }));
        rec.fanout_src
            .insert("find".into(), vec![json!("a"), json!("b")]);
        rec.fanout_src.insert("find#it1".into(), vec![json!(0); 11]);
        let states = node_states(&rec, Some(&def));
        assert_eq!(states.get("find#it2"), Some(&NodeState::Pending));
        assert!(!states.contains_key("find") && !states.contains_key("find#it1"));
        let (uids, _) = detail_uids(&states);
        assert_eq!(
            uids,
            [
                "find#it2",
                "v#it2",
                "find#0",
                "find#1",
                "find#it1#2",
                "find#it1#10",
                "v",
                "v#it1"
            ]
        );
    }

    #[test]
    fn build_status_without_def_falls_back_to_checkpoints() {
        let rec = record(json!({
            "plan": {"state": "failed", "result_error": "boom"},
            "read#0": {"state": "running", "session_id": "s", "retries": 1}
        }));
        let resp = build_status(rec, None, &BTreeMap::new(), true, 100);
        assert_eq!(
            states(&resp),
            vec![("plan", NodeState::Failed), ("read#0", NodeState::Running)]
        );
        assert!(resp.phases.is_empty());
        assert_eq!(resp.node_errors["plan"], "boom");
        let read = &resp.node_details["read#0"];
        assert_eq!(read.attempt, Some(1));
        assert_eq!((read.label.as_ref(), read.model.as_ref()), (None, None));
    }

    #[test]
    fn parse_metrics_reads_totals_model_and_latest_timestamp() {
        let resp = json!({
            "root_session_id": "s",
            "complete": false,
            "totals": {
                "sessions": 2, "turns": 3, "function_calls": 4, "function_call_errors": 0,
                "input_tokens": null, "output_tokens": 7, "cache_read_tokens": null,
                "cache_write_tokens": null, "reasoning_tokens": null, "cost_usd": 0.5,
                "by_model": [{"provider": "p", "model": "m", "turns": 3, "function_calls": 4}]
            },
            "by_session": [
                {"session_id": "child", "depth": 1, "context": {"model": "other", "timestamp": 30}},
                {"session_id": "s", "depth": 0, "context": {"model": "m1", "timestamp": 20}}
            ]
        });
        let live = parse_metrics(&resp, "s");
        assert_eq!(live.model.as_deref(), Some("m1"));
        assert_eq!(live.last_generate_at, Some(30));
        let usage = live.usage.expect("usage");
        assert!(usage.get("by_model").is_none(), "{usage}");
        assert_eq!(usage["complete"], json!(false));
        assert_eq!(usage["input_tokens"], Value::Null);
        assert_eq!(usage["output_tokens"], json!(7));
        assert_eq!(usage["cost_usd"], json!(0.5));

        // No context snapshot yet: usage only.
        let live = parse_metrics(
            &json!({"complete": true, "totals": {"turns": 0}, "by_session": [{"session_id": "s"}]}),
            "s",
        );
        assert_eq!((live.model, live.last_generate_at), (None, None));
        assert_eq!(parse_metrics(&Value::Null, "s"), LiveNode::default());

        assert_eq!(
            parse_harness_status(&json!({"status": "completed", "observing": true})),
            (Some("completed".to_string()), Some(true))
        );
        // An older harness reports it only as `expects_wake`.
        assert_eq!(
            parse_harness_status(&json!({"status": "completed", "expects_wake": true})),
            (Some("completed".to_string()), Some(true))
        );
        assert_eq!(parse_harness_status(&Value::Null), (None, None));
    }

    #[test]
    fn live_targets_skip_nodes_whose_send_never_landed() {
        let rec = record(json!({
            "plan": {"state": "done", "session_id": "wf_r_1_plan@r0", "pending_at": 5},
            "read#0": {"state": "running", "session_id": "wf_r_1_read#0@r1", "pending_at": 7},
            "read#1": {"state": "failed", "session_id": "wf_r_1_read#1@r0",
                       "result_error": "send refused"},
            "read#2": {"state": "pending", "session_id": "wf_r_1_read#2@r0"}
        }));
        let targets = live_targets(&rec, None);
        assert_eq!(
            targets,
            vec![
                ("read#0".to_string(), "wf_r_1_read#0@r1".to_string(), true),
                ("plan".to_string(), "wf_r_1_plan@r0".to_string(), false),
            ]
        );
    }

    #[test]
    fn profile_node_model_omitted_until_observed() {
        let mut rec = record(json!({"read#0": {"state": "running", "session_id": "s"}}));
        rec.fanout_src.insert("read".into(), vec![json!(0)]);
        let resp = build_status(rec.clone(), Some(&def()), &BTreeMap::new(), true, 100);
        let read = &resp.node_details["read#0"];
        assert_eq!(read.profile.as_deref(), Some("reader"));
        assert_eq!(read.model, None, "the profile may pin another model");

        let live = BTreeMap::from([(
            "read#0".to_string(),
            LiveNode {
                model: Some("pinned".into()),
                harness_status: Some("running".into()),
                observing: Some(false),
                ..Default::default()
            },
        )]);
        let resp = build_status(rec, Some(&def()), &live, true, 100);
        let read = &resp.node_details["read#0"];
        assert_eq!(read.model.as_deref(), Some("pinned"));
        assert_eq!(read.harness_status.as_deref(), Some("running"));
        // The deprecated mirror carries the same value.
        assert_eq!(
            (read.observing, read.expects_wake),
            (Some(false), Some(false))
        );
    }
}

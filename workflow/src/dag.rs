use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::{Number, Value, json};

use crate::ids::{iter_uid, node_uid, split_uid};
use crate::types::{
    Acceptance, AcceptanceState, LoopCondition, LoopEnd, LoopEndReason, LoopSpec, NodeCheckpoint,
    NodeDef, NodeState, OnError, OutputFrom, Reviewed, RunStatus, StallSpec, WorkflowDef,
    WorkflowRunRecord,
};

// ponytail: generous cap so a runaway `over` array can't materialize unbounded
// per-item state/sessions; tighten if abused.
const MAX_FANOUT_ITEMS: usize = 10_000;

// Per-RUN ceiling on total materialized node sessions. MAX_FANOUT_ITEMS bounds a
// SINGLE fanout, but multiple/chained fanouts multiply (10k × N could reach 100M),
// and the `over` array is LLM-controlled. This caps the product so one run can't
// fan out into a resource bomb (each item is a harness session + a checkpoint
// stored in the run's single JSON record). Safety ceiling, not a tuning knob.
const MAX_TOTAL_NODES: usize = 50_000;

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Returns the materialized uids of a fanout group (a fanout node id, or one loop
/// pass of it, `<id>#it<k>`), e.g. `["read#0","read#1"]`, in NUMERIC (not lexical)
/// order. Returns an empty vec if the group has not yet been expanded (i.e.
/// `record.fanout_src` has no entry for `group`).
pub fn fanned_uids(record: &WorkflowRunRecord, group: &str) -> Vec<String> {
    match record.fanout_src.get(group) {
        None => vec![],
        Some(items) => (0..items.len())
            .map(|i| node_uid(group, Some(i as u32)))
            .collect(),
    }
}

/// Node id → the loop node of the loop it belongs to (a loop node maps to itself).
/// Nodes in no loop are absent.
pub(crate) fn loop_groups(def: &WorkflowDef) -> BTreeMap<&str, &str> {
    let mut groups = BTreeMap::new();
    for (id, node) in &def.nodes {
        if let Some(spec) = &node.loop_spec {
            groups.insert(id.as_str(), id.as_str());
            for b in &spec.body {
                groups.insert(b.as_str(), id.as_str());
            }
        }
    }
    groups
}

/// The last materialized loop pass of `node_id`: probes `<id>#it1`, `<id>#it2`, …
/// until one is missing; 0 for a node that never repeated.
pub(crate) fn last_pass(record: &WorkflowRunRecord, node_id: &str) -> u32 {
    let mut k = 0;
    while record.nodes.contains_key(&iter_uid(node_id, k + 1)) {
        k += 1;
    }
    k
}

/// Uid of the last materialized loop pass of `node_id` (`node_id` itself for a node
/// that never repeated): what a reader outside the loop waits for and reads.
pub fn last_uid(record: &WorkflowRunRecord, node_id: &str) -> String {
    iter_uid(node_id, last_pass(record, node_id))
}

/// The last pass of `id`'s loop (0 outside a loop). A fanout node keeps no pass
/// checkpoint of its own, so its passes are its loop node's.
fn loop_pass(record: &WorkflowRunRecord, groups: &BTreeMap<&str, &str>, id: &str) -> u32 {
    last_pass(record, groups.get(id).copied().unwrap_or(id))
}

/// The uid of `dep` that node `reader` reads at loop pass `pass`: the same pass when
/// both are in one loop, else `dep`'s last pass. For a fanout `dep` it is the group
/// uid of that pass (`fanout_src` key; its copies are `<group>#<i>`).
fn dep_uid(
    record: &WorkflowRunRecord,
    groups: &BTreeMap<&str, &str>,
    reader: &str,
    pass: u32,
    dep: &str,
) -> String {
    match groups.get(reader) {
        Some(g) if groups.get(dep) == Some(g) => iter_uid(dep, pass),
        _ => iter_uid(dep, loop_pass(record, groups, dep)),
    }
}

/// The fanout node `id` follows item by item: its `fanout` names a fanout node whole.
pub(crate) fn follows<'a>(def: &'a WorkflowDef, id: &str) -> Option<&'a str> {
    let spec = def.nodes.get(id)?.fanout.as_ref()?;
    let src = spec
        .over
        .strip_prefix("node:")
        .filter(|_| spec.items.is_none())?;
    // An id holds no '.', so a path finds no node.
    def.nodes.get(src)?.fanout.as_ref().map(|_| src)
}

/// Uid of the source copy that follower copy `uid` waits for and reads. None otherwise.
pub fn followed_copy(def: &WorkflowDef, record: &WorkflowRunRecord, uid: &str) -> Option<String> {
    let (id, pass, copy) = split_uid(uid);
    let src = follows(def, id)?;
    Some(node_uid(
        &dep_uid(record, &loop_groups(def), id, pass, src),
        Some(copy?),
    ))
}

/// The group uid of every materialized pass of fanout node `id`: `iter_uid(id, k)`
/// for each pass of its loop, just `[id]` outside a loop.
pub(crate) fn fanout_groups(
    record: &WorkflowRunRecord,
    groups: &BTreeMap<&str, &str>,
    id: &str,
) -> Vec<String> {
    (0..=loop_pass(record, groups, id))
        .map(|k| iter_uid(id, k))
        .collect()
}

/// The value at `field`, a dotted path, of `result`.
fn field_at<'a>(result: Option<&'a Value>, field: &str) -> Option<&'a Value> {
    result.and_then(|r| field.split('.').try_fold(r, |cur, seg| cur.get(seg)))
}

/// Orders two JSON numbers exactly: integers (i64 or u64, either sign) as
/// integers, an integer against a float without rounding the integer, and two
/// floats as f64.
fn cmp_numbers(a: &Number, b: &Number) -> Option<Ordering> {
    let int = |n: &Number| {
        n.as_i64()
            .map(i128::from)
            .or_else(|| n.as_u64().map(i128::from))
    };
    match (int(a), int(b)) {
        (Some(a), Some(b)) => Some(a.cmp(&b)),
        (Some(a), None) => cmp_int_float(a, b.as_f64()?),
        (None, Some(b)) => cmp_int_float(b, a.as_f64()?).map(Ordering::reverse),
        (None, None) => a.as_f64()?.partial_cmp(&b.as_f64()?),
    }
}

/// `i` against `f` with no rounding: an f64's integer part is exact, so compare
/// it as an integer and break a tie on the fraction.
fn cmp_int_float(i: i128, f: f64) -> Option<Ordering> {
    let whole = f.trunc();
    let bound = 2f64.powi(127);
    if !whole.is_finite() {
        return None;
    }
    // Every i64 and u64 lies inside +-2^127, so a float past it orders by its sign.
    if whole >= bound {
        return Some(Ordering::Less);
    }
    if whole < -bound {
        return Some(Ordering::Greater);
    }
    Some(
        i.cmp(&(whole as i128))
            .then(0f64.partial_cmp(&(f - whole))?),
    )
}

/// `cond.field` (a dotted path) of `result` meets the operator `cond` sets. A
/// missing field, a value of another type or no result does not hold. Pure.
fn condition_holds(cond: &LoopCondition, result: Option<&Value>) -> bool {
    leaf_holds(cond, field_at(result, &cond.field))
}

/// `leaf`, the value `cond.field` names, meets the operator `cond` sets: the one
/// evaluator of a loop's `while` and a node's `when`. No value does not hold. Pure.
fn leaf_holds(cond: &LoopCondition, leaf: Option<&Value>) -> bool {
    let Some(leaf) = leaf else {
        return false;
    };
    let s = leaf.as_str();
    let ord = |v: &Number| leaf.as_number().and_then(|x| cmp_numbers(x, v));
    // One verdict per set operator. The start admits exactly one; with none set
    // the condition does not hold, so an unchecked definition cannot loop on.
    let mut verdicts = [
        cond.equals.as_deref().map(|v| s == Some(v)),
        cond.not_equals
            .as_deref()
            .map(|v| s.is_some_and(|s| s != v)),
        cond.one_of
            .as_ref()
            .map(|vs| s.is_some_and(|s| vs.iter().any(|v| v == s))),
        cond.lt
            .as_ref()
            .map(|v| ord(v).is_some_and(Ordering::is_lt)),
        cond.lte
            .as_ref()
            .map(|v| ord(v).is_some_and(Ordering::is_le)),
        cond.gt
            .as_ref()
            .map(|v| ord(v).is_some_and(Ordering::is_gt)),
        cond.gte
            .as_ref()
            .map(|v| ord(v).is_some_and(Ordering::is_ge)),
        cond.is.map(|v| leaf.as_bool() == Some(v)),
    ]
    .into_iter()
    .flatten()
    .peekable();
    verdicts.peek().is_some() && verdicts.all(|held| held)
}

/// The stall stop of loop node `id` fires after its pass `k`: in each of the
/// last `stall.passes` passes `stall.field` did not go down from the pass before
/// (a missing or non-number value counts as not down). Pure.
fn stalled(stall: &StallSpec, id: &str, k: u32, results: &BTreeMap<String, Value>) -> bool {
    let at = |j| field_at(results.get(&iter_uid(id, j)), &stall.field).and_then(Value::as_number);
    let down = |j| match (at(j), at(j - 1)) {
        (Some(now), Some(before)) => cmp_numbers(now, before).is_some_and(Ordering::is_lt),
        _ => false,
    };
    k >= stall.passes && !(k + 1 - stall.passes..=k).any(down)
}

/// Loop node `id` is quiet after its pass `k`: `while` was false in each of the
/// last `quiet_passes` passes (1 when unset). Pure.
fn quiet(spec: &LoopSpec, id: &str, k: u32, results: &BTreeMap<String, Value>) -> bool {
    let n = spec.quiet_passes.unwrap_or(1);
    k + 1 >= n
        && (k + 1 - n..=k).all(|j| !condition_holds(&spec.cond, results.get(&iter_uid(id, j))))
}

/// The stall stop fires after pass `k` only when `while` held in every pass it
/// compares: a pass where it is false counts toward `quiet_passes` instead, and
/// starts the stall count again. Without `quiet_passes` every earlier pass held,
/// so this is today's rule. Pure.
fn stall_stops(spec: &LoopSpec, id: &str, k: u32, results: &BTreeMap<String, Value>) -> bool {
    spec.stall.as_ref().is_some_and(|s| {
        stalled(s, id, k, results)
            && (k - s.passes..=k)
                .all(|j| condition_holds(&spec.cond, results.get(&iter_uid(id, j))))
    })
}

/// Start the next pass of every loop whose last pass `k` finished: when the pass
/// is done (`pass_done`), the loop is not `quiet` and `k < max_repeats`, insert a
/// default Pending checkpoint `<node>#it<k+1>` for every non-fanout node of the
/// loop, all or none; a fanout node expands that pass later, as any fanout. A
/// pass that is not done, a quiet loop, the repeat limit, the stall stop or the
/// run-wide node cap ends the loop quietly. A second call adds nothing. Returns the loop node ids that got a pass;
/// the caller persists the record. Call it before `expand_ready_fanouts` and
/// `ready_frontier`, so readers of a loop node see its new pass.
pub fn expand_ready_loops(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) -> Vec<String> {
    let mut expanded = Vec::new();
    for (id, node) in &def.nodes {
        let Some(spec) = &node.loop_spec else {
            continue;
        };
        let k = last_pass(record, id);
        let (_, members) = loop_members(def, id, &spec.body);
        if !pass_done(def, record, id, spec, k)
            || k >= spec.max_repeats
            || quiet(spec, id, k, results)
            || stall_stops(spec, id, k, results)
            || record.nodes.len() + members.len() > MAX_TOTAL_NODES
        {
            continue;
        }
        for m in members {
            record.nodes.entry(iter_uid(m, k + 1)).or_default();
        }
        expanded.push(id.clone());
    }
    expanded
}

/// The nodes of the loop carried by `id`, split into its fanout nodes and the rest.
fn loop_members<'a>(
    def: &WorkflowDef,
    id: &'a str,
    body: &'a [String],
) -> (Vec<&'a str>, Vec<&'a str>) {
    std::iter::once(id)
        .chain(body.iter().map(String::as_str))
        .partition(|m| def.nodes.get(*m).is_some_and(|n| n.fanout.is_some()))
}

fn uid_done(record: &WorkflowRunRecord, uid: &str) -> bool {
    record
        .nodes
        .get(uid)
        .is_some_and(|cp| cp.state == NodeState::Done)
}

/// Every node of loop `id`'s pass `k` is Done: a fanout node expanded, every copy
/// Done (none for an empty array). With `quiet_passes` set, a copy that failed
/// under its node's `on_error: continue` also counts while another copy is Done:
/// its readers got `null`, and the condition decides. The one test of a finished pass, for the next pass and
/// for `loop_ends`. Pure.
fn pass_done(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    id: &str,
    spec: &LoopSpec,
    k: u32,
) -> bool {
    let (fanouts, members) = loop_members(def, id, &spec.body);
    // A checkpoint at a fanout's group uid is a skipped or failed expansion.
    let fanout_done = |m: &&str| {
        let group = iter_uid(m, k);
        let failed_ok = spec.quiet_passes.is_some() && tolerant(def, m);
        let copy_done = |uid: &String| {
            uid_done(record, uid)
                || failed_ok
                    && record
                        .nodes
                        .get(uid)
                        .is_some_and(|cp| cp.state == NodeState::Failed)
        };
        let copies = fanned_uids(record, &group);
        record.fanout_src.contains_key(&group)
            && !record.nodes.contains_key(&group)
            && copies.iter().all(copy_done)
            && (copies.is_empty() || copies.iter().any(|uid| uid_done(record, uid)))
    };
    members.iter().all(|m| uid_done(record, &iter_uid(m, k))) && fanouts.iter().all(fanout_done)
}

/// The serde name of a unit variant, e.g. `max_repeats`.
fn variant_name(v: impl serde::Serialize) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Why each loop of `def` ended, read on its last materialized pass `k` (W3 of
/// the design): a loop with no checkpoint at all is `run_ended` with 0 passes;
/// a pass `k` not done is `pass_failed` in a completed run and
/// `run_ended` otherwise; then `condition` (quiet), `max_repeats`, `stall`, and
/// else the node cap (`run_ended` in a run that did not complete: it stopped
/// between two passes). Call it once `status` is final. Pure.
pub fn loop_ends(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
    status: RunStatus,
) -> Vec<LoopEnd> {
    def.nodes
        .iter()
        .filter_map(|(id, node)| Some((id, node.loop_spec.as_ref()?)))
        .map(|(id, spec)| {
            let k = last_pass(record, id);
            // A fanout keeps its first pass in `fanout_src`, with no checkpoint.
            let started = std::iter::once(id)
                .chain(&spec.body)
                .any(|m| record.nodes.contains_key(m) || record.fanout_src.contains_key(m));
            // What a run that did not complete says where one that did says `reason`.
            let completed = |reason| match status {
                RunStatus::Completed => reason,
                _ => LoopEndReason::RunEnded,
            };
            let reason = if !started {
                LoopEndReason::RunEnded
            } else if !pass_done(def, record, id, spec, k) {
                completed(LoopEndReason::PassFailed)
            } else if quiet(spec, id, k, results) {
                LoopEndReason::Condition
            } else if k >= spec.max_repeats {
                LoopEndReason::MaxRepeats
            } else if stall_stops(spec, id, k, results) {
                LoopEndReason::Stall
            } else {
                completed(LoopEndReason::NodeCap)
            };
            LoopEnd {
                node: id.clone(),
                passes: if started { k + 1 } else { 0 },
                reason,
                last_done: (0..=k)
                    .rev()
                    .map(|j| iter_uid(id, j))
                    .find(|uid| uid_done(record, uid)),
            }
        })
        .collect()
}

/// Each `unmet` line is at most this many characters.
const MAX_UNMET_CHARS: usize = 200;

/// The verdict on `def.accept` (W4 of the design, as amended), `None` without one.
/// Each rule that fails adds its `unmet` line: the run did not complete; a
/// condition does not hold on the last pass of its node (with the value found); a
/// declared subject or reviewer whose last pass is not Done (with its error); a
/// loop of `loop_ends` in the closure of `output` whose reason is not
/// `condition`. With none, the state is
/// `accepted` when a reviewer was declared and `conditions_met` when not. Call it
/// once `status` is final. Pure.
pub fn acceptance(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
    status: RunStatus,
    loop_ends: &[LoopEnd],
) -> Option<Acceptance> {
    let accept = def.accept.as_ref()?;
    let mut unmet = Vec::new();
    if status != RunStatus::Completed {
        unmet.push(format!("run {}", variant_name(status)));
    }
    for cond in &accept.when {
        let (node, path) = cond.field.split_once('.').unwrap_or((&cond.field, ""));
        let result = results.get(&last_uid(record, node));
        let leaf = field_at(result, path);
        if !leaf_holds(cond, leaf) {
            let found = match (result, leaf) {
                (None, _) => "no result".to_string(),
                (_, None) => "missing".to_string(),
                (_, Some(v)) => format!("is {v}"),
            };
            unmet.push(format!("{} {}: {found}", cond.field, operator(cond)));
        }
    }
    let mut reviewed = None;
    if let (Some(subject), Some(reviewer)) = (&accept.subject, &accept.reviewer) {
        let (s, r) = (last_uid(record, subject), last_uid(record, reviewer));
        for (role, uid) in [("subject", &s), ("reviewer", &r)] {
            if uid_done(record, uid) {
                continue;
            }
            let cp = record.nodes.get(uid);
            let state = variant_name(cp.map_or(NodeState::Pending, |cp| cp.state));
            unmet.push(match cp.and_then(|cp| cp.result_error.as_deref()) {
                Some(error) => format!("{role} {uid} {state}: {error}"),
                None => format!("{role} {uid} {state}"),
            });
        }
        let session = |uid: &str| record.nodes.get(uid).and_then(|cp| cp.session_id.clone());
        if uid_done(record, &s) && uid_done(record, &r) {
            let text = results.get(&s).unwrap_or(&Value::Null).to_string();
            reviewed = Some(Reviewed {
                subject_session: session(&s),
                reviewer_session: session(&r),
                subject_digest: crate::ids::digest(&text),
                subject: s,
                reviewer: r,
            });
        }
    }
    // A loop whose result the delivery does not use cannot block it.
    let required = required_set(def);
    for end in loop_ends
        .iter()
        .filter(|e| e.reason != LoopEndReason::Condition && required.contains(&e.node))
    {
        unmet.push(format!(
            "loop {} ended at {}",
            end.node,
            variant_name(end.reason)
        ));
    }
    let state = match (unmet.is_empty(), accept.reviewer.is_some()) {
        (false, _) => AcceptanceState::NotAccepted,
        (true, true) => AcceptanceState::Accepted,
        (true, false) => AcceptanceState::ConditionsMet,
    };
    for line in &mut unmet {
        if line.chars().count() > MAX_UNMET_CHARS {
            *line = line.chars().take(MAX_UNMET_CHARS - 1).collect::<String>() + "…";
        }
    }
    Some(Acceptance {
        state,
        unmet,
        reviewed,
    })
}

/// A condition's operator and operand as written, e.g. `equals "pass"`.
fn operator(c: &LoopCondition) -> String {
    let ops = [
        ("equals", c.equals.as_ref().map(|v| json!(v))),
        ("not_equals", c.not_equals.as_ref().map(|v| json!(v))),
        ("in", c.one_of.as_ref().map(|v| json!(v))),
        ("lt", c.lt.as_ref().map(|v| json!(v))),
        ("lte", c.lte.as_ref().map(|v| json!(v))),
        ("gt", c.gt.as_ref().map(|v| json!(v))),
        ("gte", c.gte.as_ref().map(|v| json!(v))),
        ("is", c.is.map(|v| json!(v))),
    ];
    ops.into_iter()
        .filter_map(|(op, v)| Some(format!("{op} {}", v?)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a node of a loop reads at the pass of `uid`: `loop_previous`, the loop
/// node's result of the previous pass, and for a body node `Some(own_previous)`,
/// its own result of the previous pass (`None` for the loop node, where it would
/// equal `loop_previous`). Both are `null` on the first pass (or when that pass
/// left no result); `own_previous` is always `null` for a fanout copy, whose copies
/// do not match from one pass to the next. `None` for a node in no loop.
pub fn loop_previous(
    def: &WorkflowDef,
    uid: &str,
    results: &BTreeMap<String, Value>,
) -> Option<(Value, Option<Value>)> {
    let (node_id, k, _) = split_uid(uid);
    let loop_id = *loop_groups(def).get(node_id)?;
    let prev = |id: &str| match k {
        0 => Value::Null,
        k => results
            .get(&iter_uid(id, k - 1))
            .cloned()
            .unwrap_or(Value::Null),
    };
    Some((prev(loop_id), (node_id != loop_id).then(|| prev(node_id))))
}

/// JSON value kind, for diagnostics.
fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Resolve an `over` path like `"node:plan.docs"` against a prefetched results map
/// (node_uid → that node's result Value).
///
/// Protocol:
/// 1. Strip the `"node:"` prefix; everything that follows is a dotted path.
/// 2. The first segment is the node_id; its result is `results[source]`, where
///    `source` is the uid of that node the fanout reads (a loop pass).
/// 3. Walk the remaining segments into the JSON tree.
/// 4. Return the value only if it is an array (`Value::Array`).
///
/// On failure returns `Err(<reason>)` that NAMES the actual problem (missing node,
/// missing key with the keys that ARE present, a non-object on the way down, or a
/// non-array leaf) — never a misleading size-cap phrasing.
pub fn resolve_over_path(
    over: &str,
    source: &str,
    results: &BTreeMap<String, Value>,
) -> Result<Vec<Value>, String> {
    let path = over
        .strip_prefix("node:")
        .ok_or_else(|| "path must start with \"node:\"".to_string())?;

    let parts = path.splitn(2, '.').collect::<Vec<_>>();
    let node_id = parts[0];

    let root = results
        .get(source)
        .ok_or_else(|| format!("node '{node_id}' has no result in scope"))?
        .clone();

    let rest = if parts.len() > 1 { parts[1] } else { "" };
    let mut cur = root;
    for seg in rest.split('.').filter(|s| !s.is_empty()) {
        match cur {
            Value::Object(mut map) => {
                cur = map.remove(seg).ok_or_else(|| {
                    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
                    keys.sort();
                    format!(
                        "path segment '{seg}' missing; node '{node_id}' produced keys: {{{}}}",
                        keys.join(", ")
                    )
                })?;
            }
            other => {
                return Err(format!(
                    "path segment '{seg}' cannot be resolved: parent value is {} (not an object)",
                    json_type_name(&other)
                ));
            }
        }
    }

    match cur {
        Value::Array(arr) => Ok(arr),
        other => Err(format!(
            "value at path is {} (not an array)",
            json_type_name(&other)
        )),
    }
}

/// For each fanout group (a fanout node, or in a loop each pass of it, `<id>#it<k>`)
/// whose dependencies are Done and which has not yet been expanded (no entry in
/// `record.fanout_src`), snapshot its `items`, else the `over` array, into
/// `record.fanout_src[group]` and insert a `Pending` `NodeCheckpoint` for each
/// `node_uid(group, Some(i))`. A follower needs only its source expanded, not
/// done, and snapshots one `null` per source copy. A group that `skips` gets an
/// empty expansion and a group-uid `Skipped` checkpoint instead.
///
/// Returns the list of expanded group uids.  Caller is responsible for
/// persisting the record once.
pub fn expand_ready_fanouts(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) -> Vec<String> {
    let mut expanded = Vec::new();
    let groups = loop_groups(def);

    // Collect candidates first to avoid borrow-checker issues on `record`.
    let candidates: Vec<(&str, &NodeDef, String)> = def
        .nodes
        .iter()
        .filter(|(_, node_def)| node_def.fanout.is_some())
        .flat_map(|(id, node_def)| {
            fanout_groups(record, &groups, id)
                .into_iter()
                .filter(|group| !record.fanout_src.contains_key(group))
                .map(move |group| (id.as_str(), node_def, group))
        })
        .collect();

    for (node_id, node_def, group) in candidates {
        // All direct depends_on (the `over` source and the reads) must be settled first.
        if !deps_settled(def, record, &group, &groups) {
            continue;
        }
        // Gated here, against the record being expanded: a whole fanout skips at
        // once, with no copies, and its readers get `null`.
        if skips(def, record, &group, results, &groups) {
            record.fanout_src.insert(group.clone(), vec![]);
            record.nodes.insert(group.clone(), skipped_checkpoint());
            expanded.push(group);
            continue;
        }

        // Resolve the over path. The source is Done; if `over` doesn't resolve
        // to an array (missing path / wrong shape) or is oversized, the fanout
        // can never expand — fail it fast (group-uid Failed checkpoint) so the run
        // fails instead of parking in AwaitingNodes forever.
        let fanout_spec = node_def.fanout.as_ref().unwrap();
        // The request spelling, so a runtime error does not teach the stored `node:` prefix.
        let over = fanout_spec
            .over
            .strip_prefix("node:")
            .unwrap_or(&fanout_spec.over);
        let source = match &fanout_spec.items {
            Some(_) => "its own array".to_string(),
            None => format!("'{over}'"),
        };
        let outcome = match (&fanout_spec.items, follows(def, node_id)) {
            (Some(items), _) => Ok(items.clone()),
            // A follower has one copy per source copy. The items stay in the first stage's entry.
            (None, Some(src)) => {
                let (_, pass, _) = split_uid(&group);
                let n = record
                    .fanout_src
                    .get(&dep_uid(record, &groups, node_id, pass, src))
                    .map_or(0, Vec::len);
                Ok(vec![Value::Null; n])
            }
            (None, None) => {
                let (_, pass, _) = split_uid(&group);
                let dep = over.split('.').next().unwrap_or(over);
                let uid = dep_uid(record, &groups, node_id, pass, dep);
                resolve_over_path(&fanout_spec.over, &uid, results)
            }
        };
        let items = match outcome {
            Ok(v) if v.len() <= MAX_FANOUT_ITEMS => v,
            outcome => {
                // Two distinct failures, each with an honest message:
                // - the path didn't resolve to an array (structural: names what was there)
                // - the array is genuinely oversize (the cap, stated as a cap)
                let reason = match outcome {
                    Ok(v) => format!(
                        "fanout '{node_id}' over {source}: array has {} items, exceeds the cap of {MAX_FANOUT_ITEMS}",
                        v.len(),
                    ),
                    Err(detail) => format!("fanout '{node_id}' over {source}: {detail}"),
                };
                record.fanout_src.insert(group.clone(), vec![]);
                let cp = NodeCheckpoint {
                    state: NodeState::Failed,
                    result_error: Some(reason),
                    ..Default::default()
                };
                record.nodes.insert(group.clone(), cp);
                expanded.push(group);
                continue;
            }
        };

        // Run-wide cap: the per-node MAX_FANOUT_ITEMS bounds ONE fanout, but
        // chained/multiple fanouts, and a fanout in each loop pass, multiply. Fail the
        // fanout (group-uid Failed, same as the oversize path) if expanding it would
        // push the run past the total materialized-node ceiling, so an LLM-controlled
        // `over` can't blow up the record / spawn a session storm.
        // shortcut: each pass keeps its frozen array in `fanout_src`, bounded in count by
        // this cap and in bytes only by the result cap; add a byte bound if a run record grows too big.
        if record.nodes.len() + items.len() > MAX_TOTAL_NODES {
            record.fanout_src.insert(group.clone(), vec![]);
            let cp = NodeCheckpoint {
                state: NodeState::Failed,
                result_error: Some(format!(
                    "fanout '{node_id}' over {source}: expanding {} items would exceed the \
                     run-wide cap of {MAX_TOTAL_NODES} materialized nodes",
                    items.len(),
                )),
                ..Default::default()
            };
            record.nodes.insert(group.clone(), cp);
            expanded.push(group);
            continue;
        }

        // Atomically snapshot + insert Pending checkpoints.
        let n = items.len();
        record.fanout_src.insert(group.clone(), items);
        for i in 0..n {
            record
                .nodes
                .entry(node_uid(&group, Some(i as u32)))
                .or_default();
        }

        expanded.push(group);
    }

    expanded
}

/// The node or fanout group `uid`, whose dependencies are settled, does not run:
/// its `when` does not hold on the producer's result (none counts as not
/// holding), its fanout walks a skipped node, or it passes on the skip of a node
/// it depends on (`skip_if_read_skipped`, implied on a function node outside a
/// loop: a transform cannot take `null`). Pure.
fn skips(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    uid: &str,
    results: &BTreeMap<String, Value>,
    groups: &BTreeMap<&str, &str>,
) -> bool {
    let (id, pass, _) = split_uid(uid);
    let Some(node) = def.nodes.get(id) else {
        return false;
    };
    let read = |dep: &str| dep_uid(record, groups, id, pass, dep);
    let skipped = |dep: &str| {
        record
            .nodes
            .get(&read(dep))
            .is_some_and(|cp| cp.state == NodeState::Skipped)
    };
    let when_fails = node.when.as_ref().is_some_and(|c| {
        let (dep, path) = c.field.split_once('.').unwrap_or((&c.field, ""));
        !leaf_holds(c, field_at(results.get(&read(dep)), path))
    });
    // `null` has no items, so a fanout over a skipped node is skipped, flag or not.
    let over_skipped = node
        .fanout
        .as_ref()
        .and_then(|f| f.over.strip_prefix("node:"))
        .is_some_and(|over| skipped(over.split('.').next().unwrap_or(over)));
    when_fails
        || over_skipped
        || ((node.skip_if_read_skipped || (node.call.is_some() && !groups.contains_key(id)))
            && node.depends_on.iter().any(|d| skipped(d)))
}

/// Settle as `Skipped` every unstarted plain node with `when`,
/// `skip_if_read_skipped` or `call` (outside a loop) whose dependencies are
/// settled and that `skips`.
/// Fanout nodes are gated in `expand_ready_fanouts`. Returns the skipped ids; the
/// caller persists the record.
pub fn skip_unmet(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) -> Vec<String> {
    let mut skipped = Vec::new();
    let groups = loop_groups(def);
    for (id, node) in &def.nodes {
        // A function node in a loop is not skipped: a pass is all or none, so it
        // gets `null` there as before (start refuses the flag on a loop node).
        let passes_skip =
            node.skip_if_read_skipped || (node.call.is_some() && !groups.contains_key(id.as_str()));
        if (node.when.is_none() && !passes_skip)
            || node.fanout.is_some()
            || record.nodes.contains_key(id)
            || !deps_settled(def, record, id, &groups)
            || !skips(def, record, id, results, &groups)
        {
            continue;
        }
        record.nodes.insert(id.clone(), skipped_checkpoint());
        skipped.push(id.clone());
    }
    skipped
}

/// Settle as Skipped every Pending copy of a follower whose source copy ended without a
/// result: skipped, or failed/cancelled under `on_error: continue`. Returns the uids;
/// the caller persists the record.
// shortcut: a Pending copy that already holds a session is skipped without stopping it; only
// a lost Done result gets there (state.rs), stop it here if that path ever fires followers.
pub fn skip_dropped_copies(def: &WorkflowDef, record: &mut WorkflowRunRecord) -> Vec<String> {
    // A stopped run drops nothing: its cancelled copies are not dropped items.
    if record.abort {
        return vec![];
    }
    let mut skipped = Vec::new();
    let groups = loop_groups(def);
    for id in def.nodes.keys() {
        let Some(src) = follows(def, id) else {
            continue;
        };
        let tolerant = tolerant(def, src);
        for group in fanout_groups(record, &groups, id) {
            let src_group = dep_uid(record, &groups, id, split_uid(&group).1, src);
            for i in 0..record.fanout_src.get(&group).map_or(0, Vec::len) {
                let i = Some(i as u32);
                let dropped = match record.nodes.get(&node_uid(&src_group, i)).map(|c| c.state) {
                    Some(NodeState::Skipped) => true,
                    Some(NodeState::Failed | NodeState::Cancelled) => tolerant,
                    _ => false,
                };
                let uid = node_uid(&group, i);
                if let Some(cp) = record.nodes.get_mut(&uid)
                    && dropped
                    && cp.state == NodeState::Pending
                {
                    cp.state = NodeState::Skipped;
                    skipped.push(uid);
                }
            }
        }
    }
    skipped
}

pub(crate) fn skipped_checkpoint() -> NodeCheckpoint {
    NodeCheckpoint {
        state: NodeState::Skipped,
        ..Default::default()
    }
}

/// Everything a tick materializes before it decides: the next pass of finished
/// loops, then skips, fanout expansions and dropped follower copies until none
/// adds anything, since a skip can ready a fanout, an empty fanout can ready a
/// gated node, and a dropped copy drops the copies that follow it. Idempotent;
/// the caller persists the record.
pub fn materialize(
    def: &WorkflowDef,
    record: &mut WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) {
    expand_ready_loops(def, record, results);
    // `|`, not `||`: all three run every round.
    while !skip_unmet(def, record, results).is_empty()
        | !expand_ready_fanouts(def, record, results).is_empty()
        | !skip_dropped_copies(def, record).is_empty()
    {}
}

/// A node in `state` is finished for its consumers: Done or Skipped, or
/// Failed/Cancelled when its node is `on_error: continue` (`tolerant`). Pure.
pub fn is_settled(state: NodeState, tolerant: bool) -> bool {
    match state {
        NodeState::Done | NodeState::Skipped => true,
        NodeState::Failed | NodeState::Cancelled => tolerant,
        NodeState::Pending | NodeState::Running => false,
    }
}

/// True when `node_id` (a base id; fanout items share it) is `on_error: continue`.
pub(crate) fn tolerant(def: &WorkflowDef, node_id: &str) -> bool {
    def.nodes
        .get(node_id)
        .is_some_and(|n| n.on_error == OnError::Continue)
}

/// Returns `true` when every dependency of `uid` (a node id, a fanout item or group,
/// or a loop pass `<id>#it<k>`) is settled (`is_settled`):
/// - For a normal (non-fanout) dependency: its checkpoint must be settled; for a
///   dependency in the reader's loop, its checkpoint at the reader's pass; for any
///   other, its last pass (`last_uid`).
/// - For a fanned-out dependency `dep_id`, at its group uid for the same pass rule: the
///   expansion must have occurred (entry in `fanout_src`); an empty expansion is
///   vacuously satisfied (0 items → 0..0 loop); a non-empty expansion requires every
///   `<group>#i` checkpoint to be settled.
///   An *un-expanded* fanout (no `fanout_src` entry) still blocks, as does a fanout that
///   FAILED to expand (a group-uid `Failed`/`Cancelled` checkpoint) unless it is tolerant.
/// - For the source of a follower (`follows`): the expansion is enough; `ready_frontier`
///   gates each copy on its own source copy.
pub fn deps_done(def: &WorkflowDef, record: &WorkflowRunRecord, uid: &str) -> bool {
    deps_settled(def, record, uid, &loop_groups(def))
}

/// `deps_done` with the definition's `loop_groups` computed once by the caller.
fn deps_settled(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    uid: &str,
    groups: &BTreeMap<&str, &str>,
) -> bool {
    let (node_id, pass, _) = split_uid(uid);
    let node_def = match def.nodes.get(node_id) {
        Some(n) => n,
        None => return false,
    };

    for dep_id in &node_def.depends_on {
        let tolerant = tolerant(def, dep_id);
        // Same loop: the reader's own pass. Anything else: its last pass. For a
        // fanout, the group uid of that pass.
        let dep_uid = dep_uid(record, groups, node_id, pass, dep_id);
        if def
            .nodes
            .get(dep_id)
            .and_then(|n| n.fanout.as_ref())
            .is_some()
        {
            // A base-id Failed/Cancelled checkpoint means the fanout FAILED to expand
            // (over path unresolvable / oversized / cap): `fanout_src` is an empty vec,
            // which the 0..0 loop below would otherwise read as vacuously Done. A failed
            // expansion must BLOCK its dependents (else an orphan-branch dependent fires
            // on Null input), not satisfy them — unless the fanout is tolerant, whose
            // consumers then read `[]`. quiescence catches this for required nodes; this
            // covers orphan branches and the internal expand-time caller.
            if !tolerant
                && matches!(
                    record.nodes.get(&dep_uid).map(|c| c.state),
                    Some(NodeState::Failed) | Some(NodeState::Cancelled)
                )
            {
                return false;
            }
            // Fanned dependency: expansion must exist AND every #i must be settled.
            match record.fanout_src.get(&dep_uid) {
                None => return false, // not yet expanded
                Some(items) => {
                    // A follower waits copy by copy (`ready_frontier`), not for the whole source.
                    if follows(def, node_id) == Some(dep_id.as_str()) {
                        continue;
                    }
                    // Expanded-empty fanout (zero items) is vacuously Done — the 0..0 loop
                    // below satisfies the dependency. Only an *un-expanded* fanout (the `None`
                    // arm above) or a failed expansion (guard above) still blocks.
                    for i in 0..items.len() {
                        let uid = node_uid(&dep_uid, Some(i as u32));
                        match record.nodes.get(&uid) {
                            Some(cp) if is_settled(cp.state, tolerant) => {}
                            _ => return false,
                        }
                    }
                }
            }
        } else {
            match record.nodes.get(&dep_uid) {
                Some(cp) if is_settled(cp.state, tolerant) => {}
                _ => return false,
            }
        }
    }

    true
}

/// Returns node uids that are not yet started and have all dependencies Done.
///
/// - For a fanout node that has been expanded: each materialized `#i` uid that is still
///   `Pending` (i.e. exists in `record.nodes` with state `Pending`), in every loop pass;
///   for a follower, only once its own source copy `#i` is `Done`.
/// - For a fanout node not yet expanded: skip (expansion happens first via
///   `expand_ready_fanouts`).
/// - For a normal node: the `node_id` itself if it has no checkpoint yet or a
///   `Pending` one (reserved, a send to retry, or a sweep refire), and each loop pass
///   `<id>#it<k>` whose checkpoint is `Pending`.
///
/// Follower copies come first, the deepest chain first; the rest stay in node-id order.
pub fn ready_frontier(def: &WorkflowDef, record: &WorkflowRunRecord) -> Vec<String> {
    let mut frontier = Vec::new();
    let groups = loop_groups(def);

    for (node_id, node_def) in &def.nodes {
        if node_def.fanout.is_some() {
            // Fanout node: only emit already-materialized Pending items, per pass.
            for group in fanout_groups(record, &groups, node_id) {
                // Every item shares the group's deps: check them once, not per item.
                if !record.fanout_src.contains_key(&group)
                    || !deps_settled(def, record, &group, &groups)
                {
                    continue;
                }
                let state = |uid: &str| record.nodes.get(uid).map(|cp| cp.state);
                // A follower copy waits for its own source copy only.
                let src_group = follows(def, node_id)
                    .map(|s| dep_uid(record, &groups, node_id, split_uid(&group).1, s));
                frontier.extend(
                    fanned_uids(record, &group)
                        .into_iter()
                        .enumerate()
                        .filter(|(i, uid)| {
                            state(uid) == Some(NodeState::Pending)
                                && src_group.as_ref().is_none_or(|g| {
                                    state(&node_uid(g, Some(*i as u32))) == Some(NodeState::Done)
                                })
                        })
                        .map(|(_, uid)| uid),
                );
            }
        } else {
            // Normal node: each pass is ready if not started (no checkpoint or Pending)
            // and its deps are done.
            for k in 0..=last_pass(record, node_id) {
                let uid = iter_uid(node_id, k);
                let unstarted = record
                    .nodes
                    .get(&uid)
                    .is_none_or(|cp| cp.state == NodeState::Pending);
                if unstarted && deps_settled(def, record, &uid, &groups) {
                    frontier.push(uid);
                }
            }
        }
    }

    // `follows` hops from each node to the first fanout of its chain, bounded so an
    // unvalidated cyclic definition cannot spin.
    let depth: BTreeMap<&str, usize> = def
        .nodes
        .keys()
        .map(|id| {
            let (mut cur, mut n) = (id.as_str(), 0);
            while let Some(src) = follows(def, cur).filter(|_| n < def.nodes.len()) {
                (cur, n) = (src, n + 1);
            }
            (id.as_str(), n)
        })
        .collect();
    // A freed slot goes to the item furthest along: follower copies first, deepest chain
    // first. Stable, so a run without a follower keeps node-id order.
    frontier.sort_by_key(|uid| std::cmp::Reverse(depth[uid.split('#').next().unwrap_or(uid)]));
    frontier
}

/// Build the input value for `uid` (a node id, or a loop pass `<id>#it<k>`) by
/// gathering results from its declared source. A `node:<dep>` in the reader's loop
/// reads the reader's pass; any other dependency reads its last pass.
///
/// - `input.from == "node:<dep>"` and `<dep>` is a FANOUT node → return a JSON array
///   `[results["<dep>#0"], results["<dep>#1"], …]` in strict NUMERIC order (in a loop,
///   the copies of the reader's pass).
/// - `input.from == "node:<dep>"` and `<dep>` is a normal node → return that single
///   node's result, or `Value::Null` if not yet present.
/// - `input.from == "node:<dep>.<path>"` → the field at that dotted path of what
///   `"node:<dep>"` returns, or `Value::Null` when the result lacks it.
/// - Any other `from` value (`run_input`, `literal`, `fanout_item`) → return
///   `record.input.clone()` (template/dispatch layer handles substitution later).
pub fn gather_input(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    uid: &str,
    results: &BTreeMap<String, Value>,
) -> Value {
    let (node_id, pass, _) = split_uid(uid);
    let node_def = match def.nodes.get(node_id) {
        Some(n) => n,
        None => return record.input.clone(),
    };
    let groups = loop_groups(def);
    let gather_one = |from: &str| {
        let Some(dep) = from.strip_prefix("node:") else {
            // run_input / literal / fanout_item → delegate to the template layer.
            return record.input.clone();
        };
        // Node ids hold no '.', so the first segment is the node; no path reads it whole.
        let (dep, path) = dep.split_once('.').unwrap_or((dep, ""));
        // A node of the reader's loop: the reader's own pass.
        let result = gather_node(
            def,
            record,
            &dep_uid(record, &groups, node_id, pass, dep),
            results,
        );
        path.split_terminator('.')
            .try_fold(result, |mut v, seg| v.get_mut(seg).map(Value::take))
            .unwrap_or(Value::Null)
    };

    match &node_def.input.from {
        crate::types::InputFrom::One(from) => gather_one(from),
        crate::types::InputFrom::Many(sources) => {
            // Join: gather each `node:<id>` into a field keyed by the read as
            // written (`plan` or `plan.summary`), so a synthesis node can read
            // every dependency it declared (a single `from` could only deliver
            // one — the silent-data-loss footgun).
            let mut obj = serde_json::Map::new();
            for src in sources {
                if let Some(dep) = src.strip_prefix("node:") {
                    obj.insert(dep.to_string(), gather_one(src));
                }
                // Non-`node:` entries are rejected at workflow::start; ignore here.
            }
            Value::Object(obj)
        }
    }
}

/// The result at `uid` (a node, a loop pass, or a fanout group): a fanout group's
/// children as an array in NUMERIC order, else the uid's own result. A uid without
/// a result (unfinished, skipped, or failed with `on_error: continue`) reads as `null`.
fn gather_node(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    uid: &str,
    results: &BTreeMap<String, Value>,
) -> Value {
    let read = |uid: &str| results.get(uid).cloned().unwrap_or(Value::Null);
    let skipped = record
        .nodes
        .get(uid)
        .is_some_and(|cp| cp.state == NodeState::Skipped);
    let node_id = uid.split('#').next().unwrap_or(uid);
    if def
        .nodes
        .get(node_id)
        .and_then(|n| n.fanout.as_ref())
        .is_some()
        && !skipped
    {
        Value::Array(fanned_uids(record, uid).iter().map(|u| read(u)).collect())
    } else {
        read(uid)
    }
}

/// The run's result from `output.from`: one node's result as is, or an object keyed
/// by node id for the array form. Never the run input, even for a bare id.
pub fn gather_output(
    def: &WorkflowDef,
    record: &WorkflowRunRecord,
    results: &BTreeMap<String, Value>,
) -> Value {
    let ids = def.output.from.node_ids();
    let groups = loop_groups(def);
    // Each node's last pass (a fanout node: the copies of its loop's last pass).
    let last = |id: &str| {
        let uid = iter_uid(id, loop_pass(record, &groups, id));
        gather_node(def, record, &uid, results)
    };
    match &def.output.from {
        OutputFrom::One(_) => last(ids[0]),
        OutputFrom::Many(_) => Value::Object(
            ids.into_iter()
                .map(|id| (id.to_string(), last(id)))
                .collect(),
        ),
    }
}

/// Compute the current quiescence state of a workflow run.
///
/// Evaluation order (first matching rule wins):
/// 1. `record.abort` → `Cancelled`
/// 2. Any node *in the required set* (or a fanned item of one) is `Failed`/`Cancelled`
///    and not `on_error: continue` → `Failed`; a required stage of an item-by-item
///    chain that failed to expand → `Failed` whatever its `on_error`
/// 3. Every required node (every `#i` of every pass of a required fanned node, every
///    pass of a loop node) is settled (`is_settled`) → `Completed`
/// 4. Otherwise → `AwaitingNodes`
///
/// Orphan-branch state (nodes not in the transitive closure of the output node) never
/// blocks or fails the run.
pub fn quiescence(def: &WorkflowDef, record: &WorkflowRunRecord) -> RunStatus {
    if record.abort {
        return RunStatus::Cancelled;
    }
    let required = required_set(def);
    let groups = loop_groups(def);
    // The fanout nodes of an item-by-item chain.
    let stages: BTreeSet<&str> = def
        .nodes
        .keys()
        .filter_map(|n| follows(def, n).map(|s| [n.as_str(), s]))
        .flatten()
        .collect();

    let mut all_done = true;
    for node_id in &required {
        let tolerant = tolerant(def, node_id);
        let is_fanout = def
            .nodes
            .get(node_id.as_str())
            .map(|n| n.fanout.is_some())
            .unwrap_or(false);
        // Expand a required node to the uids that actually carry state: a fanout
        // node contributes all its #i items of every pass, a normal node every
        // materialized pass.
        let mut uids = Vec::new();
        if is_fanout {
            for group in fanout_groups(record, &groups, node_id) {
                // A required fanout that hasn't expanded yet is not done. An expanded-empty
                // fanout (fanout_src entry present, zero items) is vacuously Done, so only an
                // *un-expanded* fanout blocks completion.
                if !record.fanout_src.contains_key(&group) {
                    all_done = false;
                    continue;
                }
                // A group-uid Failed/Cancelled checkpoint marks a fanout that failed to
                // expand (over path unresolvable / oversized). On a stage `on_error` is
                // about items, so the array fails the run whatever it says.
                if (!tolerant || stages.contains(node_id.as_str()))
                    && matches!(
                        record.nodes.get(&group).map(|c| c.state),
                        Some(NodeState::Failed) | Some(NodeState::Cancelled)
                    )
                {
                    return RunStatus::Failed;
                }
                uids.extend(fanned_uids(record, &group));
            }
        } else {
            uids.extend((0..=last_pass(record, node_id)).map(|k| iter_uid(node_id, k)));
        }
        for uid in uids {
            match record.nodes.get(&uid).map(|c| c.state) {
                Some(s) if is_settled(s, tolerant) => {}
                Some(NodeState::Failed) | Some(NodeState::Cancelled) => return RunStatus::Failed,
                _ => all_done = false, // Pending / Running / unstarted
            }
        }
    }
    if all_done {
        RunStatus::Completed
    } else {
        RunStatus::AwaitingNodes
    }
}

/// Reject a definition whose `depends_on` edges contain a cycle (would hang forever).
pub fn validate_acyclic(def: &WorkflowDef) -> Result<(), String> {
    // DFS with a recursion stack; colors: 0=unvisited,1=on-stack,2=done.
    let mut color: std::collections::HashMap<&str, u8> = std::collections::HashMap::new();
    fn visit<'a>(
        node: &'a str,
        def: &'a WorkflowDef,
        color: &mut std::collections::HashMap<&'a str, u8>,
    ) -> Result<(), String> {
        match color.get(node) {
            Some(2) => return Ok(()),
            Some(1) => return Err(format!("cycle through node {node}")),
            _ => {}
        }
        color.insert(node, 1);
        if let Some(n) = def.nodes.get(node) {
            for dep in &n.depends_on {
                if !def.nodes.contains_key(dep) {
                    return Err(format!("node {node} depends on unknown node {dep}"));
                }
                visit(dep, def, color)?;
            }
        }
        color.insert(node, 2);
        Ok(())
    }
    for node in def.nodes.keys() {
        visit(node, def, &mut color)?;
    }
    Ok(())
}

/// The output node(s) plus the transitive closure of their `depends_on` (node_ids);
/// a node of a loop also brings its loop node.
pub fn required_set(def: &WorkflowDef) -> BTreeSet<String> {
    let groups = loop_groups(def);
    let mut req = BTreeSet::new();
    let mut stack: Vec<String> = def
        .output
        .from
        .node_ids()
        .into_iter()
        .map(str::to_string)
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(n) = stack.pop() {
        if !seen.insert(n.clone()) {
            continue;
        }
        req.insert(n.clone());
        // A body node's last pass is known only when its loop ends.
        if let Some(loop_id) = groups.get(n.as_str()) {
            stack.push(loop_id.to_string());
        }
        if let Some(node) = def.nodes.get(&n) {
            for dep in &node.depends_on {
                stack.push(dep.clone());
            }
        }
    }
    req
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    // -----------------------------------------------------------------------
    // Test helpers: the 3-node plan → read (fanout) → synthesize example
    // -----------------------------------------------------------------------

    fn def() -> WorkflowDef {
        use crate::types::{AgentSpec, FanoutSpec, InputSpec, NodeDef, OutputRef, WorkflowDef};
        let mut nodes = BTreeMap::new();

        nodes.insert(
            "plan".to_string(),
            NodeDef {
                agent: AgentSpec {
                    model: "claude-opus-4-8".to_string(),
                    output: Some(json!({"type":"json"})),
                    ..Default::default()
                },
                input: InputSpec {
                    from: "run_input".into(),
                    template: Some("List the docs to read for: {{topic}}".to_string()),
                },
                ..Default::default()
            },
        );

        nodes.insert(
            "read".to_string(),
            NodeDef {
                agent: AgentSpec {
                    model: "claude-haiku-4-5".to_string(),
                    output: Some(json!({"type":"json"})),
                    ..Default::default()
                },
                input: InputSpec {
                    from: "fanout_item".into(),
                    template: Some("Read and summarize: {{item}}".to_string()),
                },
                depends_on: vec!["plan".to_string()],
                fanout: Some(FanoutSpec {
                    over: "node:plan.docs".to_string(),
                    items: None,
                }),
                ..Default::default()
            },
        );

        nodes.insert(
            "synthesize".to_string(),
            NodeDef {
                agent: AgentSpec {
                    model: "claude-opus-4-8".to_string(),
                    output: Some(json!({"type":"json"})),
                    ..Default::default()
                },
                input: InputSpec {
                    from: "node:read".into(),
                    template: Some("Synthesize from: {{results}}".to_string()),
                },
                depends_on: vec!["read".to_string()],
                ..Default::default()
            },
        );

        WorkflowDef {
            version: 1,
            nodes,
            output: OutputRef {
                from: "node:synthesize".into(),
            },
            default_functions: None,
            max_concurrency: None,
            accept: None,
        }
    }

    fn record() -> WorkflowRunRecord {
        WorkflowRunRecord {
            run_id: "run_test".to_string(),
            step: 0,
            status: RunStatus::Running,
            abort: false,
            paused: false,
            def_ref: "run_test".to_string(),
            input: json!({"topic": "rust"}),
            nodes: BTreeMap::new(),
            fanout_src: BTreeMap::new(),
            result: None,
            result_error: None,
            notify: None,
            budget: None,
            caller_session_id: None,
            caller_fs_root: None,
            title: None,
            from_run: None,
            idem_key: None,
            usage: Default::default(),
            loop_ends: Vec::new(),
            acceptance: None,
            profile_digests: BTreeMap::new(),
            activity_context: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn done_checkpoint() -> NodeCheckpoint {
        NodeCheckpoint {
            state: NodeState::Done,
            ..Default::default()
        }
    }

    // -----------------------------------------------------------------------
    // Tests from the brief
    // -----------------------------------------------------------------------

    #[test]
    fn frontier_starts_with_root_node() {
        assert_eq!(ready_frontier(&def(), &record()), vec!["plan".to_string()]);
    }

    #[test]
    fn fanout_expands_from_frozen_source_in_numeric_order() {
        let (d, mut r) = (def(), record());
        r.nodes.insert("plan".into(), done_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs":["a","b"]}));
        let expanded = expand_ready_fanouts(&d, &mut r, &results);
        assert_eq!(expanded, vec!["read".to_string()]);
        assert_eq!(r.fanout_src["read"], vec![json!("a"), json!("b")]);
        assert_eq!(
            fanned_uids(&r, "read"),
            vec!["read#0".to_string(), "read#1".to_string()]
        );
    }

    #[test]
    fn barrier_node_not_ready_until_all_fanned_items_done() {
        let (d, mut r) = (def(), record());

        // Expand read fanout with 2 items.
        r.nodes.insert("plan".into(), done_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs":["a","b"]}));
        expand_ready_fanouts(&d, &mut r, &results);

        // Mark read#0 Done but NOT read#1.
        r.nodes.insert("read#0".into(), done_checkpoint());
        // read#1 remains Pending (set by expand_ready_fanouts).

        // synthesize depends on "read"; barrier must not be satisfied yet.
        assert!(
            !deps_done(&d, &r, "synthesize"),
            "synthesize should not be ready yet"
        );
        let frontier = ready_frontier(&d, &r);
        assert!(
            !frontier.contains(&"synthesize".to_string()),
            "synthesize must not appear in frontier until all read#i are Done"
        );

        // Now mark read#1 Done too.
        r.nodes.insert("read#1".into(), done_checkpoint());
        assert!(
            deps_done(&d, &r, "synthesize"),
            "synthesize should now be ready"
        );
        let frontier2 = ready_frontier(&d, &r);
        assert!(
            frontier2.contains(&"synthesize".to_string()),
            "synthesize must appear in frontier once all read#i are Done"
        );
    }

    // -----------------------------------------------------------------------
    // Additional correctness tests
    // -----------------------------------------------------------------------

    #[test]
    fn resolve_over_path_returns_array() {
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs":["x","y","z"]}));
        let arr = resolve_over_path("node:plan.docs", "plan", &results);
        assert_eq!(arr, Ok(vec![json!("x"), json!("y"), json!("z")]));
    }

    #[test]
    fn resolve_over_path_walks_a_field_named_result() {
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"result": [1, 2], "items": [9]}));
        assert_eq!(
            resolve_over_path("node:plan.result", "plan", &results),
            Ok(vec![json!(1), json!(2)])
        );
    }

    #[test]
    fn resolve_over_path_errs_for_non_array_naming_the_type() {
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": "not-an-array"}));
        let err = resolve_over_path("node:plan.docs", "plan", &results).unwrap_err();
        assert!(
            err.contains("not an array"),
            "should name the shape problem: {err}"
        );
        assert!(err.contains("string"), "should name the actual type: {err}");
    }

    #[test]
    fn resolve_over_path_errs_for_missing_key_listing_present_keys() {
        let mut results = BTreeMap::new();
        results.insert(
            "draft".to_string(),
            json!({"blog_post": "...", "title": "t"}),
        );
        let err = resolve_over_path("node:draft.rewrite_priority", "draft", &results).unwrap_err();
        assert!(
            err.contains("rewrite_priority"),
            "names the missing segment: {err}"
        );
        assert!(err.contains("produced keys"), "lists what WAS there: {err}");
        assert!(err.contains("blog_post"), "shows the real keys: {err}");
        assert!(
            !err.contains("10000"),
            "must NOT misleadingly mention a size cap: {err}"
        );
    }

    #[test]
    fn resolve_over_path_errs_for_missing_node() {
        let results: BTreeMap<String, Value> = BTreeMap::new();
        let err = resolve_over_path("node:plan.docs", "plan", &results).unwrap_err();
        assert!(
            err.contains("no result in scope"),
            "should name the missing node: {err}"
        );
    }

    #[test]
    fn fanned_uids_empty_when_not_expanded() {
        let r = record();
        assert_eq!(fanned_uids(&r, "read"), Vec::<String>::new());
    }

    #[test]
    fn expand_ready_fanouts_idempotent() {
        let (d, mut r) = (def(), record());
        r.nodes.insert("plan".into(), done_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs":["a","b","c"]}));

        let first = expand_ready_fanouts(&d, &mut r, &results);
        let second = expand_ready_fanouts(&d, &mut r, &results);

        assert_eq!(first, vec!["read".to_string()]);
        assert!(second.is_empty(), "second call must be a no-op");
        // Snapshot must still have 3 items.
        assert_eq!(r.fanout_src["read"].len(), 3);
    }

    #[test]
    fn fanout_items_use_numeric_not_lexical_order() {
        let (d, mut r) = (def(), record());
        r.nodes.insert("plan".into(), done_checkpoint());
        // 11 items so that lexical order "read#10" < "read#2" would differ from numeric.
        let items: Vec<Value> = (0..11).map(|i| json!(i)).collect();
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": items}));
        expand_ready_fanouts(&d, &mut r, &results);

        let uids = fanned_uids(&r, "read");
        assert_eq!(uids[0], "read#0");
        assert_eq!(uids[1], "read#1");
        assert_eq!(uids[9], "read#9");
        assert_eq!(uids[10], "read#10");
        // Numeric: read#10 must be last, not between read#1 and read#2.
        let pos2 = uids.iter().position(|u| u == "read#2").unwrap();
        let pos10 = uids.iter().position(|u| u == "read#10").unwrap();
        assert!(
            pos2 < pos10,
            "read#2 must come before read#10 in numeric order"
        );
    }

    #[test]
    fn frontier_does_not_include_fanout_node_id_before_expansion() {
        let (d, mut r) = (def(), record());
        // plan is done, but read has not been expanded yet.
        r.nodes.insert("plan".into(), done_checkpoint());
        let frontier = ready_frontier(&d, &r);
        // "read" itself must not appear; its items (read#0, read#1) also not yet.
        assert!(!frontier.contains(&"read".to_string()));
    }

    #[test]
    fn frontier_includes_pending_fanout_items_after_expansion() {
        let (d, mut r) = (def(), record());
        r.nodes.insert("plan".into(), done_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs":["a","b"]}));
        expand_ready_fanouts(&d, &mut r, &results);

        let frontier = ready_frontier(&d, &r);
        assert!(frontier.contains(&"read#0".to_string()));
        assert!(frontier.contains(&"read#1".to_string()));
    }

    // -----------------------------------------------------------------------
    // Task 4 tests
    // -----------------------------------------------------------------------

    fn failed_checkpoint() -> NodeCheckpoint {
        NodeCheckpoint {
            state: NodeState::Failed,
            ..Default::default()
        }
    }

    fn running_checkpoint() -> NodeCheckpoint {
        NodeCheckpoint {
            state: NodeState::Running,
            ..Default::default()
        }
    }

    #[test]
    fn fan_in_gathers_results_in_numeric_order_not_lexical() {
        let (d, mut r) = (def(), record());

        // Expand read fanout with 11 items so lexical order (read#10 < read#2) would differ.
        r.nodes.insert("plan".into(), done_checkpoint());
        let items: Vec<Value> = (0..11).map(|i| json!(i)).collect();
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": items}));
        expand_ready_fanouts(&d, &mut r, &results);

        // Mark all read#i Done and put their results in the map.
        for i in 0..11u32 {
            let uid = node_uid("read", Some(i));
            r.nodes.insert(uid.clone(), done_checkpoint());
            results.insert(uid, json!({"summary": i}));
        }

        // synthesize has input.from = "node:read" — gather_input should fan-in.
        let gathered = gather_input(&d, &r, "synthesize", &results);
        let arr = gathered.as_array().expect("expected a JSON array");
        assert_eq!(arr.len(), 11);
        // Element at index 2 must be the result of read#2.
        assert_eq!(arr[2], json!({"summary": 2}));
        // Element at index 10 must be the result of read#10 (not lexical last).
        assert_eq!(arr[10], json!({"summary": 10}));
        // Prove numeric vs lexical: index 2 comes before index 10 in the array.
        // (In lexical order "read#10" sorts before "read#2", so arr[2] would have been summary 10.)
        assert_ne!(
            arr[2],
            json!({"summary": 10}),
            "lexical order would have placed read#10 at position 2"
        );
    }

    #[test]
    fn many_input_gathers_each_dep_into_keyed_object() {
        use crate::types::{AgentSpec, InputSpec, NodeDef, OutputRef};
        let agent = || AgentSpec {
            model: "m".to_string(),
            output: Some(json!({"type":"json"})),
            ..Default::default()
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "b".to_string(),
            NodeDef {
                agent: agent(),
                input: InputSpec {
                    from: "run_input".into(),
                    template: None,
                },
                ..Default::default()
            },
        );
        nodes.insert(
            "c".to_string(),
            NodeDef {
                agent: agent(),
                input: InputSpec {
                    from: "run_input".into(),
                    template: None,
                },
                ..Default::default()
            },
        );
        nodes.insert(
            "join".to_string(),
            NodeDef {
                agent: agent(),
                input: InputSpec {
                    from: InputFrom::Many(vec!["node:b".to_string(), "node:c".to_string()]),
                    template: None,
                },
                depends_on: vec!["b".to_string(), "c".to_string()],
                ..Default::default()
            },
        );
        let d = WorkflowDef {
            version: 1,
            nodes,
            output: OutputRef {
                from: "node:join".into(),
            },
            default_functions: None,
            max_concurrency: None,
            accept: None,
        };
        let r = record();
        let mut results = BTreeMap::new();
        results.insert("b".to_string(), json!({"draft": "hello"}));
        results.insert("c".to_string(), json!({"review": "ok"}));

        // The join reads BOTH deps — each keyed by its node id (a single `from`
        // could only have delivered one of them).
        let gathered = gather_input(&d, &r, "join", &results);
        assert_eq!(
            gathered,
            json!({"b": {"draft": "hello"}, "c": {"review": "ok"}})
        );
    }

    #[test]
    fn quiescence_completed_only_when_output_done_and_nothing_running() {
        let (d, mut r) = (def(), record());

        // Set up: plan Done, read fanout expanded and all Done, synthesize Running.
        r.nodes.insert("plan".into(), done_checkpoint());
        let items: Vec<Value> = (0..2).map(|i| json!(i)).collect();
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": items}));
        expand_ready_fanouts(&d, &mut r, &results);
        r.nodes.insert("read#0".into(), done_checkpoint());
        r.nodes.insert("read#1".into(), done_checkpoint());

        // Output node (synthesize) is Running → must be AwaitingNodes.
        r.nodes.insert("synthesize".into(), running_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);

        // Flip synthesize to Done → must be Completed.
        r.nodes.insert("synthesize".into(), done_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn quiescence_cancelled_on_abort_and_failed_on_node_failure() {
        let (d, mut r) = (def(), record());

        // abort=true → Cancelled, regardless of node states.
        r.abort = true;
        assert_eq!(quiescence(&d, &r), RunStatus::Cancelled);

        // abort=false but a node has failed → Failed.
        r.abort = false;
        r.nodes.insert("plan".into(), failed_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn validate_acyclic_accepts_a_diamond() {
        // a -> b, a -> c, b -> d, c -> d
        let d: WorkflowDef = serde_json::from_value(serde_json::json!({
            "version":1, "output":{"from":"node:d"}, "nodes":{
              "a":{"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"run_input","template":"t"}},
              "b":{"depends_on":["a"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:a","template":"t"}},
              "c":{"depends_on":["a"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:a","template":"t"}},
              "d":{"depends_on":["b","c"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:b","template":"t"}}
            }})).unwrap();
        assert!(validate_acyclic(&d).is_ok());
    }

    #[test]
    fn validate_acyclic_rejects_a_cycle() {
        // b -> c, c -> b
        let d: WorkflowDef = serde_json::from_value(serde_json::json!({
            "version":1, "output":{"from":"node:b"}, "nodes":{
              "b":{"depends_on":["c"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:c","template":"t"}},
              "c":{"depends_on":["b"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:b","template":"t"}}
            }})).unwrap();
        assert!(validate_acyclic(&d).is_err());
    }

    #[test]
    fn required_set_is_output_transitive_closure_only() {
        // a -> b -> d (required); a -> orphan (NOT required by output d)
        let d: WorkflowDef = serde_json::from_value(serde_json::json!({
            "version":1, "output":{"from":"node:d"}, "nodes":{
              "a":{"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"run_input","template":"t"}},
              "b":{"depends_on":["a"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:a","template":"t"}},
              "d":{"depends_on":["b"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:b","template":"t"}},
              "orphan":{"depends_on":["a"],"agent":{"model":"m","output":{"type":"json"}},"input":{"from":"node:a","template":"t"}}
            }})).unwrap();
        let req = required_set(&d);
        assert!(req.contains("a") && req.contains("b") && req.contains("d"));
        assert!(!req.contains("orphan"));
    }

    // -----------------------------------------------------------------------
    // Empty-fanout vacuous-completion tests (TDD — written before the fix)
    // -----------------------------------------------------------------------

    /// Minimal 3-node def: a (normal) → b (fanout over node:a.items) → c (normal).
    /// Output: node:c.
    fn empty_fanout_def() -> WorkflowDef {
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "output": {"from": "node:c"},
            "nodes": {
                "a": {
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "run_input", "template": "t"},
                    "depends_on": []
                },
                "b": {
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "fanout_item", "template": "t"},
                    "depends_on": ["a"],
                    "fanout": {"over": "node:a.items"}
                },
                "c": {
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "node:b", "template": "t"},
                    "depends_on": ["b"]
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn deps_done_true_for_dependent_of_empty_fanout() {
        let d = empty_fanout_def();
        let mut r = record();
        // a is Done.
        r.nodes.insert("a".into(), done_checkpoint());
        // b was expanded to zero items — no b#i checkpoints inserted.
        r.fanout_src.insert("b".into(), vec![]);
        // c depends on b; b was expanded-empty → vacuously Done.
        assert!(
            deps_done(&d, &r, "c"),
            "deps_done must be true for c when b's fanout was expanded to empty"
        );
    }

    #[test]
    fn quiescence_completes_with_empty_required_fanout() {
        let d = empty_fanout_def();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.fanout_src.insert("b".into(), vec![]);
        r.nodes.insert("c".into(), done_checkpoint());
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::Completed,
            "quiescence must be Completed when b expanded to empty and c is Done"
        );
    }

    #[test]
    fn quiescence_awaits_unexpanded_fanout() {
        let d = empty_fanout_def();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        // NO fanout_src entry for b — not yet expanded.
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::AwaitingNodes,
            "quiescence must be AwaitingNodes when b has not been expanded yet"
        );
    }

    /// A required fanout whose source is Done but whose `over` doesn't resolve to
    /// an array must FAIL the run, not park it in AwaitingNodes forever.
    #[test]
    fn fanout_over_non_array_fails_run_instead_of_hanging() {
        let d = empty_fanout_def();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        // a's result has `items` as a non-array → `over` can't resolve to an array.
        let mut results = BTreeMap::new();
        results.insert("a".to_string(), json!({"items": "not-an-array"}));

        let expanded = expand_ready_fanouts(&d, &mut r, &results);
        assert_eq!(
            expanded,
            vec!["b".to_string()],
            "b is marked failed-to-expand"
        );
        assert_eq!(
            r.nodes.get("b").map(|c| c.state),
            Some(NodeState::Failed),
            "a base-id Failed checkpoint marks the failed fanout"
        );
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::Failed,
            "run must fail (not hang) when a required fanout cannot expand"
        );
        assert_eq!(
            r.nodes["b"].result_error.as_deref(),
            Some("fanout 'b' over 'a.items': value at path is string (not an array)")
        );
    }

    /// `draft` → `critic` (fanout over a written array, reading `draft`) → `final`.
    fn critics_def(reads: bool) -> WorkflowDef {
        let mut d: WorkflowDef = serde_json::from_value(json!({
            "nodes": {
                "draft": {"agent": {}, "input": {"from": "run_input"}},
                "critic": {"agent": {}, "input": {"from": "node:draft"}, "depends_on": ["draft"],
                           "fanout": {"items": ["security", "cost"]}},
                "final": {"agent": {}, "input": {"from": "node:critic"}, "depends_on": ["critic"]}
            },
            "output": {"from": "node:final"}
        }))
        .unwrap();
        if !reads {
            let critic = d.nodes.get_mut("critic").unwrap();
            critic.input.from = "fanout_item".into();
            critic.depends_on.clear();
        }
        d
    }

    #[test]
    fn written_array_expands_at_once_without_reads() {
        let d = critics_def(false);
        let mut r = record();
        assert_eq!(
            expand_ready_fanouts(&d, &mut r, &BTreeMap::new()),
            vec!["critic".to_string()]
        );
        assert_eq!(
            r.fanout_src["critic"],
            vec![json!("security"), json!("cost")]
        );
        assert_eq!(
            fanned_uids(&r, "critic"),
            vec!["critic#0".to_string(), "critic#1".to_string()]
        );
    }

    #[test]
    fn written_array_waits_for_its_reads() {
        let d = critics_def(true);
        let mut r = record();
        assert!(expand_ready_fanouts(&d, &mut r, &BTreeMap::new()).is_empty());
        r.nodes.insert("draft".into(), done_checkpoint());
        assert_eq!(
            expand_ready_fanouts(&d, &mut r, &BTreeMap::new()),
            vec!["critic".to_string()]
        );
    }

    #[test]
    fn path_fanout_with_reads_waits_for_source_and_reads() {
        let mut d = def();
        d.nodes.insert(
            "spec".into(),
            serde_json::from_value(json!({"agent": {}, "input": {"from": "run_input"}})).unwrap(),
        );
        let read = d.nodes.get_mut("read").unwrap();
        read.input.from = "node:spec".into();
        read.depends_on.push("spec".into());
        let mut r = record();
        let results = BTreeMap::from([("plan".to_string(), json!({"docs": ["a"]}))]);
        r.nodes.insert("plan".into(), done_checkpoint());
        assert!(expand_ready_fanouts(&d, &mut r, &results).is_empty());
        r.nodes.insert("spec".into(), done_checkpoint());
        assert_eq!(
            expand_ready_fanouts(&d, &mut r, &results),
            vec!["read".to_string()]
        );
    }

    #[test]
    fn written_array_over_the_cap_names_its_own_array() {
        let mut d = critics_def(false);
        d.nodes
            .get_mut("critic")
            .unwrap()
            .fanout
            .as_mut()
            .unwrap()
            .items = Some(vec![json!(0); MAX_FANOUT_ITEMS + 1]);
        let mut r = record();
        expand_ready_fanouts(&d, &mut r, &BTreeMap::new());
        assert_eq!(
            r.nodes["critic"].result_error.as_deref(),
            Some(
                "fanout 'critic' over its own array: array has 10001 items, exceeds the cap of 10000"
            )
        );
    }

    #[test]
    fn reader_of_written_array_fanout_gets_results_in_written_order() {
        let d = critics_def(true);
        let mut r = record();
        r.nodes.insert("draft".into(), done_checkpoint());
        expand_ready_fanouts(&d, &mut r, &BTreeMap::new());
        let results = BTreeMap::from([
            ("critic#1".to_string(), json!("on cost")),
            ("critic#0".to_string(), json!("on security")),
        ]);
        assert_eq!(
            gather_input(&d, &r, "final", &results),
            json!(["on security", "on cost"])
        );
    }

    // -----------------------------------------------------------------------
    // Task 2: transitive multi-sink quiescence helpers and tests
    // -----------------------------------------------------------------------

    /// Returns the Task-1 required_set def: a -> b -> d (output), a -> orphan (not required).
    fn def_with_orphan() -> WorkflowDef {
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "output": {"from": "node:d"},
            "nodes": {
                "a": {
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "run_input", "template": "t"}
                },
                "b": {
                    "depends_on": ["a"],
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "node:a", "template": "t"}
                },
                "d": {
                    "depends_on": ["b"],
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "node:b", "template": "t"}
                },
                "orphan": {
                    "depends_on": ["a"],
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "node:a", "template": "t"}
                }
            }
        }))
        .unwrap()
    }

    #[test]
    fn quiescence_ignores_orphan_branch_failure() {
        // required: a->b->d (all Done). orphan Failed. Run should be Completed, not Failed.
        let d = def_with_orphan();
        let mut r = record();
        for n in ["a", "b", "d"] {
            r.nodes.insert(n.into(), done_checkpoint());
        }
        r.nodes.insert("orphan".into(), failed_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn quiescence_fails_on_required_branch_failure() {
        let d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), failed_checkpoint()); // b is required by output d
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn quiescence_awaits_while_a_required_node_runs() {
        let d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), running_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
    }

    fn pending_send_retry() -> NodeCheckpoint {
        NodeCheckpoint {
            session_id: Some("wf_run_test_b@r0".into()),
            result_error: Some("send failed: invocation timed out".into()),
            send_failed_at: Some(1),
            ..Default::default()
        }
    }

    #[test]
    fn ready_frontier_includes_pending_checkpoint_of_normal_node() {
        let d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), pending_send_retry());
        r.nodes.insert("orphan".into(), running_checkpoint());
        assert_eq!(ready_frontier(&d, &r), vec!["b".to_string()]);
    }

    #[test]
    fn quiescence_does_not_fail_on_pending_with_error() {
        let d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), pending_send_retry());
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
    }

    // -----------------------------------------------------------------------
    // on_error: continue, and output.from as an array
    // -----------------------------------------------------------------------

    fn continue_on(d: &mut WorkflowDef, ids: &[&str]) {
        for id in ids {
            d.nodes.get_mut(*id).unwrap().on_error = OnError::Continue;
        }
    }

    fn cancelled_checkpoint() -> NodeCheckpoint {
        NodeCheckpoint {
            state: NodeState::Cancelled,
            result_error: Some("cancelled".into()),
            ..Default::default()
        }
    }

    /// Three independent text nodes x, y, z plus an orphan; `output.from` as given.
    fn independent_def(output_from: Value) -> WorkflowDef {
        serde_json::from_value(json!({
            "output": {"from": output_from},
            "nodes": {
                "x": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
                "y": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
                "z": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
                "orphan": {"agent": {"model": "m"}, "input": {"from": "run_input"}}
            }
        }))
        .unwrap()
    }

    #[test]
    fn deps_done_true_when_failed_dep_continues() {
        let mut d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), failed_checkpoint());
        assert!(!deps_done(&d, &r, "d"), "a strict failed dep blocks");
        continue_on(&mut d, &["b"]);
        assert!(deps_done(&d, &r, "d"));
        assert!(ready_frontier(&d, &r).contains(&"d".to_string()));
    }

    #[test]
    fn cancelled_node_with_continue_settles() {
        assert!(is_settled(NodeState::Cancelled, true));
        assert!(!is_settled(NodeState::Cancelled, false));
        assert!(!is_settled(NodeState::Running, true));
        assert!(!is_settled(NodeState::Pending, true));
        let mut d = def_with_orphan();
        continue_on(&mut d, &["b"]);
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), cancelled_checkpoint());
        assert!(deps_done(&d, &r, "d"));
    }

    #[test]
    fn quiescence_completes_when_required_failure_continues() {
        let mut d = def_with_orphan();
        continue_on(&mut d, &["b"]);
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), failed_checkpoint());
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::AwaitingNodes,
            "d still to run"
        );
        r.nodes.insert("d".into(), running_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
        r.nodes.insert("d".into(), done_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);

        // The output node itself failing with continue also completes the run.
        continue_on(&mut d, &["d"]);
        r.nodes.insert("d".into(), failed_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn quiescence_tolerates_failed_fanout_item_with_continue() {
        let mut d = def();
        continue_on(&mut d, &["read"]);
        let mut r = record();
        r.nodes.insert("plan".into(), done_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": ["a", "b", "c"]}));
        expand_ready_fanouts(&d, &mut r, &results);
        r.nodes.insert("read#0".into(), done_checkpoint());
        r.nodes.insert("read#1".into(), failed_checkpoint());
        r.nodes.insert("read#2".into(), running_checkpoint());
        results.insert("read#0".into(), json!("v0"));
        assert!(!deps_done(&d, &r, "synthesize"), "read#2 still running");
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);

        r.nodes.insert("read#2".into(), done_checkpoint());
        results.insert("read#2".into(), json!("v2"));
        assert!(deps_done(&d, &r, "synthesize"));
        assert_eq!(
            gather_input(&d, &r, "synthesize", &results),
            json!(["v0", null, "v2"]),
            "fan-in keeps positions"
        );
        r.nodes.insert("synthesize".into(), done_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn abort_wins_over_continue() {
        let mut d = def_with_orphan();
        continue_on(&mut d, &["a", "b", "d"]);
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), failed_checkpoint());
        r.abort = true;
        assert_eq!(quiescence(&d, &r), RunStatus::Cancelled);
    }

    #[test]
    fn gather_input_yields_null_for_failed_continue_dep() {
        let mut d = def_with_orphan();
        continue_on(&mut d, &["b"]);
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        r.nodes.insert("b".into(), failed_checkpoint());
        let mut results = BTreeMap::new();
        results.insert("a".to_string(), json!({"k": 1}));
        assert_eq!(gather_input(&d, &r, "d", &results), Value::Null);
        assert_ne!(gather_input(&d, &r, "d", &results), r.input);
    }

    #[test]
    fn gather_input_reads_text_dep_whole_as_string() {
        let mut d = def_with_orphan();
        d.nodes.get_mut("a").unwrap().agent.output = None;
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        let text = "Report.\n- point one\n- point two";
        let results = BTreeMap::from([("a".to_string(), json!(text))]);
        assert_eq!(gather_input(&d, &r, "b", &results), json!(text));
        d.nodes.get_mut("b").unwrap().input.from = InputFrom::Many(vec!["node:a".into()]);
        assert_eq!(gather_input(&d, &r, "b", &results), json!({ "a": text }));
    }

    #[test]
    fn gather_input_picks_a_field_by_path() {
        let mut d = def_with_orphan();
        let mut r = record();
        r.nodes.insert("a".into(), done_checkpoint());
        let a = json!({"k": {"n": 1}, "s": "x"});
        let results = BTreeMap::from([("a".to_string(), a.clone())]);
        let mut reads = |from: InputFrom| {
            d.nodes.get_mut("b").unwrap().input.from = from;
            gather_input(&d, &r, "b", &results)
        };
        assert_eq!(reads("node:a.k.n".into()), json!(1));
        assert_eq!(reads("node:a.gone".into()), Value::Null, "missing field");
        assert_eq!(reads("node:a.s.len".into()), Value::Null, "not an object");
        assert_eq!(
            reads(InputFrom::Many(vec!["node:a".into(), "node:a.s".into()])),
            json!({"a": a, "a.s": "x"}),
            "a join keys each read as written"
        );
    }

    #[test]
    fn failed_expansion_with_continue_gives_empty_array() {
        let mut d = empty_fanout_def();
        continue_on(&mut d, &["a", "b"]);
        let mut r = record();
        r.nodes.insert("a".into(), failed_checkpoint());
        let results = BTreeMap::new();
        assert_eq!(expand_ready_fanouts(&d, &mut r, &results), vec!["b"]);
        assert_eq!(
            r.nodes["b"].state,
            NodeState::Failed,
            "no result to fan over"
        );
        assert!(deps_done(&d, &r, "c"));
        assert_eq!(gather_input(&d, &r, "c", &results), json!([]));
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::AwaitingNodes,
            "c still to run"
        );
        r.nodes.insert("c".into(), done_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn tolerant_source_with_strict_fanout_consumer_fails_run() {
        let mut d = empty_fanout_def();
        continue_on(&mut d, &["a"]);
        let mut r = record();
        r.nodes.insert("a".into(), failed_checkpoint());
        expand_ready_fanouts(&d, &mut r, &BTreeMap::new());
        assert_eq!(r.nodes["b"].state, NodeState::Failed);
        assert!(!deps_done(&d, &r, "c"));
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn required_set_unions_output_array() {
        let d = independent_def(json!(["node:x", "y"]));
        let req = required_set(&d);
        assert_eq!(req, BTreeSet::from(["x".to_string(), "y".to_string()]));
        let d = def_with_orphan();
        let mut d2 = d.clone();
        d2.output.from = OutputFrom::Many(vec!["node:d".into(), "node:orphan".into()]);
        let req = required_set(&d2);
        for id in ["a", "b", "d", "orphan"] {
            assert!(req.contains(id), "{id}");
        }
        assert!(!required_set(&d).contains("orphan"));
    }

    #[test]
    fn gather_output_many_is_object_keyed_by_node() {
        let mut d = def();
        d.output.from = OutputFrom::Many(vec!["node:plan".into(), "node:read".into()]);
        let mut r = record();
        r.fanout_src.insert("read".into(), vec![json!(0), json!(1)]);
        let mut results = BTreeMap::new();
        results.insert("plan".to_string(), json!({"docs": [0, 1]}));
        results.insert("read#1".to_string(), json!("r1"));
        assert_eq!(
            gather_output(&d, &r, &results),
            json!({"plan": {"docs": [0, 1]}, "read": [null, "r1"]})
        );
    }

    #[test]
    fn gather_output_bare_id_matches_node_prefix() {
        let mut results = BTreeMap::new();
        results.insert("y".to_string(), json!("text y"));
        let r = record();
        let bare = gather_output(&independent_def(json!("y")), &r, &results);
        let prefixed = gather_output(&independent_def(json!("node:y")), &r, &results);
        assert_eq!(bare, json!("text y"));
        assert_eq!(bare, prefixed);
        // A bare id with no result is null, never the run input.
        let missing = gather_output(&independent_def(json!(["x"])), &r, &results);
        assert_eq!(missing, json!({"x": null}));
    }

    #[test]
    fn gather_output_one_keeps_bare_result() {
        let mut d = def();
        let mut r = record();
        r.fanout_src.insert("read".into(), vec![json!(0)]);
        let mut results = BTreeMap::new();
        results.insert("synthesize".to_string(), json!({"summary": "s"}));
        results.insert("read#0".to_string(), json!("r0"));
        assert_eq!(gather_output(&d, &r, &results), json!({"summary": "s"}));
        d.output.from = "node:read".into();
        assert_eq!(gather_output(&d, &r, &results), json!(["r0"]));
    }

    // -----------------------------------------------------------------------
    // Loops: w (work, text) → v (verify, json, loop body [w]) → out
    // -----------------------------------------------------------------------

    fn loop_def(max_repeats: u32) -> WorkflowDef {
        serde_json::from_value(json!({
            "nodes": {
                "w": {"agent": {"model": "m"}, "input": {"from": "run_input"}},
                "v": {
                    "agent": {"model": "m", "output": {"type": "json"}},
                    "input": {"from": "node:w"}, "depends_on": ["w"],
                    "loop": {"body": ["w"], "while": {"field": "verdict", "equals": "reject"},
                             "max_repeats": max_repeats}
                },
                "out": {"agent": {"model": "m"}, "input": {"from": "node:v"}, "depends_on": ["v"]}
            },
            "output": {"from": "node:out"}
        }))
        .expect("loop def")
    }

    fn set_done(
        r: &mut WorkflowRunRecord,
        results: &mut BTreeMap<String, Value>,
        uid: &str,
        value: Value,
    ) {
        r.nodes.insert(uid.to_string(), done_checkpoint());
        results.insert(uid.to_string(), value);
    }

    /// Pass 0 of `w` and `v` Done, `v` reading `verdict`.
    fn first_pass_done(verdict: &str) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "w", json!("work 0"));
        set_done(&mut r, &mut results, "v", json!({"verdict": verdict}));
        (r, results)
    }

    #[test]
    fn condition_holds_compares_field_by_equality() {
        let cond = LoopCondition {
            field: "review.verdict".into(),
            equals: Some("reject".into()),
            ..Default::default()
        };
        let holds = |v: Value| condition_holds(&cond, Some(&v));
        assert!(holds(json!({"review": {"verdict": "reject"}})));
        assert!(!holds(json!({"review": {"verdict": "pass"}})));
        assert!(!holds(json!({"review": {}})), "missing field");
        assert!(
            !holds(json!({"review": "reject"})),
            "not an object on the way"
        );
        assert!(!holds(json!(null)), "null result");
        assert!(!condition_holds(&cond, None), "no result");
        let flag = LoopCondition {
            field: "ok".into(),
            equals: Some("true".into()),
            ..Default::default()
        };
        assert!(
            !condition_holds(&flag, Some(&json!({"ok": true}))),
            "a non-string value never equals the string"
        );
    }

    #[test]
    fn condition_holds_for_each_operator_on_its_type_only() {
        let cond = |op: Value| -> LoopCondition {
            let mut c = json!({"field": "f"});
            c.as_object_mut()
                .unwrap()
                .extend(op.as_object().unwrap().clone());
            serde_json::from_value(c).unwrap()
        };
        let holds = |op: Value, f: Value| condition_holds(&cond(op), Some(&json!({"f": f})));
        // (operator, values that hold, values that do not: another value, another type, null)
        let cases = [
            (
                json!({"not_equals": "pass"}),
                vec![json!("reject")],
                vec![json!("pass"), json!(1), json!(null)],
            ),
            (
                json!({"in": ["a", "b"]}),
                vec![json!("a"), json!("b")],
                vec![json!("c"), json!(["a"]), json!(null)],
            ),
            (
                json!({"lt": 3}),
                vec![json!(2), json!(2.5)],
                vec![json!(3), json!("1"), json!(null)],
            ),
            (
                json!({"lte": 3}),
                vec![json!(3), json!(-1)],
                vec![json!(3.5), json!("3"), json!(null)],
            ),
            (
                json!({"gt": 0}),
                vec![json!(1), json!(0.1)],
                vec![json!(0), json!(true), json!(null)],
            ),
            (
                json!({"gte": 0}),
                vec![json!(0), json!(7)],
                vec![json!(-1), json!("0"), json!(null)],
            ),
            // 2^53: as f64, 2^53 + 1 rounds down to it; integers compare exactly.
            (
                json!({"gt": 9_007_199_254_740_992_u64}),
                vec![json!(9_007_199_254_740_993_u64), json!(u64::MAX)],
                vec![json!(9_007_199_254_740_992_u64), json!(-1), json!(null)],
            ),
            (
                json!({"lte": 9_007_199_254_740_992_u64}),
                vec![json!(9_007_199_254_740_992_u64), json!(i64::MIN)],
                vec![
                    json!(9_007_199_254_740_993_u64),
                    json!(u64::MAX),
                    json!(null),
                ],
            ),
            // A float threshold against an integer result compares without rounding.
            (
                json!({"gt": 9_007_199_254_740_992.0}),
                vec![json!(9_007_199_254_740_993_u64), json!(1e300)],
                vec![json!(9_007_199_254_740_992_u64), json!(-1), json!(null)],
            ),
            (
                json!({"lt": -2.5}),
                vec![json!(-3), json!(i64::MIN)],
                vec![json!(-2), json!(-2.5), json!(u64::MAX)],
            ),
            (
                json!({"is": true}),
                vec![json!(true)],
                vec![json!(false), json!("true"), json!(null)],
            ),
            (
                json!({"is": false}),
                vec![json!(false)],
                vec![json!(true), json!(0), json!(null)],
            ),
        ];
        for (op, yes, no) in cases {
            for v in yes {
                assert!(holds(op.clone(), v.clone()), "{op} on {v}");
            }
            for v in no {
                assert!(!holds(op.clone(), v.clone()), "{op} must not hold on {v}");
            }
            assert!(
                !condition_holds(&cond(op.clone()), Some(&json!({}))),
                "{op}: missing field"
            );
            assert!(!condition_holds(&cond(op.clone()), None), "{op}: no result");
        }
        assert!(
            !holds(json!({}), json!(1)),
            "a condition without an operator does not hold"
        );
    }

    #[test]
    fn stall_fires_after_passes_in_a_row_without_a_decrease() {
        let stall = StallSpec {
            field: "n".into(),
            passes: 2,
        };
        let results = |ns: &[Value]| -> BTreeMap<String, Value> {
            ns.iter()
                .enumerate()
                .map(|(k, n)| (iter_uid("v", k as u32), json!({"n": n})))
                .collect()
        };
        let fires = |ns: &[Value]| stalled(&stall, "v", ns.len() as u32 - 1, &results(ns));
        assert!(!fires(&[json!(5)]), "no previous pass");
        assert!(!fires(&[json!(5), json!(5)]), "one flat pass is not two");
        assert!(fires(&[json!(5), json!(5), json!(6)]), "flat then up");
        assert!(
            !fires(&[json!(5), json!(5), json!(4)]),
            "the last pass went down"
        );
        assert!(
            !fires(&[json!(5), json!(4), json!(4)]),
            "a decrease inside the window"
        );
        assert!(
            fires(&[json!(9), json!(4), json!(4), json!(4)]),
            "only the last two count"
        );
        assert!(
            fires(&[json!(5), json!(4), json!(null), json!("3")]),
            "a missing or non-number value counts as not down"
        );
        let one = StallSpec {
            field: "n".into(),
            passes: 1,
        };
        assert!(stalled(&one, "v", 1, &results(&[json!(3), json!(3)])));
        assert!(!stalled(&one, "v", 1, &results(&[json!(3), json!(2.5)])));
        let (big, bigger) = (
            json!(9_007_199_254_740_992_u64),
            json!(9_007_199_254_740_993_u64),
        );
        assert!(
            !stalled(&one, "v", 1, &results(&[bigger.clone(), big.clone()])),
            "2^53 + 1 to 2^53 went down"
        );
        assert!(stalled(&one, "v", 1, &results(&[big, bigger.clone()])));
        let big_float = json!(9_007_199_254_740_992.0);
        assert!(
            !stalled(&one, "v", 1, &results(&[bigger.clone(), big_float.clone()])),
            "2^53 + 1 to 2^53.0 went down"
        );
        assert!(stalled(&one, "v", 1, &results(&[big_float, bigger])));
    }

    #[test]
    fn quiet_passes_ends_the_loop_only_after_that_many_false_passes_in_a_row() {
        let mut d = loop_def(9);
        let spec = d.nodes.get_mut("v").unwrap().loop_spec.as_mut().unwrap();
        spec.quiet_passes = Some(2);
        // `open` stays equal across quiet passes: that is no stall.
        spec.stall = Some(StallSpec {
            field: "open".into(),
            passes: 1,
        });
        let passes = [
            ("reject", 3),
            ("pass", 3),
            ("reject", 2),
            ("pass", 2),
            ("pass", 2),
        ];
        let (mut r, mut results) = (record(), BTreeMap::new());
        for (k, (verdict, open)) in (0..).zip(passes) {
            set_done(&mut r, &mut results, &iter_uid("w", k), json!("work"));
            let v = json!({"verdict": verdict, "open": open});
            set_done(&mut r, &mut results, &iter_uid("v", k), v);
            let next = expand_ready_loops(&d, &mut r, &results);
            assert_eq!(next.is_empty(), k == 4, "after pass {k}");
        }
        let ends = loop_ends(&d, &r, &results, RunStatus::Completed);
        assert_eq!(
            (ends[0].reason, ends[0].passes),
            (LoopEndReason::Condition, 5)
        );
        // Unset, the first false pass ends it, as before.
        let spec = d.nodes.get_mut("v").unwrap().loop_spec.as_mut().unwrap();
        spec.quiet_passes = None;
        let (mut r, results) = first_pass_done("pass");
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert_eq!(
            loop_ends(&d, &r, &results, RunStatus::Completed)[0].reason,
            LoopEndReason::Condition
        );
    }

    #[test]
    fn a_stall_never_compares_a_pass_with_a_quiet_one() {
        let mut d = loop_def(9);
        let spec = d.nodes.get_mut("v").unwrap().loop_spec.as_mut().unwrap();
        spec.quiet_passes = Some(2);
        spec.stall = Some(StallSpec {
            field: "open".into(),
            passes: 1,
        });
        // (verdict, open) per pass; the pass after which the loop ends and why.
        let run = |passes: &[(&str, u32)]| {
            let (mut r, mut results) = (record(), BTreeMap::new());
            for (k, (verdict, open)) in (0..).zip(passes) {
                set_done(&mut r, &mut results, &iter_uid("w", k), json!("work"));
                let v = json!({"verdict": verdict, "open": open});
                set_done(&mut r, &mut results, &iter_uid("v", k), v);
                if expand_ready_loops(&d, &mut r, &results).is_empty() {
                    let ends = loop_ends(&d, &r, &results, RunStatus::Completed);
                    return (k, ends[0].reason);
                }
            }
            panic!("the loop did not end");
        };
        // 2 open after a quiet pass with 0 is no stall: the quiet pass starts the
        // stall count again, and the loop goes on until it is quiet twice.
        let busy_again = [
            ("reject", 3),
            ("pass", 0),
            ("reject", 2),
            ("reject", 1),
            ("pass", 0),
            ("pass", 0),
        ];
        assert_eq!(run(&busy_again), (5, LoopEndReason::Condition));
        // Two busy passes in a row that do not go down still stall.
        let stuck = [("reject", 3), ("pass", 0), ("reject", 2), ("reject", 2)];
        assert_eq!(run(&stuck), (3, LoopEndReason::Stall));
    }

    #[test]
    fn loop_stall_stop_ends_the_loop_while_the_condition_still_holds() {
        let mut d = loop_def(5);
        d.nodes
            .get_mut("v")
            .unwrap()
            .loop_spec
            .as_mut()
            .unwrap()
            .stall = Some(StallSpec {
            field: "open".into(),
            passes: 1,
        });
        let (mut r, mut results) = first_pass_done("reject");
        results.insert("v".into(), json!({"verdict": "reject", "open": 3}));
        assert_eq!(
            expand_ready_loops(&d, &mut r, &results),
            vec!["v"],
            "no previous pass yet"
        );
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(
            &mut r,
            &mut results,
            "v#it1",
            json!({"verdict": "reject", "open": 2}),
        );
        assert_eq!(
            expand_ready_loops(&d, &mut r, &results),
            vec!["v"],
            "went down"
        );
        set_done(&mut r, &mut results, "w#it2", json!("work 2"));
        set_done(
            &mut r,
            &mut results,
            "v#it2",
            json!({"verdict": "reject", "open": 2}),
        );
        assert!(
            expand_ready_loops(&d, &mut r, &results).is_empty(),
            "stalled"
        );
        assert!(!r.nodes.contains_key("v#it3"));
    }

    #[test]
    fn loop_runs_past_nine_repeats_and_reads_its_last_pass_by_number() {
        let d = loop_def(12);
        let (mut r, mut results) = first_pass_done("reject");
        for k in 1..=12u32 {
            assert_eq!(
                expand_ready_loops(&d, &mut r, &results),
                vec!["v"],
                "pass {k}"
            );
            set_done(&mut r, &mut results, &iter_uid("w", k), json!("work"));
            set_done(
                &mut r,
                &mut results,
                &iter_uid("v", k),
                json!({"verdict": "reject"}),
            );
        }
        assert!(
            expand_ready_loops(&d, &mut r, &results).is_empty(),
            "max_repeats 12"
        );
        assert_eq!(last_uid(&r, "v"), "v#it12");
    }

    #[test]
    fn loop_expands_next_pass_when_condition_holds() {
        let d = loop_def(2);
        let (mut r, results) = first_pass_done("reject");
        assert_eq!(expand_ready_loops(&d, &mut r, &results), vec!["v"]);
        for uid in ["w#it1", "v#it1"] {
            let cp = r.nodes.get(uid).expect(uid);
            assert_eq!(cp.state, NodeState::Pending);
            assert!(cp.session_id.is_none(), "{uid} holds no session yet");
        }
        assert!(!r.nodes.contains_key("out"));
        assert_eq!(last_uid(&r, "v"), "v#it1");
        assert_eq!(last_uid(&r, "w"), "w#it1");
        assert_eq!(last_uid(&r, "out"), "out");
        // An explicit pass and a fanout item stay put.
        assert_eq!(last_uid(&r, "v#it1"), "v#it1");
        assert_eq!(last_uid(&r, "read#0"), "read#0");
    }

    #[test]
    fn loop_stops_when_condition_false_or_repeats_exhausted() {
        let d = loop_def(1);
        let (mut r, results) = first_pass_done("pass");
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert_eq!(r.nodes.len(), 2);

        let (mut r, mut results) = first_pass_done("reject");
        assert_eq!(expand_ready_loops(&d, &mut r, &results), vec!["v"]);
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "reject"}));
        assert!(
            expand_ready_loops(&d, &mut r, &results).is_empty(),
            "max_repeats 1 allows one pass after the first"
        );
        assert!(!r.nodes.contains_key("v#it2"));
    }

    #[test]
    fn loop_stops_when_body_pass_not_done() {
        let mut d = loop_def(2);
        d.nodes.get_mut("w").unwrap().on_error = OnError::Continue;
        for state in [NodeState::Running, NodeState::Failed, NodeState::Cancelled] {
            let (mut r, results) = first_pass_done("reject");
            r.nodes.get_mut("w").unwrap().state = state;
            assert!(
                expand_ready_loops(&d, &mut r, &results).is_empty(),
                "{state:?} body pass ends the loop, even when tolerated"
            );
        }
        // The loop node itself has not finished.
        let (mut r, results) = first_pass_done("reject");
        r.nodes.get_mut("v").unwrap().state = NodeState::Running;
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
    }

    #[test]
    fn loop_expansion_is_idempotent() {
        let d = loop_def(2);
        let (mut r, results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        let after_first = r.clone();
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert_eq!(r, after_first);
    }

    #[test]
    fn loop_stops_at_run_node_cap_without_partial_pass() {
        let d = loop_def(2);
        let fill = |r: &mut WorkflowRunRecord, total: usize| {
            let mut i = 0;
            while r.nodes.len() < total {
                r.nodes.insert(format!("filler{i}"), done_checkpoint());
                i += 1;
            }
        };
        let (mut r, results) = first_pass_done("reject");
        fill(&mut r, MAX_TOTAL_NODES - 1);
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert!(!r.nodes.contains_key("w#it1") && !r.nodes.contains_key("v#it1"));

        let (mut r, results) = first_pass_done("reject");
        fill(&mut r, MAX_TOTAL_NODES - 2);
        assert_eq!(expand_ready_loops(&d, &mut r, &results), vec!["v"]);
        assert_eq!(r.nodes.len(), MAX_TOTAL_NODES);
    }

    #[test]
    fn pass_deps_wait_only_for_the_same_pass() {
        let mut d = loop_def(2);
        let (mut r, mut results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        assert!(deps_done(&d, &r, "w#it1"), "w reads only run_input");
        assert!(
            !deps_done(&d, &r, "v#it1"),
            "v#it1 waits for w#it1, not the Done first pass"
        );
        assert!(deps_done(&d, &r, "v"), "pass 0 still reads pass 0");
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        assert!(deps_done(&d, &r, "v#it1"));
        assert_eq!(gather_input(&d, &r, "v#it1", &results), json!("work 1"));
        assert_eq!(gather_input(&d, &r, "v", &results), json!("work 0"));
        set_done(&mut r, &mut results, "w#it1", json!({"n": "work 1"}));
        d.nodes.get_mut("v").unwrap().input.from = "node:w.n".into();
        assert_eq!(
            gather_input(&d, &r, "v#it1", &results),
            json!("work 1"),
            "a path reads the reader's own pass"
        );
    }

    #[test]
    fn frontier_lists_pending_passes() {
        let d = loop_def(2);
        let (mut r, mut results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        assert_eq!(ready_frontier(&d, &r), vec!["w#it1"]);
        r.nodes.get_mut("w#it1").unwrap().state = NodeState::Running;
        assert!(ready_frontier(&d, &r).is_empty());
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        assert_eq!(ready_frontier(&d, &r), vec!["v#it1"]);
    }

    #[test]
    fn outside_consumer_waits_for_and_reads_last_pass() {
        let mut d = loop_def(2);
        let (mut r, mut results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        assert!(!deps_done(&d, &r, "out"), "out waits for v#it1");
        assert!(!ready_frontier(&d, &r).contains(&"out".to_string()));
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "pass"}));
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert!(deps_done(&d, &r, "out"));
        assert_eq!(
            gather_input(&d, &r, "out", &results),
            json!({"verdict": "pass"})
        );
        d.nodes.get_mut("out").unwrap().input.from = "node:v.verdict".into();
        assert_eq!(gather_input(&d, &r, "out", &results), json!("pass"));
        d.output.from = "node:v".into();
        assert_eq!(gather_output(&d, &r, &results), json!({"verdict": "pass"}));
    }

    #[test]
    fn loop_previous_is_null_first_then_previous_result() {
        let d = loop_def(2);
        let (mut r, mut results) = first_pass_done("reject");
        assert_eq!(
            loop_previous(&d, "w", &results),
            Some((json!(null), Some(json!(null))))
        );
        assert_eq!(loop_previous(&d, "v", &results), Some((json!(null), None)));
        assert_eq!(loop_previous(&d, "out", &results), None, "not in a loop");
        expand_ready_loops(&d, &mut r, &results);
        let first = json!({"verdict": "reject"});
        assert_eq!(
            loop_previous(&d, "w#it1", &results),
            Some((first.clone(), Some(json!("work 0"))))
        );
        assert_eq!(loop_previous(&d, "v#it1", &results), Some((first, None)));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "again"}));
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        assert_eq!(
            loop_previous(&d, "w#it2", &results),
            Some((json!({"verdict": "again"}), Some(json!("work 1"))))
        );
    }

    #[test]
    fn quiescence_awaits_pending_pass() {
        let mut d = loop_def(2);
        d.output.from = "node:v".into();
        let (mut r, mut results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "pass"}));
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        // A strict failure in a later pass fails the run.
        r.nodes.get_mut("w#it1").unwrap().state = NodeState::Failed;
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn output_body_node_requires_its_loop_and_returns_last_pass() {
        let mut d = loop_def(2);
        d.output.from = "node:w".into();
        assert_eq!(
            required_set(&d),
            ["v", "w"].into_iter().map(String::from).collect()
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "w", json!("work 0"));
        r.nodes.insert("v".into(), running_checkpoint());
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::AwaitingNodes,
            "the run waits for the loop node to judge pass 0"
        );
        set_done(&mut r, &mut results, "v", json!({"verdict": "reject"}));
        assert_eq!(expand_ready_loops(&d, &mut r, &results), vec!["v"]);
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "pass"}));
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        assert_eq!(gather_output(&d, &r, &results), json!("work 1"));
        d.output.from = OutputFrom::Many(vec!["node:v".into(), "node:w".into()]);
        assert_eq!(
            gather_output(&d, &r, &results),
            json!({"v": {"verdict": "pass"}, "w": "work 1"})
        );
    }

    #[test]
    fn output_body_node_is_null_when_its_last_pass_failed() {
        let mut d = loop_def(2);
        d.output.from = OutputFrom::Many(vec!["node:v".into(), "node:w".into()]);
        let (mut r, mut results) = first_pass_done("reject");
        expand_ready_loops(&d, &mut r, &results);
        r.nodes.insert("w#it1".into(), failed_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Failed, "strict body node");

        d.nodes.get_mut("w").unwrap().on_error = OnError::Continue;
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "reject"}));
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        assert_eq!(
            gather_output(&d, &r, &results),
            json!({"v": {"verdict": "reject"}, "w": null}),
            "never an earlier pass"
        );
    }

    // -----------------------------------------------------------------------
    // `when` and the skipped state
    // -----------------------------------------------------------------------

    /// A stored definition: each node a JSON node on `run_input` unless it says
    /// otherwise; `depends_on` as written (no read folding here).
    fn gated_def(nodes: Value, output: Value) -> WorkflowDef {
        let nodes: serde_json::Map<String, Value> = nodes
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, n)| {
                let mut full = json!({"agent": {"model": "m", "output": {"type": "json"}},
                                      "input": {"from": "run_input"}});
                full.as_object_mut()
                    .unwrap()
                    .extend(n.as_object().unwrap().clone());
                (id.clone(), full)
            })
            .collect();
        serde_json::from_value(json!({"nodes": nodes, "output": {"from": output}})).unwrap()
    }

    #[test]
    fn skipped_is_settled_and_ended_but_not_tolerated_failure() {
        assert!(is_settled(NodeState::Skipped, false));
        assert!(NodeState::Skipped.has_ended());
        let cp: NodeCheckpoint = serde_json::from_value(json!({"state": "skipped"})).unwrap();
        assert_eq!(cp.state, NodeState::Skipped);
    }

    #[test]
    fn a_false_when_skips_the_node_once_and_its_reader_gets_null() {
        let d = gated_def(
            json!({
                "a": {},
                "b": {"input": {"from": "node:a"}, "depends_on": ["a"],
                      "when": {"field": "a.risk", "equals": "high"}},
                "c": {"input": {"from": "node:b"}, "depends_on": ["b"]}
            }),
            json!("node:c"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        assert!(skip_unmet(&d, &mut r, &results).is_empty(), "a has not run");
        set_done(&mut r, &mut results, "a", json!({"risk": "low"}));
        assert_eq!(skip_unmet(&d, &mut r, &results), ["b"]);
        assert_eq!(r.nodes["b"].state, NodeState::Skipped);
        assert!(r.nodes["b"].result_error.is_none());
        assert!(
            skip_unmet(&d, &mut r, &results).is_empty(),
            "evaluated once"
        );
        assert_eq!(ready_frontier(&d, &r), ["c"]);
        assert_eq!(gather_input(&d, &r, "c", &results), Value::Null);

        let mut r = record();
        set_done(&mut r, &mut results, "a", json!({"risk": "high"}));
        assert!(skip_unmet(&d, &mut r, &results).is_empty());
        assert_eq!(ready_frontier(&d, &r), ["b"]);
    }

    #[test]
    fn a_producer_without_a_result_skips_the_gated_node() {
        let d = gated_def(
            json!({
                "a": {"on_error": "continue"},
                "b": {"depends_on": ["a"], "when": {"field": "a.risk", "not_equals": "low"}}
            }),
            json!("node:b"),
        );
        let mut r = record();
        r.nodes.insert("a".into(), failed_checkpoint());
        assert_eq!(skip_unmet(&d, &mut r, &BTreeMap::new()), ["b"]);
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn a_gated_fanout_skips_whole_with_no_copies_and_reads_null() {
        let d = gated_def(
            json!({
                "a": {},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"items": ["x", "y"]}, "when": {"field": "a.go", "is": true}},
                "r": {"input": {"from": "node:f"}, "depends_on": ["f"]}
            }),
            json!("node:r"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "a", json!({"go": false}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["f"].state, NodeState::Skipped);
        assert!(fanned_uids(&r, "f").is_empty());
        assert_eq!(ready_frontier(&d, &r), ["r"]);
        assert_eq!(
            gather_input(&d, &r, "r", &results),
            Value::Null,
            "null, not []"
        );
    }

    #[test]
    fn a_fanout_over_a_skipped_node_is_skipped() {
        let d = gated_def(
            json!({
                "a": {},
                "b": {"depends_on": ["a"], "when": {"field": "a.go", "is": true}},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["b"],
                      "fanout": {"over": "node:b.items"}}
            }),
            json!("node:f"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "a", json!({"go": false}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["b"].state, NodeState::Skipped);
        assert_eq!(r.nodes["f"].state, NodeState::Skipped, "not failed");
        assert!(fanned_uids(&r, "f").is_empty());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        assert_eq!(gather_output(&d, &r, &results), Value::Null);
    }

    /// An empty fanout readies a gated plain node and a gated fanout in the same
    /// materialize: both are checked before anything can fire them.
    #[test]
    fn materialize_gates_nodes_an_empty_fanout_readied() {
        let d = gated_def(
            json!({
                "a": {},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a.items"}},
                "g": {"input": {"from": "node:f"}, "depends_on": ["f", "a"],
                      "when": {"field": "a.n", "gt": 0}},
                "h": {"input": {"from": "node:f"}, "depends_on": ["f", "a"],
                      "fanout": {"items": [1, 2]}, "when": {"field": "a.n", "gt": 0}}
            }),
            json!(["node:g", "node:h"]),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "a", json!({"items": [], "n": 0}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["g"].state, NodeState::Skipped);
        assert_eq!(r.nodes["h"].state, NodeState::Skipped);
        assert!(fanned_uids(&r, "h").is_empty());
        assert!(ready_frontier(&d, &r).is_empty(), "nothing fires unchecked");
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        let before = r.clone();
        materialize(&d, &mut r, &results);
        assert_eq!(r, before, "idempotent");
    }

    /// A gate on a loop node waits for its last pass: a mid-loop pass whose field
    /// fails the gate neither skips nor fires the reader.
    #[test]
    fn a_gate_on_a_loop_node_waits_for_the_last_pass() {
        let mut d = loop_def(2);
        d.nodes.get_mut("out").unwrap().when =
            Some(serde_json::from_value(json!({"field": "v.verdict", "equals": "pass"})).unwrap());
        let (mut r, mut results) = first_pass_done("reject");
        materialize(&d, &mut r, &results);
        assert!(!r.nodes.contains_key("out"), "not gated on pass 0");
        assert!(!ready_frontier(&d, &r).contains(&"out".to_string()));
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "pass"}));
        materialize(&d, &mut r, &results);
        assert!(!r.nodes.contains_key("out"), "the last pass holds");
        assert!(ready_frontier(&d, &r).contains(&"out".to_string()));
    }

    /// `skip_if_read_skipped` on a fanout node that only depends on a skipped node
    /// skips it whole; without the flag the fanout expands as usual.
    #[test]
    fn a_fanout_passes_on_a_skip_only_with_the_flag() {
        let d = gated_def(
            json!({
                "a": {},
                "b": {"depends_on": ["a"], "when": {"field": "a.go", "is": true}},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["b"],
                      "fanout": {"items": [1, 2]}, "skip_if_read_skipped": true},
                "g": {"input": {"from": "fanout_item"}, "depends_on": ["b"],
                      "fanout": {"items": [1, 2]}}
            }),
            json!(["node:f", "node:g"]),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "a", json!({"go": false}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["b"].state, NodeState::Skipped);
        assert_eq!(r.nodes["f"].state, NodeState::Skipped);
        assert!(fanned_uids(&r, "f").is_empty());
        assert_eq!(fanned_uids(&r, "g").len(), 2, "no flag: it still runs");
    }

    // -----------------------------------------------------------------------
    // A fanout in a loop body: p (items) → f (fanout over p.items) → v (loop node)
    // -----------------------------------------------------------------------

    fn fanout_loop_def() -> WorkflowDef {
        gated_def(
            json!({
                "p": {},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["p"],
                      "fanout": {"over": "node:p.items"}},
                "v": {"input": {"from": "node:f"}, "depends_on": ["f"],
                      "loop": {"body": ["p", "f"], "while": {"field": "verdict", "equals": "reject"},
                               "max_repeats": 3}},
                "out": {"input": {"from": "node:v"}, "depends_on": ["v"]}
            }),
            json!("node:out"),
        )
    }

    /// Pass 0 done: `p` lists `items`, every copy of `f` done, `v` says `verdict`.
    fn fanout_pass_done(
        items: Value,
        verdict: &str,
    ) -> (WorkflowRunRecord, BTreeMap<String, Value>) {
        let d = fanout_loop_def();
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "p", json!({"items": items}));
        materialize(&d, &mut r, &results);
        for uid in fanned_uids(&r, "f") {
            set_done(&mut r, &mut results, &uid, json!(format!("found {uid}")));
        }
        set_done(&mut r, &mut results, "v", json!({"verdict": verdict}));
        (r, results)
    }

    #[test]
    fn a_body_fanout_expands_again_in_each_pass_from_that_pass() {
        let mut d = fanout_loop_def();
        let (mut r, mut results) = fanout_pass_done(json!(["a", "b"]), "reject");
        assert_eq!(
            gather_input(&d, &r, "v", &results),
            json!(["found f#0", "found f#1"])
        );
        materialize(&d, &mut r, &results);
        assert!(r.nodes.contains_key("p#it1") && r.nodes.contains_key("v#it1"));
        assert!(
            !r.nodes.contains_key("f#it1") && !r.fanout_src.contains_key("f#it1"),
            "a fanout keeps no pass checkpoint; it expands when its pass's source is done"
        );
        assert_eq!(ready_frontier(&d, &r), ["p#it1"]);
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);

        set_done(
            &mut r,
            &mut results,
            "p#it1",
            json!({"items": ["c", "d", "e"]}),
        );
        materialize(&d, &mut r, &results);
        assert_eq!(r.fanout_src["f#it1"], [json!("c"), json!("d"), json!("e")]);
        assert_eq!(r.fanout_src["f"], [json!("a"), json!("b")], "pass 0 kept");
        assert_eq!(ready_frontier(&d, &r), ["f#it1#0", "f#it1#1", "f#it1#2"]);
        let before = r.clone();
        materialize(&d, &mut r, &results);
        assert_eq!(r, before, "idempotent");

        set_done(&mut r, &mut results, "f#it1#0", json!("c0"));
        set_done(&mut r, &mut results, "f#it1#2", json!("e2"));
        assert!(
            !deps_done(&d, &r, "v#it1"),
            "v#it1 waits for every copy of its pass"
        );
        set_done(&mut r, &mut results, "f#it1#1", json!("d1"));
        assert_eq!(ready_frontier(&d, &r), ["v#it1"]);
        assert_eq!(
            gather_input(&d, &r, "v#it1", &results),
            json!(["c0", "d1", "e2"])
        );
        assert_eq!(
            loop_previous(&d, "f#it1#1", &results),
            Some((json!({"verdict": "reject"}), Some(Value::Null)))
        );

        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "pass"}));
        materialize(&d, &mut r, &results);
        assert!(!r.nodes.contains_key("p#it2"), "the loop ended");
        assert_eq!(ready_frontier(&d, &r), ["out"]);
        d.output.from = "node:f".into();
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        assert_eq!(
            gather_output(&d, &r, &results),
            json!(["c0", "d1", "e2"]),
            "the last pass's copies"
        );
    }

    #[test]
    fn a_pass_of_a_body_fanout_with_no_copies_is_done() {
        let d = fanout_loop_def();
        let (mut r, results) = fanout_pass_done(json!([]), "reject");
        assert_eq!(gather_input(&d, &r, "v", &results), json!([]));
        assert_eq!(expand_ready_loops(&d, &mut r, &results), ["v"]);
    }

    #[test]
    fn a_failed_or_skipped_copy_ends_the_loop_after_its_pass() {
        let mut d = fanout_loop_def();
        d.nodes.get_mut("f").unwrap().on_error = OnError::Continue;
        for cp in [
            failed_checkpoint(),
            cancelled_checkpoint(),
            skipped_checkpoint(),
        ] {
            let (mut r, mut results) = fanout_pass_done(json!(["a", "b"]), "reject");
            r.nodes.insert("f#1".into(), cp.clone());
            results.remove("f#1");
            assert!(
                deps_done(&d, &r, "v"),
                "{:?} is settled for its reader",
                cp.state
            );
            assert_eq!(
                gather_input(&d, &r, "v", &results),
                json!(["found f#0", null])
            );
            assert!(
                expand_ready_loops(&d, &mut r, &results).is_empty(),
                "{:?} copy ends the loop",
                cp.state
            );
        }
        // A skipped pass (its group) also ends it, and the loop node reads null.
        let (mut r, results) = fanout_pass_done(json!(["a"]), "reject");
        r.nodes.insert("f".into(), skipped_checkpoint());
        assert_eq!(gather_input(&d, &r, "v", &results), Value::Null);
        assert!(expand_ready_loops(&d, &mut r, &results).is_empty());
    }

    #[test]
    fn a_body_fanout_over_a_skipped_outside_node_ends_the_loop_after_its_first_pass() {
        let d = gated_def(
            json!({
                "src": {},
                "f": {"input": {"from": "fanout_item"}, "depends_on": ["src"],
                      "fanout": {"over": "node:src.items"}},
                "v": {"input": {"from": "node:f"}, "depends_on": ["f"],
                      "loop": {"body": ["f"], "while": {"field": "verdict", "equals": "reject"},
                               "max_repeats": 3}}
            }),
            json!("node:v"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        r.nodes.insert("src".into(), skipped_checkpoint());
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["f"].state, NodeState::Skipped);
        assert_eq!(ready_frontier(&d, &r), ["v"]);
        set_done(&mut r, &mut results, "v", json!({"verdict": "reject"}));
        materialize(&d, &mut r, &results);
        assert!(
            !r.nodes.contains_key("v#it1"),
            "while holds, yet the loop ended"
        );
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
        // A skipped node is not done: its pass counts, and did not pass.
        let [end] = &loop_ends(&d, &r, &results, RunStatus::Completed)[..] else {
            panic!("one loop");
        };
        assert_eq!(
            (end.passes, end.reason, end.last_done.as_deref()),
            (1, LoopEndReason::PassFailed, Some("v"))
        );
    }

    /// A function node of a loop is not skipped (a pass is all or none), fanout or
    /// not: its copies read the skipped outside node's `null`.
    #[test]
    fn a_function_fanout_of_a_loop_reading_a_skipped_outside_node_expands() {
        let d = gated_def(
            json!({
                "src": {},
                "f": {"input": {"from": "node:src"}, "depends_on": ["src"],
                      "fanout": {"items": [1, 2]}, "call": {"function_id": "fp::size"}},
                "v": {"input": {"from": "node:f"}, "depends_on": ["f"],
                      "loop": {"body": ["f"], "while": {"field": "verdict", "equals": "reject"},
                               "max_repeats": 3}}
            }),
            json!("node:v"),
        );
        let mut r = record();
        r.nodes.insert("src".into(), skipped_checkpoint());
        materialize(&d, &mut r, &BTreeMap::new());
        assert!(!r.nodes.contains_key("f"), "the group is not skipped");
        assert_eq!(fanned_uids(&r, "f"), ["f#0", "f#1"]);
    }

    #[test]
    fn a_strict_failed_copy_of_a_later_pass_fails_the_run() {
        let mut d = fanout_loop_def();
        d.output.from = "node:v".into();
        let (mut r, mut results) = fanout_pass_done(json!(["a"]), "reject");
        materialize(&d, &mut r, &results);
        set_done(&mut r, &mut results, "p#it1", json!({"items": ["b"]}));
        materialize(&d, &mut r, &results);
        r.nodes.insert("f#it1#0".into(), running_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
        r.nodes.insert("f#it1#0".into(), failed_checkpoint());
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn a_pass_fanout_past_the_run_cap_fails() {
        let d = fanout_loop_def();
        let (mut r, mut results) = fanout_pass_done(json!(["a"]), "reject");
        materialize(&d, &mut r, &results);
        let mut i = 0;
        while r.nodes.len() < MAX_TOTAL_NODES - 1 {
            r.nodes.insert(format!("filler{i}"), done_checkpoint());
            i += 1;
        }
        set_done(&mut r, &mut results, "p#it1", json!({"items": ["b", "c"]}));
        materialize(&d, &mut r, &results);
        let cp = &r.nodes["f#it1"];
        assert_eq!(cp.state, NodeState::Failed);
        assert!(
            cp.result_error
                .as_deref()
                .unwrap()
                .contains("run-wide cap of 50000"),
            "{cp:?}"
        );
        assert!(fanned_uids(&r, "f#it1").is_empty());
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }

    #[test]
    fn a_fanout_outside_the_loop_iterates_the_loop_nodes_last_pass() {
        let mut d = loop_def(2);
        d.nodes.insert(
            "each".into(),
            serde_json::from_value(json!({
                "agent": {"model": "m"}, "input": {"from": "fanout_item"},
                "depends_on": ["v"], "fanout": {"over": "node:v.todo"}
            }))
            .unwrap(),
        );
        let (mut r, mut results) = first_pass_done("reject");
        results.insert("v".into(), json!({"verdict": "reject", "todo": ["x"]}));
        materialize(&d, &mut r, &results);
        assert!(
            !r.fanout_src.contains_key("each"),
            "waits for the loop to end"
        );
        set_done(&mut r, &mut results, "w#it1", json!("work 1"));
        set_done(
            &mut r,
            &mut results,
            "v#it1",
            json!({"verdict": "pass", "todo": ["y", "z"]}),
        );
        materialize(&d, &mut r, &results);
        assert_eq!(r.fanout_src["each"], [json!("y"), json!("z")]);
    }

    // -----------------------------------------------------------------------
    // A fanout that follows another item by item: a (items) → b → c
    // -----------------------------------------------------------------------

    /// `a` over three written items, `b` follows `a`, `c` follows `b`; output `c`.
    fn chain_def() -> WorkflowDef {
        gated_def(
            json!({
                "a": {"input": {"from": "fanout_item"}, "fanout": {"items": ["x", "y", "z"]}},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a"}},
                "c": {"input": {"from": "fanout_item"}, "depends_on": ["b"],
                      "fanout": {"over": "node:b"}}
            }),
            json!("node:c"),
        )
    }

    #[test]
    fn follows_names_only_a_fanout_node_read_whole() {
        let d = gated_def(
            json!({
                "a": {"fanout": {"items": [1]}},
                "p": {},
                "b": {"depends_on": ["a"], "fanout": {"over": "node:a"}},
                "path": {"depends_on": ["a"], "fanout": {"over": "node:a.x"}},
                "plain": {"depends_on": ["p"], "fanout": {"over": "node:p"}},
                "own": {"fanout": {"over": "node:a", "items": [1]}}
            }),
            json!("node:b"),
        );
        assert_eq!(follows(&d, "b"), Some("a"));
        for id in ["path", "plain", "own", "a", "p", "missing"] {
            assert_eq!(follows(&d, id), None, "{id}");
        }
    }

    #[test]
    fn a_follower_expands_with_its_source() {
        let d = chain_def();
        let mut r = record();
        materialize(&d, &mut r, &BTreeMap::new());
        assert_eq!(r.fanout_src["b"], [Value::Null, Value::Null, Value::Null]);
        assert_eq!(fanned_uids(&r, "b"), ["b#0", "b#1", "b#2"]);
        assert!(
            fanned_uids(&r, "b")
                .iter()
                .all(|uid| r.nodes[uid].state == NodeState::Pending)
        );
        assert_eq!(ready_frontier(&d, &r), ["a#0", "a#1", "a#2"]);
    }

    #[test]
    fn a_follower_copy_is_ready_when_its_own_source_copy_is_done() {
        let mut d = chain_def();
        d.nodes.insert(
            "r".into(),
            serde_json::from_value(
                json!({"agent": {}, "input": {"from": "node:b"}, "depends_on": ["b"]}),
            )
            .unwrap(),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        materialize(&d, &mut r, &results);
        set_done(&mut r, &mut results, "a#1", json!("found y"));
        let frontier = ready_frontier(&d, &r);
        assert!(frontier.contains(&"b#1".to_string()), "{frontier:?}");
        assert!(!frontier.contains(&"b#0".to_string()));
        assert!(!frontier.contains(&"b#2".to_string()));
        assert!(!frontier.contains(&"c#1".to_string()), "b#1 has not run");
        assert!(
            !deps_done(&d, &r, "r"),
            "a plain reader waits for every copy"
        );
    }

    #[test]
    fn a_follower_copy_is_skipped_when_its_source_copy_has_no_result() {
        let mut tolerant = chain_def();
        continue_on(&mut tolerant, &["a"]);
        let no_results = BTreeMap::new();
        for (d, cp) in [
            (chain_def(), skipped_checkpoint()),
            (tolerant.clone(), failed_checkpoint()),
            (tolerant.clone(), cancelled_checkpoint()),
        ] {
            let mut r = record();
            materialize(&d, &mut r, &no_results);
            r.nodes.insert("a#1".into(), cp.clone());
            materialize(&d, &mut r, &no_results);
            for uid in ["b#1", "c#1"] {
                assert_eq!(
                    r.nodes[uid].state,
                    NodeState::Skipped,
                    "{uid} {:?}",
                    cp.state
                );
                assert!(!r.nodes[uid].manual_skip);
            }
            for uid in ["a#0", "a#2", "b#0", "b#2", "c#0", "c#2"] {
                assert_eq!(r.nodes[uid].state, NodeState::Pending, "{uid}");
            }
        }

        // A strict source copy fails the run; its follower copy never starts.
        let d = chain_def();
        let mut r = record();
        materialize(&d, &mut r, &no_results);
        r.nodes.insert("a#1".into(), failed_checkpoint());
        materialize(&d, &mut r, &no_results);
        assert_eq!(r.nodes["b#1"].state, NodeState::Pending);
        assert!(!ready_frontier(&d, &r).contains(&"b#1".to_string()));
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);

        // A stopped run drops nothing.
        let mut r = record();
        materialize(&tolerant, &mut r, &no_results);
        r.nodes.insert("a#1".into(), cancelled_checkpoint());
        r.abort = true;
        materialize(&tolerant, &mut r, &no_results);
        assert_eq!(r.nodes["b#1"].state, NodeState::Pending);
    }

    #[test]
    fn readers_and_output_of_a_follower_align_with_the_source() {
        let mut d = chain_def();
        continue_on(&mut d, &["a"]);
        d.nodes.insert(
            "r".into(),
            serde_json::from_value(
                json!({"agent": {}, "input": {"from": "node:b"}, "depends_on": ["b"]}),
            )
            .unwrap(),
        );
        d.output.from = "node:b".into();
        let mut r = record();
        let mut results = BTreeMap::new();
        materialize(&d, &mut r, &results);
        set_done(&mut r, &mut results, "a#0", json!("x0"));
        set_done(&mut r, &mut results, "a#2", json!("z0"));
        r.nodes.insert("a#1".into(), failed_checkpoint());
        materialize(&d, &mut r, &results);
        set_done(&mut r, &mut results, "b#0", json!("r0"));
        set_done(&mut r, &mut results, "b#2", json!("r2"));
        assert_eq!(r.nodes["b#1"].state, NodeState::Skipped);
        assert!(deps_done(&d, &r, "r"));
        assert_eq!(
            gather_input(&d, &r, "r", &results),
            json!(["r0", null, "r2"])
        );
        assert_eq!(gather_output(&d, &r, &results), json!(["r0", null, "r2"]));
    }

    #[test]
    fn quiescence_completes_with_skipped_follower_copies() {
        let mut d = chain_def();
        continue_on(&mut d, &["a"]);
        let mut r = record();
        let mut results = BTreeMap::new();
        materialize(&d, &mut r, &results);
        r.nodes.insert("a#1".into(), failed_checkpoint());
        for uid in ["a#0", "a#2", "b#0", "b#2", "c#0", "c#2"] {
            set_done(&mut r, &mut results, uid, json!(uid));
        }
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["c#1"].state, NodeState::Skipped);
        assert!(r.nodes["b#1"].result_error.is_none());
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn frontier_puts_follower_copies_first_deepest_first() {
        let d = chain_def();
        let mut r = record();
        let mut results = BTreeMap::new();
        materialize(&d, &mut r, &results);
        for uid in ["a#0", "a#1", "b#0"] {
            set_done(&mut r, &mut results, uid, json!(uid));
        }
        assert_eq!(ready_frontier(&d, &r), ["c#0", "b#1", "a#2"]);

        // Without a follower the node-id order stays.
        let mut r = record();
        let d = gated_def(
            json!({
                "z": {"input": {"from": "fanout_item"}, "fanout": {"items": [1]}},
                "m": {},
                "a": {}
            }),
            json!(["node:z", "node:m", "node:a"]),
        );
        materialize(&d, &mut r, &results);
        assert_eq!(ready_frontier(&d, &r), ["a", "m", "z#0"]);
    }

    #[test]
    fn the_frontier_of_a_stored_self_follower_returns() {
        let d = gated_def(
            json!({"x": {"input": {"from": "fanout_item"}, "fanout": {"over": "node:x"}}}),
            json!("node:x"),
        );
        assert_eq!(follows(&d, "x"), Some("x"));
        assert!(ready_frontier(&d, &record()).is_empty());
    }

    #[test]
    fn a_body_follower_follows_its_own_pass() {
        let mut d = gated_def(
            json!({
                "a": {"input": {"from": "fanout_item"}, "fanout": {"items": ["x", "y"]}},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a"}},
                "v": {"input": {"from": "node:b"}, "depends_on": ["b"],
                      "loop": {"body": ["a", "b"], "while": {"field": "verdict", "equals": "reject"},
                               "max_repeats": 3}}
            }),
            json!("node:v"),
        );
        continue_on(&mut d, &["a"]);
        let mut r = record();
        let mut results = BTreeMap::new();
        materialize(&d, &mut r, &results);
        for uid in ["a#0", "a#1", "b#0", "b#1"] {
            set_done(&mut r, &mut results, uid, json!(uid));
        }
        set_done(&mut r, &mut results, "v", json!({"verdict": "reject"}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.fanout_src["b#it1"], [Value::Null, Value::Null]);
        set_done(&mut r, &mut results, "a#it1#0", json!("x1"));
        let frontier = ready_frontier(&d, &r);
        assert!(frontier.contains(&"b#it1#0".to_string()), "{frontier:?}");
        assert!(!frontier.contains(&"b#it1#1".to_string()));

        // A dropped copy of pass 1 skips its follower of that pass and ends the loop.
        r.nodes.insert("a#it1#1".into(), failed_checkpoint());
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["b#it1#1"].state, NodeState::Skipped);
        assert_eq!(r.nodes["b#1"].state, NodeState::Done, "pass 0 untouched");
        set_done(&mut r, &mut results, "b#it1#0", json!("b1"));
        set_done(&mut r, &mut results, "v#it1", json!({"verdict": "reject"}));
        materialize(&d, &mut r, &results);
        assert!(
            !r.nodes.contains_key("v#it2"),
            "a skipped copy ends the loop"
        );
        assert_eq!(quiescence(&d, &r), RunStatus::Completed);
    }

    #[test]
    fn a_follower_of_a_skipped_or_failed_expansion() {
        // The whole source skipped by its `when`: the follower skips whole.
        let d = gated_def(
            json!({
                "g": {},
                "a": {"input": {"from": "fanout_item"}, "depends_on": ["g"],
                      "fanout": {"items": ["x"]}, "when": {"field": "g.go", "is": true}},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a"}},
                "r": {"input": {"from": "node:b"}, "depends_on": ["b"]}
            }),
            json!("node:r"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "g", json!({"go": false}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["b"].state, NodeState::Skipped);
        assert!(fanned_uids(&r, "b").is_empty());
        assert_eq!(gather_input(&d, &r, "r", &results), Value::Null);

        // The source failed to expand: the run fails, strict or tolerant.
        let mut d = gated_def(
            json!({
                "p": {},
                "a": {"input": {"from": "fanout_item"}, "depends_on": ["p"],
                      "fanout": {"over": "node:p.items"}},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a"}}
            }),
            json!("node:b"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "p", json!({"items": "not-an-array"}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["a"].state, NodeState::Failed);
        assert!(!r.fanout_src.contains_key("b"), "a strict source blocks");
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);

        continue_on(&mut d, &["a", "b"]);
        let mut r = record();
        set_done(&mut r, &mut results, "p", json!({"items": "not-an-array"}));
        materialize(&d, &mut r, &results);
        assert_eq!(r.nodes["a"].state, NodeState::Failed);
        assert_eq!(
            quiescence(&d, &r),
            RunStatus::Failed,
            "a stage that cannot expand fails the run whatever its on_error"
        );
    }

    #[test]
    fn a_follower_past_the_run_cap_fails() {
        for tolerant in [false, true] {
            let mut d = gated_def(
                json!({
                    "a": {"input": {"from": "fanout_item"}, "fanout": {"items": ["x", "y"]}},
                    "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                          "fanout": {"over": "node:a"}}
                }),
                json!("node:b"),
            );
            if tolerant {
                continue_on(&mut d, &["b"]);
            }
            let mut r = record();
            let mut i = 0;
            while r.nodes.len() < MAX_TOTAL_NODES - 3 {
                r.nodes.insert(format!("filler{i}"), done_checkpoint());
                i += 1;
            }
            materialize(&d, &mut r, &BTreeMap::new());
            assert_eq!(fanned_uids(&r, "a").len(), 2, "a fits");
            let cp = &r.nodes["b"];
            assert_eq!(cp.state, NodeState::Failed);
            assert!(
                cp.result_error
                    .as_deref()
                    .unwrap()
                    .contains("run-wide cap of 50000"),
                "{cp:?}"
            );
            assert!(fanned_uids(&r, "b").is_empty());
            assert_eq!(
                quiescence(&d, &r),
                RunStatus::Failed,
                "tolerant: {tolerant}"
            );
        }
    }

    #[test]
    fn a_bare_id_over_a_plain_array_node_still_iterates_its_result() {
        let d = gated_def(
            json!({
                "p": {},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["p"],
                      "fanout": {"over": "node:p"}}
            }),
            json!("node:b"),
        );
        let mut r = record();
        let mut results = BTreeMap::new();
        set_done(&mut r, &mut results, "p", json!(["x", "y"]));
        materialize(&d, &mut r, &results);
        assert_eq!(r.fanout_src["b"], [json!("x"), json!("y")]);
        assert_eq!(ready_frontier(&d, &r), ["b#0", "b#1"]);
    }

    /// A definition and a mid-run record in the shape stored before followers.
    #[test]
    fn a_run_stored_before_follow_keeps_its_barrier() {
        let d: WorkflowDef = serde_json::from_value(json!({
            "version": 1,
            "nodes": {
                "scan": {"agent": {"model": "m", "output": {"type": "json"}},
                         "input": {"from": "fanout_item"},
                         "fanout": {"items": ["a.rs", "b.rs"]}},
                "flat": {"agent": {"model": "m"}, "input": {"from": "node:scan"},
                         "depends_on": ["scan"], "call": {"function_id": "fp::flatten"}},
                "each": {"agent": {"model": "m"}, "input": {"from": "fanout_item"},
                         "depends_on": ["flat"], "fanout": {"over": "node:flat.value"}}
            },
            "output": {"from": "node:each"}
        }))
        .unwrap();
        let mut r: WorkflowRunRecord = serde_json::from_value(json!({
            "run_id": "r_old", "step": 3, "status": "running", "def_ref": "r_old",
            "input": {},
            "nodes": {
                "scan#0": {"state": "done", "result_ref": "r_old/scan#0"},
                "scan#1": {"state": "running", "session_id": "wf_r_old_scan#1@r0"}
            },
            "fanout_src": {"scan": ["a.rs", "b.rs"]},
            "created_at": 0, "updated_at": 0
        }))
        .unwrap();
        assert!(ready_frontier(&d, &r).is_empty());
        assert!(!deps_done(&d, &r, "flat"));
        assert_eq!(quiescence(&d, &r), RunStatus::AwaitingNodes);
        r.nodes.insert("scan#1".into(), done_checkpoint());
        assert_eq!(ready_frontier(&d, &r), ["flat"]);
    }

    #[test]
    fn a_follower_expansion_that_failed_before_the_upgrade_stays_failed() {
        let d = gated_def(
            json!({
                "a": {"input": {"from": "fanout_item"}, "fanout": {"items": ["x", "y"]}},
                "b": {"input": {"from": "fanout_item"}, "depends_on": ["a"],
                      "fanout": {"over": "node:a"}}
            }),
            json!("node:b"),
        );
        let mut r = record();
        r.fanout_src
            .insert("a".into(), vec![json!("x"), json!("y")]);
        r.fanout_src.insert("b".into(), vec![]);
        r.nodes.insert("a#0".into(), done_checkpoint());
        r.nodes.insert("a#1".into(), running_checkpoint());
        r.nodes.insert(
            "b".into(),
            NodeCheckpoint {
                state: NodeState::Failed,
                result_error: Some("fanout 'b' over 'a': node 'a' has no result in scope".into()),
                ..Default::default()
            },
        );
        let before = r.clone();
        materialize(&d, &mut r, &BTreeMap::new());
        assert_eq!(r, before);
        assert_eq!(quiescence(&d, &r), RunStatus::Failed);
    }
}

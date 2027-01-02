//! The console's cross-chat list. Keep the agent-facing `workflow::list` scoped.

use std::cmp::Reverse;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Deps, status, sweep};
use crate::{
    error::WorkflowError,
    holds::{self, Holds},
    state,
    types::{NodeState, RunStatus, WorkflowDef, WorkflowRunRecord},
};

pub const ID: &str = "workflow::list-all";
pub const DESCRIPTION: &str =
    "List runs across chats for the console, approvals first, then active runs, then ended runs.";
const PAGE_SIZE: usize = 16;

#[derive(Deserialize, JsonSchema)]
pub struct PageRequest {
    #[serde(default)]
    pub offset: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct Page {
    pub runs: Vec<Summary>,
    pub total: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approvals_unknown: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct Summary {
    run_id: String,
    title: Option<String>,
    caller_session_id: Option<String>,
    created_at: i64,
    status: RunStatus,
    paused: bool,
    waiting_approval: bool,
    done: usize,
    steps: usize,
    result_error: Option<String>,
    /// For an ended run: when it is deleted at the latest (epoch ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept_until: Option<i64>,
}

fn running_sessions(record: &WorkflowRunRecord) -> impl Iterator<Item = &str> {
    record
        .nodes
        .values()
        .filter(|node| node.state == NodeState::Running && node.pending_at.is_some())
        .filter_map(|node| node.session_id.as_deref())
}

// Match status's running attempts, including holds on their direct children.
// Rank the entire set before taking the page so an old hold can't be buried.
fn page(
    records: Vec<WorkflowRunRecord>,
    holds: &Holds,
    offset: usize,
) -> Vec<(bool, WorkflowRunRecord)> {
    let mut ranked: Vec<_> = records
        .into_iter()
        .map(|record| {
            let waiting = !record.status.is_terminal()
                && running_sessions(&record).any(|sid| holds.contains_key(sid));
            (waiting, record)
        })
        .collect();
    ranked.sort_unstable_by(|(wa, a), (wb, b)| {
        let rank = |waiting: bool, run: &WorkflowRunRecord| {
            (!waiting, run.status.is_terminal(), Reverse(run.created_at))
        };
        rank(*wa, a)
            .cmp(&rank(*wb, b))
            .then_with(|| b.run_id.cmp(&a.run_id))
    });
    ranked.into_iter().skip(offset).take(PAGE_SIZE).collect()
}

fn summary(
    record: WorkflowRunRecord,
    waiting: bool,
    def: Option<&WorkflowDef>,
    keep_days: u16,
) -> Summary {
    let nodes = status::node_states(&record, def);
    let is_ended = record.status.is_terminal();
    let kept_until = is_ended.then(|| sweep::kept_until(&record, keep_days));
    let title = record.title.or_else(|| {
        let (id, node) = def?
            .nodes
            .iter()
            .find(|(_, node)| node.depends_on.is_empty())?;
        Some(node.label.clone().unwrap_or_else(|| id.clone()))
    });
    let result_error = if record.status == RunStatus::Failed {
        record.result_error.or_else(|| {
            record
                .nodes
                .values()
                .find_map(|node| node.result_error.clone())
        })
    } else {
        None
    };
    Summary {
        run_id: record.run_id,
        title,
        caller_session_id: record.caller_session_id,
        created_at: record.created_at,
        status: record.status,
        paused: record.paused && !record.status.is_terminal(),
        waiting_approval: waiting,
        done: nodes.values().filter(|s| **s == NodeState::Done).count(),
        steps: nodes.len(),
        result_error,
        kept_until,
    }
}

// An agent reads the runs of its own chat, with `workflow::list`.
fn indirect(ctx: &iii_sdk::InvocationCtx) -> bool {
    ctx.activation.is_some()
        || ctx
            .metadata
            .as_ref()
            .is_some_and(|m| m.get("__harness_session").is_some())
        || ctx
            .caller
            .as_ref()
            .is_some_and(|caller| matches!(caller.worker_name.as_deref(), Some("harness" | "fp")))
}

pub async fn handle(deps: &Deps, req: PageRequest) -> Result<Page, WorkflowError> {
    if iii_sdk::current_invocation().as_ref().is_some_and(indirect) {
        return Err(WorkflowError::Call("Use workflow::list from a chat".into()));
    }
    let keep_days = deps.cfg().await.keep_runs_days;
    let records = state::list_runs(&deps.iii).await?;
    let total = records.len();
    let holds = if records
        .iter()
        .any(|r| !r.status.is_terminal() && running_sessions(r).next().is_some())
    {
        holds::fetch_for_list(&deps.iii, 5_000).await
    } else {
        Some(Holds::new())
    };
    let approvals_unknown = holds.is_none();
    let holds = holds.unwrap_or_default();
    // Only the page needs definitions (for pending steps). No per-node live reads.
    let mut reads = tokio::task::JoinSet::new();
    for (index, (waiting, record)) in page(records, &holds, req.offset).into_iter().enumerate() {
        let iii = deps.iii.clone();
        reads.spawn(async move {
            let def = state::get_def(&iii, &record.run_id).await?;
            Ok::<_, WorkflowError>((index, summary(record, waiting, def.as_ref(), keep_days)))
        });
    }
    let mut rows = Vec::new();
    while let Some(row) = reads.join_next().await {
        rows.push(row.map_err(|e| WorkflowError::State(e.to_string()))??);
    }
    rows.sort_unstable_by_key(|(index, _)| *index);
    Ok(Page {
        runs: rows.into_iter().map(|(_, row)| row).collect(),
        total,
        approvals_unknown,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(id: &str, created: i64, status: RunStatus) -> WorkflowRunRecord {
        serde_json::from_value(json!({
            "run_id": id, "step": 1, "status": status, "def_ref": id,
            "input": {}, "created_at": created, "updated_at": 100,
            "nodes": {"plan": {"state": "running", "session_id": id, "pending_at": 1}}
        }))
        .unwrap()
    }

    #[test]
    fn refuses_session_calls_and_worker_dispatch_even_without_a_session_stamp() {
        let mut ctx = iii_sdk::InvocationCtx {
            function_id: ID.into(),
            invocation_id: "inv".into(),
            caller: None,
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        assert!(!indirect(&ctx));
        ctx.metadata = Some(json!({"__harness_session": "chat"}));
        assert!(indirect(&ctx));
        ctx.metadata = None;
        for worker in ["harness", "fp"] {
            ctx.caller = Some(iii_sdk::Caller {
                worker_name: Some(worker.into()),
                ..Default::default()
            });
            assert!(indirect(&ctx));
        }
    }

    #[test]
    fn orders_across_chats_before_paging_and_ignores_old_holds() {
        let holds = holds::index(&[json!({
            "session_id": "child", "function_call_id": "call", "function_id": "f",
            "pending_at": 1, "session_metadata": {"parent_session_id": "old"}
        })]);
        let mut records: Vec<_> = (0..PAGE_SIZE)
            .map(|i| run(&format!("r{i}"), 10 + i as i64, RunStatus::Completed))
            .collect();
        records.extend([
            run("old", 0, RunStatus::AwaitingNodes),
            run("a", 3, RunStatus::Running),
            run("b", 3, RunStatus::Running),
            run("new", 4, RunStatus::Running),
            run("child", 50, RunStatus::Failed),
        ]);
        let first = page(records.clone(), &holds, 0);
        assert_eq!(first.len(), PAGE_SIZE);
        assert!(first[0].0);
        assert!(!first[4].0);
        let ids = |rows: &[(bool, WorkflowRunRecord)]| {
            rows.iter()
                .map(|(_, r)| r.run_id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(&ids(&first)[..5], ["old", "new", "b", "a", "child"]);
        assert_eq!(
            ids(&page(records, &holds, PAGE_SIZE)),
            ["r4", "r3", "r2", "r1", "r0"]
        );
    }

    #[test]
    fn counts_unstarted_steps_and_only_successful_steps_as_done() {
        let def = serde_json::from_value(json!({
            "nodes": {
                "plan": {"agent": {"model": "m"}, "input": {"from": "run_input"}, "label": "Plan"},
                "read": {"agent": {"model": "m"}, "input": {"from": "node:plan"}, "depends_on": ["plan"]},
                "sum": {"agent": {"model": "m"}, "input": {"from": "node:read"}, "depends_on": ["read"]}
            },
            "output": {"from": "node:sum"}
        })).unwrap();
        let mut record = run("a", 1, RunStatus::Failed);
        record.nodes.get_mut("plan").unwrap().state = NodeState::Done;
        record.nodes.insert(
            "read".into(),
            serde_json::from_value(json!({
                "state": "failed", "result_error": "No provider"
            }))
            .unwrap(),
        );
        record.caller_session_id = Some("chat".into());
        let row = summary(record, false, Some(&def), 30);
        // 30 days after its last change, at 100.
        assert_eq!(row.kept_until, Some(30 * sweep::DAY_MS + 100));
        let live = summary(run("b", 1, RunStatus::AwaitingNodes), false, None, 30);
        assert_eq!(live.kept_until, None);
        assert_eq!((row.done, row.steps), (1, 3));
        assert_eq!(row.result_error.as_deref(), Some("No provider"));
        assert_eq!(row.title.as_deref(), Some("Plan"));
        assert_eq!(row.caller_session_id.as_deref(), Some("chat"));
    }

    #[test]
    fn console_list_wire_schema() {
        let golden: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/golden/schemas/workflow.list-all.json"
        ))
        .unwrap();
        assert_eq!(
            golden,
            json!({
                "function_id": ID,
                "description": DESCRIPTION,
                "request_schema": schemars::schema_for!(PageRequest),
                "response_schema": schemars::schema_for!(Page)
            })
        );
    }
}

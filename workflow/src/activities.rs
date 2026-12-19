//! The activity provider of the local control plane (`workflow::activities::*`)
//! and the Execution Context of a run.
//!
//! * `workflow.run` (label "Workflow run"): one per run; its parent is the
//!   activity that called `workflow::start` (the agent session or node whose
//!   context the run stored).
//! * `workflow.node` (label "Workflow step"): one per node checkpoint, external id
//!   `<run_id>:<node_uid>`; its parent is its run. The record has no field for
//!   `depends_on`, so the nodes are not linked to each other: only `spawned_by`
//!   (from `parent_id`) reaches the control plane.
//!
//! Records hold the run's title and the node's id, never inputs, tasks, results
//! or error texts. They are published after each commit of the run record
//! (`state::put_run`), once per change of a node.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use iii_activity::{
    ActivityRecord, CommandRequest, CommandResponse, DesiredState, ExecutionContext, Handlers,
    Health, KindManifest, ObservedState, ProviderManifest, ProviderRuntime, SnapshotPage,
    SnapshotRequest, activity_id,
};
use iii_sdk::IIIClient;
use std::sync::Arc;

use crate::functions::Deps;
use crate::types::{NodeCheckpoint, NodeState, RunStatus, WorkflowRunRecord};

pub const PROVIDER_ID: &str = "workflow";
pub const KIND_RUN: &str = "workflow.run";
pub const KIND_NODE: &str = "workflow.node";

/// The namespace in ids: `III_NAMESPACE`, else `default`.
pub fn namespace() -> &'static str {
    static NAMESPACE: OnceLock<String> = OnceLock::new();
    NAMESPACE.get_or_init(|| {
        std::env::var("III_NAMESPACE")
            .ok()
            .filter(|ns| !ns.is_empty())
            .unwrap_or_else(|| "default".to_owned())
    })
}

pub fn run_activity_id(run_id: &str) -> String {
    activity_id(namespace(), PROVIDER_ID, KIND_RUN, run_id)
}

pub fn node_activity_id(run_id: &str, uid: &str) -> String {
    activity_id(
        namespace(),
        PROVIDER_ID,
        KIND_NODE,
        &format!("{run_id}:{uid}"),
    )
}

/// The Execution Context of the call being served, to store in the run record
/// (`None` when the caller carried none). `workflow::start` stores it.
pub fn stored_context() -> Option<ExecutionContext> {
    Some(ExecutionContext::current()).filter(|ctx| !ctx.is_empty())
}

/// The context a call made for node `uid` runs under: the one `workflow::start`
/// stored, acting as the node (`iii.activity.id` = the node, `iii.workflow.run`
/// and `iii.workflow.node` set). Pure, so any tick (queue, sweep, wake) restores
/// it the same way. A run with no stored context is its own root.
pub fn node_context(record: &WorkflowRunRecord, uid: &str) -> ExecutionContext {
    let stored = record.activity_context.clone().unwrap_or_default();
    let had_chain = stored.root_activity_id.is_some() || stored.activity_id.is_some();
    let mut ctx = stored.child(&node_activity_id(&record.run_id, uid));
    if !had_chain {
        ctx.root_activity_id = Some(run_activity_id(&record.run_id));
    }
    ctx.workflow_run_id = Some(record.run_id.clone());
    ctx.workflow_node_id = Some(uid.to_owned());
    ctx
}

// --- records ----------------------------------------------------------------

fn run_root(record: &WorkflowRunRecord) -> String {
    let stored = record.activity_context.as_ref();
    stored
        .and_then(|c| c.root_activity_id.clone().or_else(|| c.activity_id.clone()))
        .unwrap_or_else(|| run_activity_id(&record.run_id))
}

/// The `workflow.run` record. Pure.
pub fn run_record(namespace: &str, record: &WorkflowRunRecord) -> ActivityRecord {
    let stored = record.activity_context.clone().unwrap_or_default();
    let mut rec = ActivityRecord::new(
        namespace,
        PROVIDER_ID,
        KIND_RUN,
        &record.run_id,
        record
            .title
            .clone()
            .unwrap_or_else(|| "Workflow run".to_owned()),
    );
    rec.label = "Workflow run".into();
    rec.parent_id = stored.activity_id.clone();
    rec.root_id = Some(run_root(record));
    rec.context = stored.record_context();
    rec.created_at = record.created_at;
    rec.started_at = Some(record.created_at);
    rec.last_seen_at = record.updated_at;
    let terminal = record.status.is_terminal();
    rec.finished_at = terminal.then_some(record.updated_at);
    rec.observed_state = match (record.status, record.paused, record.abort) {
        (RunStatus::Completed, ..) => ObservedState::Completed,
        (RunStatus::Failed, ..) => ObservedState::Failed,
        (RunStatus::Cancelled, ..) => ObservedState::Stopped,
        (_, _, true) => ObservedState::Stopping,
        (_, true, _) => ObservedState::Paused,
        _ => ObservedState::Running,
    };
    rec.desired_state = if record.abort || record.status == RunStatus::Cancelled {
        DesiredState::Stopped
    } else if record.paused {
        DesiredState::Paused
    } else {
        DesiredState::Running
    };
    rec.health = match record.status {
        RunStatus::Failed => Health::Unhealthy,
        _ => Health::Healthy,
    };
    if record.status == RunStatus::Failed {
        rec.reason = Some("failed".into());
    }
    rec.capabilities = match (terminal, record.abort, record.paused) {
        (true, ..) | (_, true, _) => vec![],
        (_, _, true) => vec!["stop".into(), "resume".into()],
        _ => vec!["stop".into(), "pause".into()],
    };
    rec
}

/// The `workflow.node` record of checkpoint `cp`. Pure.
pub fn node_record(
    namespace: &str,
    record: &WorkflowRunRecord,
    uid: &str,
    cp: &NodeCheckpoint,
) -> ActivityRecord {
    let mut rec = ActivityRecord::new(
        namespace,
        PROVIDER_ID,
        KIND_NODE,
        &format!("{}:{uid}", record.run_id),
        uid,
    );
    rec.label = "Workflow step".into();
    rec.parent_id = Some(activity_id(
        namespace,
        PROVIDER_ID,
        KIND_RUN,
        &record.run_id,
    ));
    rec.root_id = Some(run_root(record));
    let mut context = record
        .activity_context
        .clone()
        .unwrap_or_default()
        .record_context();
    context.workflow_run_id = Some(record.run_id.clone());
    context.workflow_node_id = Some(uid.to_owned());
    rec.context = context;
    rec.created_at = cp.pending_at.unwrap_or(record.created_at);
    rec.started_at = cp.sent_at.or(cp.pending_at);
    rec.finished_at = cp.finished_at;
    rec.last_seen_at = record.updated_at;
    let (state, reason, health) = match cp.state {
        NodeState::Pending => (ObservedState::Pending, None, Health::Healthy),
        NodeState::Running => (ObservedState::Running, None, Health::Healthy),
        NodeState::Done => (ObservedState::Completed, None, Health::Healthy),
        NodeState::Failed => (ObservedState::Failed, Some("failed"), Health::Unhealthy),
        NodeState::Cancelled => (ObservedState::Stopped, None, Health::Unknown),
        NodeState::Skipped => (ObservedState::Completed, Some("skipped"), Health::Healthy),
    };
    rec.observed_state = state;
    rec.reason = reason.map(str::to_owned);
    rec.health = health;
    rec.desired_state = if cp.state == NodeState::Cancelled {
        DesiredState::Stopped
    } else {
        DesiredState::Running
    };
    if cp.retries > 0 {
        rec.attributes
            .insert("retries".into(), serde_json::json!(cp.retries));
    }
    rec
}

// --- provider ---------------------------------------------------------------

/// What was last published of each node of a run: its state and retries.
type NodeSignatures = HashMap<String, (NodeState, u32)>;

struct Provider {
    runtime: ProviderRuntime,
    /// Per run, the last state published for each node: only a change is sent.
    sent: Mutex<HashMap<String, NodeSignatures>>,
}

static PROVIDER: OnceLock<Provider> = OnceLock::new();

/// Registers `workflow::activities::{snapshot,on-changed,command}` (once).
pub fn register(iii: &Arc<IIIClient>, deps: &Deps) {
    let manifest = ProviderManifest::new(PROVIDER_ID, env!("CARGO_PKG_VERSION"))
        .kind(KindManifest::new(KIND_RUN, "Workflow run").capabilities(["stop", "pause", "resume"]))
        .kind(KindManifest::new(KIND_NODE, "Workflow step").attributes(["retries"]));
    let snapshot_deps = deps.clone();
    let command_deps = deps.clone();
    let handlers = Handlers::new(move |req: SnapshotRequest| {
        let deps = snapshot_deps.clone();
        async move { snapshot(&deps, req.since_ms).await }
    })
    .command(move |req| {
        let deps = command_deps.clone();
        async move { Ok(command(&deps, req).await) }
    });
    let runtime = ProviderRuntime::register(iii, manifest, handlers);
    let _ = PROVIDER.set(Provider {
        runtime,
        sent: Mutex::new(HashMap::new()),
    });
}

/// Publishes a committed run record: the run, and each node that changed since
/// the last time. Call it after the write (`state::put_run` does). Silent before
/// `register`.
pub async fn publish(record: &WorkflowRunRecord) {
    let Some(provider) = PROVIDER.get() else {
        return;
    };
    let ns = namespace();
    let nodes: Vec<ActivityRecord> = {
        let mut sent = provider.sent.lock().unwrap_or_else(|e| e.into_inner());
        let seen = sent.entry(record.run_id.clone()).or_default();
        let changed = record
            .nodes
            .iter()
            .filter(|(uid, cp)| {
                let signature = (cp.state, cp.retries);
                seen.insert((*uid).clone(), signature) != Some(signature)
            })
            .map(|(uid, cp)| node_record(ns, record, uid, cp))
            .collect();
        if record.status.is_terminal() {
            sent.remove(&record.run_id);
        }
        changed
    };
    provider.runtime.emit_upsert(run_record(ns, record)).await;
    for node in nodes {
        provider.runtime.emit_upsert(node).await;
    }
}

async fn snapshot(deps: &Deps, since_ms: Option<i64>) -> Result<SnapshotPage, iii_activity::Error> {
    let runs = crate::state::list_runs(&deps.iii)
        .await
        .map_err(|e| iii_activity::Error::Handler(e.to_string()))?;
    let ns = namespace();
    let mut activities = Vec::new();
    for record in runs {
        let recent = since_ms.is_none_or(|since| record.updated_at >= since);
        if record.status.is_terminal() && !recent {
            continue;
        }
        activities.push(run_record(ns, &record));
        for (uid, cp) in &record.nodes {
            activities.push(node_record(ns, &record, uid, cp));
        }
    }
    Ok(SnapshotPage {
        activities,
        attention: Vec::new(),
        cursor: None,
    })
}

async fn command(deps: &Deps, req: CommandRequest) -> CommandResponse {
    if req.kind != KIND_RUN {
        return CommandResponse::refused("no_actions", "a workflow step has no actions");
    }
    let run_id = req.external_id;
    let result = match req.action.as_str() {
        "stop" => {
            crate::functions::stop::handle(deps, crate::functions::stop::StopRequest { run_id })
                .await
                .map(|r| r.stopping)
                .map_err(|e| e.to_string())
        }
        "pause" | "resume" => {
            let pause = req.action == "pause";
            let id = if pause {
                crate::functions::control::PAUSE_ID
            } else {
                crate::functions::control::RESUME_ID
            };
            crate::functions::control::set_paused(deps, id, run_id, pause)
                .await
                .map(|_| true)
                .map_err(|e| e.to_string())
        }
        other => return CommandResponse::refused("unsupported_action", other),
    };
    match result {
        // `workflow::stop` ends the run with its next tick: the state follows by event.
        Ok(true) if req.action == "stop" => CommandResponse::accepted(),
        Ok(true) => CommandResponse::completed(),
        Ok(false) => CommandResponse::refused("not_running", "the run has already ended"),
        Err(message) => CommandResponse::refused("not_open", &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::NodeCheckpoint;
    use std::collections::BTreeMap;

    fn record() -> WorkflowRunRecord {
        WorkflowRunRecord {
            run_id: "r_1".into(),
            step: 0,
            status: RunStatus::Running,
            abort: false,
            paused: false,
            def_ref: "r_1".into(),
            input: serde_json::json!({"secret": "SENTINEL-input"}),
            nodes: BTreeMap::new(),
            fanout_src: BTreeMap::new(),
            result: Some(serde_json::json!("SENTINEL-result")),
            result_error: Some("SENTINEL-error".into()),
            notify: None,
            budget: None,
            caller_session_id: None,
            caller_fs_root: Some("/SENTINEL/path".into()),
            title: Some("Build the site".into()),
            from_run: None,
            idem_key: None,
            usage: Default::default(),
            loop_ends: Vec::new(),
            acceptance: None,
            profile_digests: BTreeMap::new(),
            activity_context: Some(ExecutionContext {
                activity_id: Some("default:harness:agent.session:s_1".into()),
                root_activity_id: Some("default:harness:agent.session:s_0".into()),
                session_id: Some("s_1".into()),
                project_id: Some("prj_1".into()),
                ..Default::default()
            }),
            created_at: 1_000,
            updated_at: 2_000,
        }
    }

    fn cp(state: NodeState) -> NodeCheckpoint {
        NodeCheckpoint {
            state,
            result_error: Some("SENTINEL-node-error".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_node_call_runs_as_the_node_under_the_stored_context() {
        let ctx = node_context(&record(), "build");
        assert_eq!(
            ctx.activity_id.as_deref(),
            Some("default:workflow:workflow.node:r_1:build")
        );
        assert_eq!(
            ctx.root_activity_id.as_deref(),
            Some("default:harness:agent.session:s_0")
        );
        assert_eq!(ctx.session_id.as_deref(), Some("s_1"));
        assert_eq!(ctx.project_id.as_deref(), Some("prj_1"));
        assert_eq!(ctx.workflow_run_id.as_deref(), Some("r_1"));
        assert_eq!(ctx.workflow_node_id.as_deref(), Some("build"));
    }

    #[tokio::test]
    async fn start_stores_the_caller_context_and_any_tick_restores_it() {
        let caller = ExecutionContext {
            activity_id: Some("default:harness:agent.session:s_9".into()),
            session_id: Some("s_9".into()),
            ..Default::default()
        };
        // `workflow::start` runs inside the caller's context and stores it.
        let stored = iii_activity::with_context(&caller, async { stored_context() }).await;
        assert_eq!(stored.as_ref(), Some(&caller));
        assert_eq!(stored_context(), None, "no context, nothing stored");
        let mut r = record();
        r.activity_context = stored;
        // The record keeps it across the state store.
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(json["activity_context"]["session_id"], "s_9");
        let back: WorkflowRunRecord = serde_json::from_value(json).unwrap();
        // A tick from the queue, the sweep or a wake carries none (or someone
        // else's): the node's calls run under the stored one all the same.
        let other = ExecutionContext {
            session_id: Some("s_other".into()),
            ..Default::default()
        };
        for ambient in [ExecutionContext::default(), other] {
            let seen = iii_activity::with_context(&ambient, async {
                let ctx = node_context(&back, "build");
                iii_activity::with_context(&ctx, async { ExecutionContext::current() }).await
            })
            .await;
            assert_eq!(seen.session_id.as_deref(), Some("s_9"));
            assert_eq!(
                seen.activity_id.as_deref(),
                Some("default:workflow:workflow.node:r_1:build")
            );
            assert_eq!(seen.workflow_run_id.as_deref(), Some("r_1"));
            assert_eq!(seen.workflow_node_id.as_deref(), Some("build"));
        }
        let mut none = record();
        none.activity_context = None;
        assert!(
            serde_json::to_value(&none)
                .unwrap()
                .get("activity_context")
                .is_none()
        );
    }

    #[test]
    fn a_run_without_a_stored_context_is_its_own_root() {
        let mut r = record();
        r.activity_context = None;
        let ctx = node_context(&r, "a");
        assert_eq!(
            ctx.root_activity_id.as_deref(),
            Some("default:workflow:workflow.run:r_1")
        );
        assert_eq!(run_record("default", &r).parent_id, None);
        assert_eq!(
            run_record("default", &r).root_id.as_deref(),
            Some("default:workflow:workflow.run:r_1")
        );
    }

    #[test]
    fn records_hold_no_input_result_error_or_path() {
        let mut r = record();
        r.nodes.insert("build".into(), cp(NodeState::Failed));
        let run = serde_json::to_string(&run_record("default", &r)).unwrap();
        let node =
            serde_json::to_string(&node_record("default", &r, "build", &r.nodes["build"])).unwrap();
        for json in [run, node] {
            assert!(!json.contains("SENTINEL"), "{json}");
        }
    }

    #[test]
    fn run_states_follow_the_run_status() {
        let state = |edit: &dyn Fn(&mut WorkflowRunRecord)| {
            let mut r = record();
            edit(&mut r);
            let rec = run_record("default", &r);
            (rec.observed_state, rec.capabilities)
        };
        assert_eq!(
            state(&|_| {}),
            (
                ObservedState::Running,
                vec!["stop".to_owned(), "pause".to_owned()]
            )
        );
        assert_eq!(
            state(&|r| r.paused = true),
            (
                ObservedState::Paused,
                vec!["stop".to_owned(), "resume".to_owned()]
            )
        );
        assert_eq!(
            state(&|r| r.status = RunStatus::Completed),
            (ObservedState::Completed, vec![])
        );
        assert_eq!(
            state(&|r| r.status = RunStatus::Failed).0,
            ObservedState::Failed
        );
        assert_eq!(
            state(&|r| r.status = RunStatus::Cancelled).0,
            ObservedState::Stopped
        );
        assert_eq!(
            state(&|r| r.abort = true),
            (ObservedState::Stopping, vec![])
        );
    }

    #[test]
    fn node_states_and_parentage() {
        let r = record();
        let node = |s| node_record("default", &r, "build", &cp(s));
        assert_eq!(
            node(NodeState::Pending).observed_state,
            ObservedState::Pending
        );
        assert_eq!(
            node(NodeState::Running).observed_state,
            ObservedState::Running
        );
        assert_eq!(
            node(NodeState::Done).observed_state,
            ObservedState::Completed
        );
        assert_eq!(
            node(NodeState::Failed).observed_state,
            ObservedState::Failed
        );
        assert_eq!(
            node(NodeState::Cancelled).observed_state,
            ObservedState::Stopped
        );
        let rec = node(NodeState::Running);
        assert_eq!(rec.id, "default:workflow:workflow.node:r_1:build");
        assert_eq!(rec.external_id, "r_1:build");
        assert_eq!(
            rec.parent_id.as_deref(),
            Some("default:workflow:workflow.run:r_1")
        );
        assert_eq!(rec.context.workflow_node_id.as_deref(), Some("build"));
        assert!(rec.capabilities.is_empty());
    }
}

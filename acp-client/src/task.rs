//! `<ns>::task`: another agent hands this agent one task. The task is sent
//! with `harness::send`, so the harness owns its session and transcript as
//! for a person's message, and the end of the turn it runs in is written to
//! state scope `agent_tasks`, where an observer notifies the delegating agent of it, as
//! `claude::task` and `pi::task` do.

use std::time::{SystemTime, UNIX_EPOCH};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::AgentEntry;
use crate::host::state_set;
use crate::manager::Manager;
use crate::report::{Report, TurnOutcome};
use crate::runtime::lock;

pub const TASK_SCOPE: &str = "agent_tasks";
const SEND_FN: &str = "harness::send";
/// `harness::send` waits for this worker's `harness::turn`, which the
/// harness gives 10 s.
const SEND_TIMEOUT_MS: u64 = 30_000;
/// The `error` of a task whose turn was stopped.
pub const STOPPED: &str = "The turn was stopped before it finished.";

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskRequest {
    /// The child's self-contained goal. It cannot see the caller's context,
    /// so name every resource it needs.
    pub task: String,
    /// The child's session. Choose it to observe the outcome before calling;
    /// minted when absent.
    pub session_id: Option<String>,
    /// The delegating session, which the child is nested under.
    pub parent_session_id: Option<String>,
    /// The folder the agent works in; else the session's, else the harness's default.
    pub cwd: Option<String>,
    /// A model of this agent, as its harness lists them.
    pub model: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TaskResponse {
    pub session_id: String,
    pub started: bool,
}

/// A task waiting for the end of its turn. Kept in memory only: a worker
/// restart forgets it, and its outcome is never written.
pub(crate) struct Task {
    agent: String,
    task: String,
    parent_session_id: Option<String>,
    /// The id the harness gives the task's message: `e_idem_` and the send's
    /// idempotency key. Only the turn that carries it is the task's.
    entry_id: String,
    /// The turn it runs in, once one started.
    turn_id: Option<String>,
}

/// What agents read in `engine::functions::list`.
pub fn description(entry: &AgentEntry) -> String {
    format!(
        "Delegate one task to {name} through ACP and return its session id immediately: the sub-agent shape, it never parks the caller. \
         The task runs as one turn of the {ns} harness in that session; pass `parent_session_id` to nest it under the session that delegated it. \
         To be notified when it ends: choose a session_id, observe state::on-changed with filters {{ \"input.scope\": {{ \"$eq\": \"{TASK_SCOPE}\" }}, \"input.key\": {{ \"$eq\": session_id }} }} BEFORE calling, then pass that session_id here with the task. \
         A session_id you leave out is minted, and that observer never fires. \
         The event's new_value is the outcome: session_id, parent_session_id, agent, task, status (done or error), result (the agent's last reply), error. \
         A child whose worker restarts writes no outcome: set lifecycle.expires_in_ms on the observer.",
        name = entry.name,
        ns = entry.harness_id(),
    )
}

impl Manager {
    /// Sends the task to the harness and returns once it accepted it; a
    /// refusal is the caller's error, and nothing is written for it.
    pub async fn task(&self, key: &str, req: TaskRequest) -> Result<TaskResponse, String> {
        let entry = self
            .entry(key)
            .await
            .ok_or_else(|| format!("acp-client has no agent {key}"))?;
        if req.task.trim().is_empty() {
            return Err("The task is empty.".into());
        }
        let harness = entry.harness_id();
        // Chosen here, not by the harness: the turn starts inside the send,
        // so the task must be known before it.
        let session_id = req
            .session_id
            .clone()
            .unwrap_or_else(|| format!("s_{}", uuid::Uuid::new_v4().simple()));
        // New for each call, so no send is deduplicated.
        let idempotency_key = format!("acp_task_{}", uuid::Uuid::new_v4().simple());
        let entry_id = format!("e_idem_{idempotency_key}");
        {
            let mut tasks = lock(&self.runs.tasks);
            if tasks.contains_key(&session_id) {
                return Err(format!(
                    "A task is already running in the session {session_id}."
                ));
            }
            let task = Task {
                agent: harness.clone(),
                task: req.task.clone(),
                parent_session_id: req.parent_session_id.clone(),
                entry_id: entry_id.clone(),
                turn_id: None,
            };
            tasks.insert(session_id.clone(), task);
        }
        let mut payload = json!({"harness": harness, "session_id": session_id, "message": req.task,
            "idempotency_key": idempotency_key});
        if let Some(model) = req.model {
            payload["model"] = json!(model);
        }
        if let Some(cwd) = req.cwd {
            payload["options"] = json!({"metadata": {"fs_scope": {"root": cwd}}});
        }
        // As `claude::task` links its child.
        if let Some(parent) = req.parent_session_id {
            payload["session"] =
                json!({"metadata": {"parent_session_id": parent, "spawned_by": "agent"}});
        }
        // The task's turn binds it, inside the send or later from the queue.
        // A task whose turn started inside the send has its end written,
        // bound or settled already.
        let unbound = |tasks: &std::collections::HashMap<String, Task>| {
            tasks
                .get(&session_id)
                .is_some_and(|t| t.entry_id == entry_id && t.turn_id.is_none())
        };
        let sent = self
            .host()
            .call(SEND_FN, payload.clone(), SEND_TIMEOUT_MS)
            .await;
        if sent.is_err() && unbound(&lock(&self.runs.tasks)) {
            // The same key again: a send that landed (queued, or still
            // waiting on the session) answers deduplicated, so its turn keeps
            // its outcome and a caller's retry does not run the task twice.
            if let Err(error) = self.host().call(SEND_FN, payload, SEND_TIMEOUT_MS).await {
                let mut tasks = lock(&self.runs.tasks);
                if unbound(&tasks) {
                    // shortcut: a first send that lands only after this retry
                    // failed still runs its turn, and no outcome is written.
                    tasks.remove(&session_id);
                    return Err(error);
                }
            }
        }
        Ok(TaskResponse {
            session_id,
            started: true,
        })
    }

    /// Writes the outcome of the task whose turn `report` ends, once; the
    /// turns no task started write nothing. `reply` is the agent's last text.
    pub(crate) async fn settle_task(&self, report: &Report, reply: &str) {
        let session_id = &report.session_id;
        let (status, error) = match report.status {
            Some(TurnOutcome::Completed) => ("done", None),
            Some(TurnOutcome::Cancelled) => ("error", Some(STOPPED.to_string())),
            _ => ("error", report.reason.clone()),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let (entry_id, value) = {
            let tasks = lock(&self.runs.tasks);
            let ours = tasks
                .get(session_id)
                .filter(|t| t.turn_id.as_deref() == Some(report.turn_id.as_str()));
            let Some(task) = ours else { return };
            let value = json!({
                "session_id": session_id,
                "parent_session_id": task.parent_session_id,
                "agent": task.agent,
                "task": task.task,
                "status": status,
                "result": Some(reply).filter(|r| !r.is_empty()),
                "error": error,
                "updated_at_ms": now.map_or(0, |d| d.as_millis() as u64),
            });
            (task.entry_id.clone(), value)
        };
        // Best effort, as `claude::task`'s: the transcript has the reply either way.
        if let Err(error) = state_set(self.host().as_ref(), TASK_SCOPE, session_id, value).await {
            tracing::warn!(%session_id, %error, "could not write the task's outcome");
        }
        // Removed only now: the session takes no new task until this outcome is written.
        let mut tasks = lock(&self.runs.tasks);
        if tasks
            .get(session_id)
            .is_some_and(|t| t.entry_id == entry_id)
        {
            tasks.remove(session_id);
        }
    }
}

impl crate::runtime::Runs {
    /// The task waiting in `session_id` runs as `turn_id` when that turn
    /// carries the task's message.
    pub(crate) fn bind_task(&self, session_id: &str, turn_id: &str, user_entry_id: &str) {
        if let Some(task) = lock(&self.tasks).get_mut(session_id)
            && task.entry_id == user_entry_id
        {
            task.turn_id.get_or_insert_with(|| turn_id.to_string());
        }
    }
}

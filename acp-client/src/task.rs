//! `<ns>::task`: another agent hands this agent one task. The task is sent
//! with `harness::send`, so the harness owns its session and transcript as
//! for a person's message, and the end of the turn it runs in is written to
//! state scope `agent_tasks`, where the delegating agent is woken by it, as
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
    /// The turn it runs in, once one started.
    turn_id: Option<String>,
}

/// What agents read in `engine::functions::list`.
pub fn description(entry: &AgentEntry) -> String {
    format!(
        "Delegate one task to {name} through ACP and return its session id immediately: the sub-agent shape, it never parks the caller. \
         The task runs as one turn of the {ns} harness in that session; pass `parent_session_id` to nest it under the session that delegated it. \
         To be woken when it ends: choose a session_id, observe state::on-changed with filters {{ \"input.scope\": {{ \"$eq\": \"{TASK_SCOPE}\" }}, \"input.key\": {{ \"$eq\": session_id }} }} BEFORE calling, then pass that session_id here with the task. \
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
                turn_id: None,
            };
            tasks.insert(session_id.clone(), task);
        }
        let mut payload =
            json!({"harness": harness, "session_id": session_id, "message": req.task});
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
        match self.host().call(SEND_FN, payload, SEND_TIMEOUT_MS).await {
            Ok(answer) => {
                // Usually bound already, as the harness started the turn
                // inside the send; a queued message's turn starts later.
                if answer["queued"] != true
                    && let Some(turn_id) = answer["turn_id"].as_str()
                {
                    self.runs.bind_task(&session_id, turn_id);
                }
                Ok(TaskResponse {
                    session_id,
                    started: true,
                })
            }
            Err(error) => {
                lock(&self.runs.tasks).remove(&session_id);
                Err(error)
            }
        }
    }

    /// Writes the outcome of the task whose turn `report` ends, once; the
    /// turns no task started write nothing. `reply` is the agent's last text.
    pub(crate) async fn settle_task(&self, report: &Report, reply: &str) {
        let session_id = &report.session_id;
        let task = {
            let mut tasks = lock(&self.runs.tasks);
            let ours = tasks
                .get(session_id)
                .is_some_and(|t| t.turn_id.as_deref() == Some(report.turn_id.as_str()));
            ours.then(|| tasks.remove(session_id)).flatten()
        };
        let Some(task) = task else { return };
        let (status, error) = match report.status {
            Some(TurnOutcome::Completed) => ("done", None),
            Some(TurnOutcome::Cancelled) => ("error", Some(STOPPED.to_string())),
            _ => ("error", report.reason.clone()),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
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
        // Best effort, as `claude::task`'s: the transcript has the reply either way.
        if let Err(error) = state_set(self.host().as_ref(), TASK_SCOPE, session_id, value).await {
            tracing::warn!(%session_id, %error, "could not write the task's outcome");
        }
    }
}

impl crate::runtime::Runs {
    /// The task waiting in `session_id` runs as `turn_id`, unless it has a turn already.
    pub(crate) fn bind_task(&self, session_id: &str, turn_id: &str) {
        if let Some(task) = lock(&self.tasks).get_mut(session_id) {
            task.turn_id.get_or_insert_with(|| turn_id.to_string());
        }
    }
}

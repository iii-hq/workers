//! The conversations the worker runs: one state row per iii session, the
//! live agent process of each, the turn that runs in it,
//! `<ns>::harness::turn`, which accepts a turn and leaves the work to
//! `turn::run`, and `<ns>::harness::cancel`, which stops it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio::time::timeout;

use crate::cache::AgentCache;
use crate::host::{Host, state_get, state_set};
use crate::manager::Manager;
use crate::process::{self, AgentProcess};
use crate::report::{REPORT_BACKOFF, Report};
use crate::rpc::Inbound;
use crate::turn;
use crate::writer::STREAM_BATCH;

pub const SESSION_SCOPE: &str = "acp_client_session";

/// Each ACP request of a turn but the prompt.
pub const RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// `session/resume` and `session/load`, which may replay a long conversation.
pub const RESUME_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a cancelled prompt has to answer before its process is stopped.
pub const CANCEL_GRACE: Duration = Duration::from_secs(10);
pub const PROGRESS_EVERY: Duration = Duration::from_secs(5);
/// `session/close` at the idle stop; the process is stopped either way.
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// One iii session's ACP side, keyed by the session id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    pub session_id: String,
    /// The key of the agent's entry.
    pub agent: String,
    /// Of the entry the ACP session was opened with.
    pub fingerprint: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_session_id: Option<String>,
    /// Set while a turn runs, for the boot sweep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_entry_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    /// The completed report not delivered yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
}

#[derive(Debug, Clone)]
pub struct RunTimings {
    pub rpc: Duration,
    pub resume: Duration,
    pub cancel_grace: Duration,
    pub stop_grace: Duration,
    /// At most one streamed transcript write per batch.
    pub stream_batch: Duration,
    /// At most one progress report per this.
    pub progress_every: Duration,
    pub report_backoff: Vec<Duration>,
    /// `None`: the configuration's `idle_timeout_s`.
    pub idle: Option<Duration>,
    /// `None`: the configuration's `turn_idle_timeout_s`.
    pub turn_idle: Option<Duration>,
}

impl Default for RunTimings {
    fn default() -> Self {
        RunTimings {
            rpc: RPC_TIMEOUT,
            resume: RESUME_TIMEOUT,
            cancel_grace: CANCEL_GRACE,
            stop_grace: process::STOP_GRACE,
            stream_batch: STREAM_BATCH,
            progress_every: PROGRESS_EVERY,
            report_backoff: REPORT_BACKOFF.to_vec(),
            idle: None,
            turn_idle: None,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TurnRequest {
    /// The iii session.
    pub session_id: String,
    pub turn_id: String,
    /// The harness the session runs in, `acp-<key>`.
    pub harness: String,
    /// The user message, as the transcript holds it.
    pub message: Value,
    #[serde(default)]
    pub user_entry_id: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub thinking_level: Option<String>,
    /// The session's working folder.
    pub cwd: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TurnResponse {
    pub accepted: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CancelRequest {
    pub session_id: String,
    pub turn_id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelResponse {
    /// False when that turn is not running here.
    pub cancelling: bool,
}

#[derive(Default)]
pub struct Runs {
    conversations: Mutex<HashMap<String, Arc<Conversation>>>,
}

impl Runs {
    fn conversation(&self, session_id: &str, key: &str) -> Arc<Conversation> {
        lock(&self.conversations)
            .entry(session_id.to_string())
            .or_insert_with(|| {
                Arc::new(Conversation {
                    key: key.to_string(),
                    live: Mutex::default(),
                    turn: Mutex::default(),
                })
            })
            .clone()
    }

    /// The conversations of `key` with a process up or a turn running.
    pub(crate) fn live_sessions(&self, key: &str) -> usize {
        lock(&self.conversations)
            .values()
            .filter(|c| c.key == key)
            .filter(|c| {
                lock(&c.live).is_some()
                    || lock(&c.turn)
                        .as_ref()
                        .is_some_and(|h| h.phase == Phase::Running)
            })
            .count()
    }
}

/// Neither lock is ever held across an await.
pub(crate) struct Conversation {
    /// The agent's key: a session's harness never changes.
    key: String,
    pub(crate) live: Mutex<Option<Live>>,
    pub(crate) turn: Mutex<Option<TurnHandle>>,
}

/// An agent process with its ACP session open.
pub(crate) struct Live {
    pub(crate) process: AgentProcess,
    pub(crate) inbound: UnboundedReceiver<Inbound>,
    pub(crate) acp_session_id: String,
    /// What the agent last told about this session's options.
    pub(crate) values: AgentCache,
    /// Of the entry the process was started with.
    pub(crate) fingerprint: String,
    pub(crate) cwd: String,
    /// The idle stop, armed while no turn holds the process.
    pub(crate) idle: Option<JoinHandle<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Phase {
    Running,
    /// The agent is done; the completed report is on its way.
    Reporting,
}

pub(crate) struct TurnHandle {
    pub(crate) turn_id: String,
    pub(crate) phase: Phase,
    events: UnboundedSender<TurnEvent>,
    task: JoinHandle<()>,
}

pub(crate) enum TurnEvent {
    /// The person stopped the turn.
    Cancel,
    /// The harness ended the turn already: stop it and write nothing more.
    Stale,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Manager {
    /// Accepts a turn and starts it in the background: the harness waits at
    /// most 10 s for this answer, so nothing here touches the agent.
    pub async fn turn(
        self: &Arc<Self>,
        key: &str,
        req: TurnRequest,
    ) -> Result<TurnResponse, String> {
        let entry = self
            .entry(key)
            .await
            .ok_or_else(|| format!("acp-client has no agent {key}"))?;
        if req.harness != entry.harness_id() {
            return Err(format!(
                "This turn is for the harness {}, but this is {}.",
                req.harness,
                entry.harness_id()
            ));
        }
        let (session_id, turn_id) = (req.session_id.clone(), req.turn_id.clone());
        let conv = self.runs.conversation(&session_id, key);
        let (events, events_rx) = mpsc::unbounded_channel();
        // The task waits for its row, so the slot is claimed before the
        // first await and a second call cannot slip in.
        let (go, row_rx) = oneshot::channel();
        {
            let mut slot = lock(&conv.turn);
            // The harness starts a turn only once it ended the last one, so a
            // turn still running here outlived the harness's Stop deadline,
            // or its turn call timed out: the harness's view wins.
            let previous = match slot.take() {
                Some(h) if h.phase == Phase::Running && h.turn_id == turn_id => {
                    *slot = Some(h);
                    return Ok(TurnResponse { accepted: true });
                }
                Some(h) if h.phase == Phase::Running => {
                    let _ = h.events.send(TurnEvent::Stale);
                    Some(h.task)
                }
                // Its report is stale once the harness starts the next turn.
                Some(h) => {
                    h.task.abort();
                    Some(h.task)
                }
                None => None,
            };
            let timings = &self.options.run;
            let wait = timings.cancel_grace + timings.stop_grace;
            let (manager, conv, sender) = (self.clone(), conv.clone(), events.clone());
            let task = tokio::spawn(async move {
                let Ok(row) = row_rx.await else { return };
                // The last turn hands its process back as it ends.
                if let Some(previous) = previous {
                    let _ = timeout(wait, previous).await;
                }
                turn::run(manager, conv, entry, req, row, (sender, events_rx)).await;
            });
            *slot = Some(TurnHandle {
                turn_id: turn_id.clone(),
                phase: Phase::Running,
                events,
                task,
            });
        }
        let host = self.host().as_ref();
        let saved = async {
            let row = load_row(host, &session_id).await?.unwrap_or_default();
            let row = SessionRow {
                session_id: session_id.clone(),
                agent: key.to_string(),
                turn_id: Some(turn_id.clone()),
                assistant_entry_id: None,
                question_id: None,
                report: None,
                ..row
            };
            save_row(host, &row).await.map(|()| row)
        };
        match saved.await {
            Ok(row) => {
                let _ = go.send(row);
                Ok(TurnResponse { accepted: true })
            }
            Err(error) => {
                // Dropping `go` ends its task; a newer call may own the slot.
                let mut slot = lock(&conv.turn);
                if slot.as_ref().is_some_and(|h| h.turn_id == turn_id) {
                    *slot = None;
                }
                Err(format!("Could not save the conversation's state: {error}"))
            }
        }
    }

    /// Asks the running turn `turn_id` to stop; the turn reports its end.
    pub async fn cancel(&self, key: &str, req: CancelRequest) -> CancelResponse {
        let conv = lock(&self.runs.conversations)
            .get(&req.session_id)
            .filter(|c| c.key == key)
            .cloned();
        let cancelling = conv.is_some_and(|conv| {
            lock(&conv.turn).as_ref().is_some_and(|h| {
                h.phase == Phase::Running
                    && h.turn_id == req.turn_id
                    && h.events.send(TurnEvent::Cancel).is_ok()
            })
        });
        CancelResponse { cancelling }
    }
}

async fn load_row(host: &dyn Host, session_id: &str) -> Result<Option<SessionRow>, String> {
    let Some(value) = state_get(host, SESSION_SCOPE, session_id).await? else {
        return Ok(None);
    };
    match serde_json::from_value(value) {
        Ok(row) => Ok(Some(row)),
        Err(error) => {
            tracing::warn!(%session_id, %error, "ignoring an unreadable session row");
            Ok(None)
        }
    }
}

pub(crate) async fn save_row(host: &dyn Host, row: &SessionRow) -> Result<(), String> {
    let value = serde_json::to_value(row).map_err(|e| e.to_string())?;
    state_set(host, SESSION_SCOPE, &row.session_id, value).await
}

/// Clears the turn from the row, unless the row already names a newer one.
pub(crate) async fn clear_turn(host: &dyn Host, session_id: &str, turn_id: &str) {
    let row = match load_row(host, session_id).await {
        Ok(Some(row)) if row.turn_id.as_deref() == Some(turn_id) => row,
        Ok(_) => return,
        Err(error) => {
            tracing::warn!(%session_id, %turn_id, %error, "could not read the session row to clear its turn");
            return;
        }
    };
    let row = SessionRow {
        turn_id: None,
        assistant_entry_id: None,
        question_id: None,
        report: None,
        ..row
    };
    if let Err(error) = save_row(host, &row).await {
        tracing::warn!(%session_id, %turn_id, %error, "could not clear the session row's turn");
    }
}

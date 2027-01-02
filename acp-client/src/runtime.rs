//! The conversations the worker runs: one state row per iii session, the
//! live agent process of each, the turn that runs in it,
//! `<ns>::harness::turn`, which accepts a turn and leaves the work to
//! `turn::run`, `<ns>::harness::cancel`, which stops it,
//! `<ns>::harness::answer`, which carries a card's answer to it, and
//! `<ns>::harness::release`, which frees a conversation between turns for a
//! switch to another harness; a turn for another agent stops the earlier
//! one's process first. Also the stop of a removed agent, the shutdown, and
//! the boot sweep that settles the turns a stopped worker left.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;

use crate::allow::{ChatFolder, Named};
use crate::asked::Asked;
use crate::between::{Between, Parked};
use crate::cache::AgentCache;
use crate::config::HARNESS_PREFIX;
use crate::habits::Begun;
use crate::history::{HistoryAnswer, HistoryStatus, Loaded, write_history};
use crate::host::{Host, state_get, state_list, state_set};
use crate::manager::Manager;
use crate::model_options::ModelOption;
use crate::options::MOVED;
use crate::permission::{ASK_WITHDRAW_FN, AnswerRequest, AnswerResponse};
use crate::process::{self, AgentProcess};
use crate::report::{self, ErrorKind, REPORT_BACKOFF, Report, TurnOutcome};
use crate::rpc::Inbound;
use crate::subagents::Subagents;
use crate::task::Task;
use crate::transcript::{StopReason, Write};
use crate::turn;
use crate::uploads;
use crate::writer::{STREAM_BATCH, TranscriptWriter, WRITE_TIMEOUT_MS};

mod deleted;
pub use deleted::SessionDeleted;

pub const SESSION_SCOPE: &str = "acp_client_session";

/// Each ACP request of a turn but the prompt.
pub const RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// `session/resume` and `session/load`, which may replay a long conversation.
pub const RESUME_TIMEOUT: Duration = Duration::from_secs(120);
/// Kiro lists it well within 100 ms of the answer.
const MODEL_LISTED: Duration = Duration::from_secs(2);
/// How long a cancelled prompt has to answer before its process is stopped.
pub const CANCEL_GRACE: Duration = Duration::from_secs(10);
/// Kiro was seen to drop one sent within half a second of the prompt.
const CANCEL_HOLD: Duration = Duration::from_secs(2);
pub const PROGRESS_EVERY: Duration = Duration::from_secs(5);
/// `session/close` at the idle stop; the process is stopped either way.
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// harness::handoff::render.
pub const RENDER_TIMEOUT: Duration = Duration::from_secs(15);
/// What the agent says between turns closes as one message after this long
/// without a word: a burst of output with no message id of its own.
pub const QUIET: Duration = Duration::from_secs(2);
/// How long the worker's shutdown waits for the processes to stop and for
/// their last writes, which retry for minutes against a hung engine: what
/// is left is dropped then, which kills the processes at once.
pub const SHUTDOWN: Duration = Duration::from_secs(8);
/// What the boot sweep adds to the reply of a turn the worker was running.
pub const RESTARTED: &str = "acp-client restarted during this turn, so the reply ends here.";

/// One iii session's ACP side, keyed by the session id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    pub session_id: String,
    /// The key of the agent's entry.
    pub agent: String,
    /// Of the entry the ACP session was last opened with.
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
    /// Owed the earlier messages since the agent session was opened, until
    /// the agent answered a prompt that carried them.
    #[serde(default)]
    pub context_owed: bool,
    /// The user entry the owed earlier messages end before: that of the turn
    /// that opened the agent session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_before: Option<String>,
    /// The agent session was started outside this worker and no prompt from
    /// here has reached it yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adopted: bool,
    /// The agent session was opened with the iii note in its system prompt,
    /// which every resume gives again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note_in_system: bool,
    /// The mode the agent session started in, before any was set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_mode: Option<String>,
    /// The chat's permission mode set the session's mode, which goes back to
    /// `start_mode` when that no longer does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mode_by_chat: bool,
    /// On Manual its agent asks before it changes a file in the chat's folder
    /// too. Not in a session from before this was kept: that one stays in the
    /// mode it ran in, until the chat ran on Auto or Full.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks_edits: bool,
    /// The agent's last process started with what makes it ask, as the chat's
    /// permission mode wanted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asks_from_start: bool,
    /// The `CODEX_HOME` the agent session was opened under (harness-hub
    /// W8, D468): an agent that keeps its sessions there finds it nowhere else.
    /// Absent: the agent's own (`~/.codex`), as every row before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// The folder whose own Codex settings the conversation was told stay out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_out: Option<String>,
    /// The conversation was told what is known of the agent's asking.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub told_asks: bool,
}

impl SessionRow {
    /// Nothing is owed any more.
    pub(crate) fn context_paid(&mut self) {
        self.context_owed = false;
        self.context_before = None;
    }

    /// The row with its agent session forgotten; a turn being settled stays.
    pub(crate) fn released(self) -> SessionRow {
        SessionRow {
            acp_session_id: None,
            fingerprint: String::new(),
            cwd: String::new(),
            adopted: false,
            note_in_system: false,
            start_mode: None,
            mode_by_chat: false,
            asks_edits: false,
            asks_from_start: false,
            told_asks: false,
            home: None,
            ..self
        }
    }
}

#[derive(Debug, Clone)]
pub struct RunTimings {
    pub rpc: Duration,
    pub resume: Duration,
    /// How long a model set before the agent listed any may take to show.
    pub model_listed: Duration,
    pub cancel_grace: Duration,
    /// How long a stop's `session/cancel` waits for the agent to begin.
    pub cancel_hold: Duration,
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
    /// Between turns, the open message closes after this much quiet.
    pub quiet: Duration,
    pub shutdown: Duration,
    pub render_timeout: Duration,
}

impl Default for RunTimings {
    fn default() -> Self {
        RunTimings {
            rpc: RPC_TIMEOUT,
            resume: RESUME_TIMEOUT,
            model_listed: MODEL_LISTED,
            cancel_grace: CANCEL_GRACE,
            cancel_hold: CANCEL_HOLD,
            stop_grace: process::STOP_GRACE,
            stream_batch: STREAM_BATCH,
            progress_every: PROGRESS_EVERY,
            report_backoff: REPORT_BACKOFF.to_vec(),
            idle: None,
            turn_idle: None,
            quiet: QUIET,
            shutdown: SHUTDOWN,
            render_timeout: RENDER_TIMEOUT,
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
    /// The effort by the agent's own name (`max`), or `default`, from a client
    /// without `model_options`; wins over `thinking_level`.
    pub reasoning_effort: Option<String>,
    /// What was picked for the model, by the ids of its `option_descriptors`;
    /// wins over both. An option left out has its default, an empty list
    /// resets all but the modes. Absent (an older harness): the chat keeps
    /// what it has. A mode is not taken here, only by `options::set`.
    #[serde(default)]
    pub model_options: Option<Vec<ModelOption>>,
    /// The session's working folder.
    pub cwd: Option<String>,
    /// The account the harness resolved for the turn, for an agent that
    /// runs on an account family (harness-hub W8: Codex's). Absent from an
    /// older harness, or where no worker holds the family: the agent runs
    /// as before.
    #[serde(default)]
    pub account: Option<TurnAccount>,
    /// What the conversation's client tells the agent about it
    /// (chat-harnesses Part 9, H47): the end of the iii note.
    #[serde(default)]
    pub instructions: Option<String>,
    /// The conversation has limits: `harness::limits::check` says what a
    /// command may do with iii (chat-harnesses Part 9, H56).
    #[serde(default)]
    pub limited: bool,
    /// With `limited`: the person knows that a rule of theirs lets the agent
    /// past them, and the turn runs all the same (H57).
    #[serde(default)]
    pub unheld: bool,
    /// A person wrote `message`; said in a conversation with limits alone,
    /// where any other one is never a command of the agent's.
    #[serde(default)]
    pub person: bool,
    /// What was said aloud in the conversation before `message`, for the
    /// agent to know: a block of its own, after the person's words.
    #[serde(default)]
    pub said: Option<String>,
}

/// `account` of a turn: as `harness::send` resolved it, frozen for the turn.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
pub struct TurnAccount {
    /// The account id in its family.
    pub id: String,
    /// `session`, `project`, `global` (the default account) or `fallback`
    /// (the built-in one, as the family's owner didn't answer, D479).
    #[serde(default)]
    pub source: Option<String>,
    /// The account family; absent: Claude Code's.
    #[serde(default)]
    pub family: Option<String>,
    /// The name people gave it, for the turn's words.
    #[serde(default)]
    pub name: Option<String>,
    /// Why a `fallback` account runs: the family's owner didn't answer.
    #[serde(default)]
    pub why: Option<String>,
}

impl TurnAccount {
    /// How a person reads it: its name, else its id.
    pub fn named(&self) -> &str {
        self.name
            .as_deref()
            .filter(|n| !n.is_empty())
            .unwrap_or(&self.id)
    }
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

/// Every field defaults, so a request without ids is refused, not failed.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SteerRequest {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turn_id: String,
    #[serde(default)]
    pub harness: String,
    /// The person's message, as the transcript holds it.
    #[serde(default)]
    pub message: Value,
    #[serde(default)]
    pub user_entry_id: String,
    /// As a turn's.
    #[serde(default)]
    pub said: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SteerResponse {
    pub accepted: bool,
    /// Why it was refused, for the harness's log.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// How long a steer waits for the turn: well under the harness's 3 s, after
/// which it queues the message anyway, so a late yes cannot deliver it twice.
const STEER_WAIT: Duration = Duration::from_millis(1500);

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReleaseRequest {
    pub session_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AdoptRequest {
    pub session_id: String,
    /// The agent's own id of the session to continue.
    pub agent_session_id: String,
    /// The folder the agent session ran in, where the chat resumes it.
    pub cwd: String,
    /// Copies the session's earlier messages, as the agent replays them on ACP `session/load`, into the chat before it is bound, when the chat has no message yet.
    #[serde(default)]
    pub history: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AdoptResponse {
    Adopted {
        #[serde(flatten)]
        history: Option<HistoryAnswer>,
    },
    Refused {
        reason: AdoptRefusal,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AdoptRefusal {
    InvalidId,
    NoFolder,
    CannotResume,
    Started,
    InUse,
}

/// An agent session id a client may pass on: the agent's adapter joins it
/// into a file path unchecked.
pub(crate) fn is_session_id(id: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    !id.is_empty() && id.len() <= 128 && id.bytes().all(plain)
}

/// The absolute path of a folder on this machine: where a resumed session
/// can run.
pub(crate) fn is_folder(path: &str) -> bool {
    Path::new(path).is_absolute() && Path::new(path).is_dir()
}

fn started(name: &str) -> AdoptResponse {
    AdoptResponse::Refused {
        reason: AdoptRefusal::Started,
        message: format!("This chat has already run, so it cannot continue a {name} session."),
    }
}

// ade/web/src/lib/turn-failure.ts finds this sentence at a line's end to say it on the failure card: change both together.
const PREPARING: &str = "This chat is still being prepared. Send the message again in a moment.";

pub(crate) fn cannot_resume(name: &str) -> String {
    format!("{name} cannot continue a session it started elsewhere.")
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ReleaseResponse {
    Released,
    Busy { reason: BusyReason },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BusyReason {
    Turn,
    Subagent,
}

#[derive(Default)]
pub struct Runs {
    conversations: Mutex<HashMap<String, Arc<Conversation>>>,
    /// Held by `Manager::adopt` from its check that the chat never ran to its
    /// write: two imports of one agent session at once would both pass.
    adopting: tokio::sync::Mutex<()>,
    /// A chat cannot start a turn during its adoption or deletion.
    preparing: Mutex<HashMap<String, Preparation>>,
    /// The tasks `<ns>::task` sent, by session id, until their turn ends.
    pub(crate) tasks: Mutex<HashMap<String, Task>>,
}

impl Runs {
    /// The session's conversation for `key`, and another agent's
    /// conversation it replaced.
    fn conversation(
        &self,
        convs: &mut HashMap<String, Arc<Conversation>>,
        session_id: &str,
        key: &str,
    ) -> Result<(Arc<Conversation>, Option<Arc<Conversation>>), String> {
        // Under the conversations lock, where adopt marks the chat.
        if lock(&self.preparing).contains_key(session_id) {
            return Err(PREPARING.to_string());
        }
        if let Some(conv) = convs.get(session_id).filter(|c| c.key == key) {
            return Ok((conv.clone(), None));
        }
        let conv = Arc::new(Conversation {
            key: key.to_string(),
            live: Mutex::default(),
            stopping: Mutex::default(),
            turn: Mutex::default(),
        });
        let replaced = convs.insert(session_id.to_string(), conv.clone());
        Ok((conv, replaced))
    }

    /// The conversations of `key` with a process up or a turn running.
    pub(crate) fn live_sessions(&self, key: &str) -> usize {
        lock(&self.conversations)
            .values()
            .filter(|c| c.key == key)
            .filter(|c| {
                lock(&c.live).as_ref().is_some_and(Parked::is_up)
                    || lock(&c.turn)
                        .as_ref()
                        .is_some_and(|h| h.phase == Phase::Running)
            })
            .count()
    }
}

/// No lock is ever held across an await.
pub(crate) struct Conversation {
    /// The key of the agent whose turns it runs; a turn for another agent
    /// replaces the conversation.
    pub(crate) key: String,
    /// The process while no turn holds it.
    pub(crate) live: Mutex<Option<Parked>>,
    /// Processes a turn found stopping for being idle, left to finish that.
    pub(crate) stopping: Mutex<Vec<Parked>>,
    pub(crate) turn: Mutex<Option<TurnHandle>>,
}

/// An agent process with its ACP session open.
pub(crate) struct Live {
    pub(crate) process: AgentProcess,
    pub(crate) inbound: UnboundedReceiver<Inbound>,
    pub(crate) acp_session_id: String,
    /// The iii session's id.
    pub(crate) session_id: String,
    /// The process started in a conversation with limits that hold it.
    pub(crate) limited: bool,
    /// A rule of the person's lets it past its limits (`rules.rs`), or did
    /// when it started: Codex keeps the rules it started with.
    pub(crate) lifted: bool,
    /// What the agent last told about this session's options.
    pub(crate) values: AgentCache,
    /// The options written in this session since the process opened it.
    pub(crate) written: BTreeSet<String>,
    /// The entry key the process was started with.
    pub(crate) key: String,
    /// Of the entry the process was started with.
    pub(crate) fingerprint: String,
    /// Of the entry the process was started with: a built-in gets its row's `iii_cli_env`.
    pub(crate) builtin: bool,
    /// What was to run its turns in place of its command when it started.
    pub(crate) app_server: Option<crate::route::Direct>,
    /// The agent's sign-in count when the process started.
    pub(crate) sign_ins: u64,
    pub(crate) cwd: String,
    /// The account and folder the process started on (harness-hub W8).
    pub(crate) placed: crate::account::Placed,
    /// `metadata.account_in_use` is still to be written for it.
    pub(crate) in_use_due: Arc<std::sync::atomic::AtomicBool>,
    /// It started with what makes it ask.
    pub(crate) asks_from_start: bool,
    /// The mode it was started in, for an agent that takes one there.
    pub(crate) begun: Option<Begun>,
    /// Only held: the files pi asks with go when this does, with the process.
    pub(crate) _pi_asks: Option<crate::pi::Asks>,
    /// Keeps the word valid and remembers which models this process took.
    pub(crate) gateway: Option<crate::gateway::Handed>,
    /// Its cards offer no "always".
    pub(crate) once_only: bool,
    /// The folder `cwd` led to when the process started. What the level
    /// `edits` allows is in it, wherever `cwd` leads later.
    pub(crate) folder: Option<ChatFolder>,
    /// The agent has the iii note in its system prompt.
    pub(crate) note_in_system: bool,
    /// The session was opened new, or an adopted one was resumed, with the
    /// iii note's conditions met, and no prompt has carried the note yet.
    pub(crate) note_owed: bool,
    /// The note's conditions held when the process started: a prompt that
    /// carries the earlier messages carries the note too.
    pub(crate) iii_note: bool,
    /// The agent's own sub-agents.
    pub(crate) subagents: Subagents,
    /// What the agent says with no prompt open.
    pub(crate) between: Between,
    /// What its running tool calls named, which a permission request may
    /// leave out.
    pub(crate) named: Named,
    /// What its running tool calls are about, for the cards that ask.
    pub(crate) asked: Asked,
}

impl Live {
    /// The chat's folder, as it was given and as it is on disk.
    pub(crate) fn home(&self) -> Vec<&Path> {
        let given = Path::new(&self.cwd);
        let real = self.folder.as_ref().map(ChatFolder::path);
        std::iter::once(given).chain(real).collect()
    }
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
    events: TurnSender,
    /// Closed when accept has finished writing this turn's initial row.
    accepting: Option<oneshot::Receiver<()>>,
    task: JoinHandle<()>,
    /// The turn's process, which outlives the task when it is aborted.
    live: Arc<tokio::sync::Mutex<Option<Live>>>,
}

/// The way into a running turn. A stop is also flagged as it is sent, for a
/// wait inside the turn that reads no events.
#[derive(Clone)]
pub(crate) struct TurnSender {
    events: UnboundedSender<TurnEvent>,
    stopping: watch::Sender<bool>,
}

impl TurnSender {
    fn channel() -> (TurnSender, UnboundedReceiver<TurnEvent>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let stopping = watch::Sender::new(false);
        (TurnSender { events, stopping }, receiver)
    }

    /// False when the turn reads no more events.
    pub(crate) fn send(&self, event: TurnEvent) -> bool {
        let stops = event.stops();
        let sent = self.events.send(event).is_ok();
        // Flagged after it is queued: whoever wakes on the flag finds the stop.
        if stops {
            self.stopping.send_replace(true);
        }
        sent
    }

    /// Waits until the turn is told to stop.
    pub(crate) async fn stopped(&self) {
        let mut stopping = self.stopping.subscribe();
        // `self` holds the sender, so the channel never closes here.
        let _ = stopping.wait_for(|stop| *stop).await;
    }
}

pub(crate) enum TurnEvent {
    /// The person stopped the turn.
    Cancel,
    /// The harness ended the turn already: stop it and write nothing more.
    Stale,
    /// The agent's entry is gone or disabled: stop it and fail the turn with
    /// this text a person reads.
    Remove(String),
    /// The person answered a card; the turn says whether it was its open one.
    Answer(AnswerRequest, oneshot::Sender<bool>),
    /// A message's text blocks the person sent while the turn runs, and the
    /// person's row, written before the agent gets the message; the turn says
    /// why it cannot take it now, else sends it to the agent.
    Steer(Vec<Value>, Write, oneshot::Sender<Result<(), &'static str>>),
}

impl TurnEvent {
    pub(crate) fn stops(&self) -> bool {
        !matches!(self, TurnEvent::Answer(..) | TurnEvent::Steer(..))
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Ends a turn the harness has moved past: a running one stops and writes
/// nothing more; a reporting one's report is stale.
fn superseded(h: TurnHandle) -> JoinHandle<()> {
    match h.phase {
        Phase::Running => {
            h.events.send(TurnEvent::Stale);
        }
        Phase::Reporting => h.task.abort(),
    }
    h.task
}

impl Manager {
    /// Accepts a turn and starts it in the background: the harness waits at
    /// most 10 s for this answer, so nothing here touches the agent. A task
    /// whose message this turn carries runs as this turn.
    pub async fn turn(
        self: &Arc<Self>,
        key: &str,
        req: TurnRequest,
    ) -> Result<TurnResponse, String> {
        let (session_id, turn_id) = (req.session_id.clone(), req.turn_id.clone());
        self.runs
            .bind_task(&session_id, &turn_id, &req.user_entry_id);
        let accepted = self.accept(key, req).await;
        if let Err(error) = &accepted {
            // The harness fails a turn its worker did not take.
            let report = Report::completed(
                &session_id,
                &turn_id,
                TurnOutcome::Failed,
                Some(error.clone()),
                None,
                None,
            );
            self.settle_task(&report, "", false).await;
        }
        accepted
    }

    async fn accept(self: &Arc<Self>, key: &str, req: TurnRequest) -> Result<TurnResponse, String> {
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
        let conv;
        let (events, events_rx) = TurnSender::channel();
        // The task waits for its row, so the slot is claimed before the
        // first await and a second call cannot slip in.
        let (go, row_rx) = oneshot::channel();
        let (_accepting, accepted) = oneshot::channel();
        {
            // A deletion that finds this conversation must also find its turn.
            let mut convs = lock(&self.runs.conversations);
            let replaced;
            (conv, replaced) = self.runs.conversation(&mut convs, &session_id, key)?;
            let old_turn = replaced
                .as_ref()
                .and_then(|old| lock(&old.turn).take())
                .map(superseded);
            let mut slot = lock(&conv.turn);
            // The harness starts a turn only once it ended the last one, so a
            // turn still running here outlived the harness's Stop deadline,
            // or its turn call timed out: the harness's view wins.
            let previous = match slot.take() {
                Some(h) if h.phase == Phase::Running && h.turn_id == turn_id => {
                    *slot = Some(h);
                    return Ok(TurnResponse { accepted: true });
                }
                Some(h) => Some(superseded(h)),
                // A replaced conversation leaves this slot empty.
                None => old_turn,
            };
            let timings = &self.options.run;
            let wait = timings.cancel_grace + timings.stop_grace;
            let (manager, conv, sender) = (self.clone(), conv.clone(), events.clone());
            let live = Arc::new(tokio::sync::Mutex::new(None));
            let held = live.clone();
            let task = tokio::spawn(async move {
                let row = row_rx.await;
                // The last turn hands its process back as it ends.
                if let Some(previous) = previous {
                    let _ = timeout(wait, previous).await;
                }
                // Also when the row was not saved: the old agent's last writes land first.
                if let Some(old) = replaced {
                    stop_idle(&[old]).await;
                }
                let Ok(row) = row else { return };
                turn::run(manager, conv, entry, req, row, held, (sender, events_rx)).await;
            });
            *slot = Some(TurnHandle {
                turn_id: turn_id.clone(),
                phase: Phase::Running,
                events,
                accepting: Some(accepted),
                task,
                live,
            });
        }
        let host = self.host().as_ref();
        let saved = async {
            // Read before the turn runs, so its first request knows whether the chat asks.
            let (row, ()) =
                tokio::try_join!(load_row(host, &session_id), self.load_options(&session_id))?;
            let row = row.unwrap_or_default();
            let row = if row.agent == key {
                row
            } else {
                row.released()
            };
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
                if lock(&self.runs.preparing).get(&session_id) == Some(&Preparation::Delete) {
                    return Err("The chat was deleted.".into());
                }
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
        let cancelling = self.send_event(key, &req.session_id, &req.turn_id, TurnEvent::Cancel);
        CancelResponse { cancelling }
    }

    /// Hands the person's answer to the running turn `turn_id`, which answers
    /// the agent when the card is its open one.
    pub async fn answer(&self, key: &str, req: AnswerRequest) -> AnswerResponse {
        let (session_id, turn_id) = (req.session_id.clone(), req.turn_id.clone());
        let (reply, delivered) = oneshot::channel();
        self.send_event(key, &session_id, &turn_id, TurnEvent::Answer(req, reply));
        // Dropped unanswered when no such turn runs, or it ended first.
        let delivered = delivered.await.unwrap_or(false);
        AnswerResponse { delivered }
    }

    /// Hands a message the person sent while `turn_id` runs to that turn,
    /// which sends it to the agent at once when it can; a refusal makes the
    /// harness queue it as a turn of its own.
    pub async fn steer(&self, key: &str, req: SteerRequest) -> SteerResponse {
        let refuse = |reason: &str| SteerResponse {
            accepted: false,
            reason: Some(reason.to_string()),
        };
        if req.session_id.is_empty() || req.turn_id.is_empty() || req.user_entry_id.is_empty() {
            return refuse("missing session, turn or entry ids");
        }
        if uploads::has_files(&req.message) {
            return refuse("a message with files attached waits for a turn of its own");
        }
        let content = req.message.get("content").and_then(Value::as_array);
        let blocks: Vec<&Value> = content.into_iter().flatten().collect();
        let mut prompt = uploads::plain(&blocks, false);
        let blank = |b: &Value| b["text"].as_str().is_none_or(|t| t.trim().is_empty());
        if prompt.iter().all(blank) {
            return refuse("the message is empty");
        }
        if crate::turn::may_read_as_slash(&prompt) {
            return refuse("a slash command runs as a turn of its own");
        }
        prompt.extend(crate::turn::said_block(req.said.as_deref()));
        let (reply, taken) = oneshot::channel();
        let row = Write::User {
            entry_id: req.user_entry_id.clone(),
            content: content.cloned().unwrap_or_default(),
        };
        let event = TurnEvent::Steer(prompt, row, reply);
        if !self.send_event(key, &req.session_id, &req.turn_id, event) {
            return refuse("no turn with that id runs in this chat");
        }
        match timeout(STEER_WAIT, taken).await {
            Ok(Ok(Ok(()))) => SteerResponse {
                accepted: true,
                reason: None,
            },
            Ok(Ok(Err(reason))) => refuse(reason),
            Ok(Err(_)) => refuse("the turn did not take it: it had not prompted yet, or it ended"),
            Err(_) => refuse("the turn did not answer in time"),
        }
    }

    /// Between turns, stops the session's processes, whatever agent ran it,
    /// and forgets its agent session, so another harness can take the chat.
    /// `key` is the agent asked.
    pub async fn release(
        self: &Arc<Self>,
        key: &str,
        req: ReleaseRequest,
    ) -> Result<ReleaseResponse, String> {
        // One that arrives after the chat moved on would stop the next
        // agent's process and empty what the chat picked there. Asked before
        // anything is stopped: one that cannot tell leaves the agent session.
        if self.runs_elsewhere(key, &req.session_id).await? {
            return Err(MOVED.into());
        }
        // The chat's options as they are now: a release that gets to them
        // after they changed leaves them.
        let rev = self.options_rev(&req.session_id).await?;
        let conv = {
            let mut convs = lock(&self.runs.conversations);
            let held = convs.get(&req.session_id);
            let busy = held.is_some_and(|c| lock(&c.turn).is_some());
            // Never waits: the turn's report needs the session lock the switch holds.
            if busy {
                return Ok(ReleaseResponse::Busy {
                    reason: BusyReason::Turn,
                });
            }
            // A process still stopping is not checked: its sub-agents end as lost.
            let working =
                held.is_some_and(|c| lock(&c.live).as_ref().is_some_and(Parked::subagent_working));
            if working {
                return Ok(ReleaseResponse::Busy {
                    reason: BusyReason::Subagent,
                });
            }
            convs.remove(&req.session_id)
        };
        if let Some(conv) = conv {
            stop_idle(&[conv]).await;
        }
        let host = self.host().as_ref();
        if let Some(row) = load_row(host, &req.session_id).await? {
            save_row(host, &row.released()).await?;
        }
        // A chat that comes back to this agent starts from the settings.
        self.release_options(&req.session_id, key, rev).await?;
        Ok(ReleaseResponse::Released)
    }

    /// Before a chat's first turn, names the agent session, started outside
    /// this worker, that the turn resumes.
    pub async fn adopt(&self, key: &str, req: AdoptRequest) -> Result<AdoptResponse, String> {
        let entry = self
            .entry(key)
            .await
            .ok_or_else(|| format!("acp-client has no agent {key}"))?;
        let name = &entry.name;
        let refuse = |reason, message: String| Ok(AdoptResponse::Refused { reason, message });
        let id = &req.agent_session_id;
        if !is_session_id(id) {
            return refuse(
                AdoptRefusal::InvalidId,
                format!("{id:?} is not a {name} session id."),
            );
        }
        let cwd = &req.cwd;
        if !is_folder(cwd) {
            return refuse(
                AdoptRefusal::NoFolder,
                format!("The folder {cwd} that the {name} session ran in is not there."),
            );
        }
        // With nothing cached yet the turn falls back by itself when the agent refuses.
        let caps = self.cache(key).await.map(|cache| cache.caps);
        if caps
            .as_ref()
            .is_some_and(|caps| !caps.resume && !caps.load_session)
        {
            return refuse(AdoptRefusal::CannotResume, cannot_resume(name));
        }
        let host = self.host().as_ref();
        let session_id = &req.session_id;
        // Until adopt ends no turn starts in the chat, so none runs on a new agent session meanwhile.
        let _preparing = {
            let convs = lock(&self.runs.conversations);
            let mut preparing = lock(&self.runs.preparing);
            if convs.contains_key(session_id) || preparing.contains_key(session_id) {
                return Ok(started(name));
            }
            preparing.insert(session_id.clone(), Preparation::Adopt);
            Preparing(&self.runs, session_id.clone(), Preparation::Adopt)
        };
        let loaded = if req.history {
            if let Some(refused) = self.taken_elsewhere(key, name, session_id, id).await? {
                return Ok(refused);
            }
            Some(match caps {
                Some(caps) if !caps.load_session => Loaded::CannotLoad,
                _ => self.load_history(&entry, id, cwd).await,
            })
        } else {
            None
        };
        let _adopting = self.runs.adopting.lock().await;
        // Deletion can overtake the history read.
        if lock(&self.runs.preparing).get(session_id) != Some(&Preparation::Adopt) {
            return Ok(started(name));
        }
        if let Some(refused) = self.taken_elsewhere(key, name, session_id, id).await? {
            return Ok(refused);
        }
        let nothing = |history| HistoryAnswer {
            history,
            messages: 0,
            first_message: None,
        };
        let history = match loaded {
            None => None,
            Some(Loaded::Replayed(h)) => {
                let budget = self.options.probe.history_write;
                Some(write_history(host, session_id, name, &h, budget).await?)
            }
            Some(Loaded::CannotLoad) => Some(nothing(HistoryStatus::Empty)),
            Some(Loaded::Failed(error)) => {
                tracing::warn!(agent = %key, %session_id, %error, "the agent could not load the session's earlier messages");
                Some(nothing(HistoryStatus::Failed))
            }
        };
        let row = SessionRow {
            session_id: session_id.clone(),
            agent: key.to_string(),
            fingerprint: entry.fingerprint(),
            cwd: cwd.clone(),
            acp_session_id: Some(id.clone()),
            adopted: true,
            asks_edits: true,
            ..SessionRow::default()
        };
        save_row(host, &row).await?;
        Ok(AdoptResponse::Adopted { history })
    }

    /// `started` or `in_use`, when either applies.
    async fn taken_elsewhere(
        &self,
        key: &str,
        name: &str,
        session_id: &str,
        id: &str,
    ) -> Result<Option<AdoptResponse>, String> {
        let host = self.host().as_ref();
        // Any row counts: a release clears the session and the turn but keeps the row.
        let ran = lock(&self.runs.conversations).contains_key(session_id)
            || load_row(host, session_id).await?.is_some();
        if ran {
            return Ok(Some(started(name)));
        }
        if self.continued_elsewhere(key, id, Some(session_id)).await? {
            return Ok(Some(AdoptResponse::Refused {
                reason: AdoptRefusal::InUse,
                message: format!("Another chat already continues this {name} session."),
            }));
        }
        Ok(None)
    }

    /// True when a chat other than `except` that still exists continues the agent session `id` of `key`.
    pub(crate) async fn continued_elsewhere(
        &self,
        key: &str,
        id: &str,
        except: Option<&str>,
    ) -> Result<bool, String> {
        let host = self.host().as_ref();
        for value in state_list(host, SESSION_SCOPE).await? {
            // As in the boot sweep: an unreadable row holds no session to protect.
            let Ok(row) = serde_json::from_value::<SessionRow>(value) else {
                continue;
            };
            if Some(row.session_id.as_str()) == except
                || row.agent != key
                || row.acp_session_id.as_deref() != Some(id)
            {
                continue;
            }
            // Its last cancel or close may still be on the way.
            if lock(&self.runs.preparing).get(&row.session_id) == Some(&Preparation::Delete) {
                return Ok(true);
            }
            let chat = host
                .call(
                    "session::get",
                    json!({"session_id": row.session_id}),
                    10_000,
                )
                .await?;
            if !chat.is_null() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// False when `turn_id` is not running in that session of `key`.
    fn send_event(&self, key: &str, session_id: &str, turn_id: &str, event: TurnEvent) -> bool {
        let conv = lock(&self.runs.conversations)
            .get(session_id)
            .filter(|c| c.key == key)
            .cloned();
        conv.is_some_and(|conv| {
            lock(&conv.turn).as_ref().is_some_and(|h| {
                h.phase == Phase::Running && h.turn_id == turn_id && h.events.send(event)
            })
        })
    }

    /// The entry of `key` is gone: its running turns fail with `why`, its
    /// idle processes stop, and its conversations are forgotten.
    pub(crate) async fn stop_agent(&self, key: &str, why: String) {
        let gone: Vec<Arc<Conversation>> = lock(&self.runs.conversations)
            .extract_if(|_, conv| conv.key == key)
            .map(|(_, conv)| conv)
            .collect();
        for conv in &gone {
            if let Some(h) = lock(&conv.turn).as_ref()
                && h.phase == Phase::Running
            {
                h.events.send(TurnEvent::Remove(why.clone()));
            }
        }
        stop_idle(&gone).await;
    }

    /// The worker is stopping: every process stops, and the rows keep the
    /// turns in flight for the next boot's sweep.
    pub(crate) async fn stop_all(&self) {
        let all: Vec<Arc<Conversation>> = lock(&self.runs.conversations)
            .drain()
            .map(|(_, conv)| conv)
            .collect();
        let turns: Vec<TurnHandle> = all
            .iter()
            .filter_map(|conv| lock(&conv.turn).take())
            .inspect(|h| h.task.abort())
            .collect();
        // An aborted turn leaves its process behind, stopped like an idle
        // one so that its sub-agents end as lost.
        let run = &self.options.run;
        let stops = async {
            let mut stops = JoinSet::new();
            for h in turns {
                let _ = h.task.await;
                let mut live = h.live.lock().await.take();
                let grace = run.stop_grace;
                stops.spawn(async move { Live::stop(&mut live, grace).await });
            }
            // Every aborted turn is done, so no process moves between slots any more.
            spawn_idle_stops(&all, &mut stops);
            stops.join_all().await;
        };
        if timeout(run.shutdown, stops).await.is_err() {
            // A parked process no stop reached yet dies with its task.
            for conv in &all {
                lock(&conv.live).take();
                lock(&conv.stopping).clear();
            }
            tracing::warn!(
                "the agents' last writes did not end in time, so their processes were killed without them"
            );
        }
    }

    /// Settles every turn the rows say was in flight when the worker last
    /// stopped. Returns once the rows are read; each turn settles in its own
    /// task, because a report waits for the harness.
    pub async fn boot_sweep(self: &Arc<Self>) {
        let rows = match state_list(self.host().as_ref(), SESSION_SCOPE).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "could not read the session rows; no turn is settled");
                return;
            }
        };
        for value in rows {
            let row: SessionRow = match serde_json::from_value(value) {
                Ok(row) => row,
                Err(error) => {
                    tracing::warn!(%error, "ignoring an unreadable session row");
                    continue;
                }
            };
            let Some(turn_id) = row.turn_id.clone() else {
                continue;
            };
            let manager = self.clone();
            tokio::spawn(async move { manager.settle_restarted(row, turn_id).await });
        }
    }

    /// Ends the turn a stopped worker left: its report when it had one, else
    /// the reply closed with an error, the card withdrawn and a failure.
    async fn settle_restarted(&self, row: SessionRow, turn_id: String) {
        let host = self.host();
        let session_id = &row.session_id;
        let report = match row.report {
            Some(report) => report,
            None => {
                if let Some(entry_id) = &row.assistant_entry_id {
                    self.close_reply(&row, &turn_id, entry_id).await;
                }
                if let Some(question_id) = &row.question_id {
                    let payload = json!({"session_id": session_id, "question_id": question_id});
                    // Already settled, or gone with the harness: nothing to withdraw.
                    if let Err(error) = host.call(ASK_WITHDRAW_FN, payload, WRITE_TIMEOUT_MS).await
                    {
                        tracing::debug!(%session_id, %question_id, %error, "could not withdraw the card");
                    }
                }
                Report::completed(
                    session_id,
                    &turn_id,
                    TurnOutcome::Failed,
                    Some(RESTARTED.into()),
                    Some(ErrorKind::WorkerRestarted),
                    None,
                )
            }
        };
        let backoff = &self.options.run.report_backoff;
        report::send_until_delivered(host.as_ref(), &report, backoff).await;
        clear_turn(host.as_ref(), session_id, &turn_id).await;
    }

    /// Ends the reply the worker was streaming with `RESTARTED`.
    async fn close_reply(&self, row: &SessionRow, turn_id: &str, entry_id: &str) {
        let host = self.host();
        let session_id = &row.session_id;
        let payload = json!({"session_id": session_id, "entry_id": entry_id});
        let content = match host
            .call("session::get-message", payload, WRITE_TIMEOUT_MS)
            .await
        {
            Ok(answer) => answer["entry"]["message"]["content"].as_array().cloned(),
            Err(error) => {
                tracing::warn!(%session_id, %entry_id, %error, "could not read the reply to close it");
                None
            }
        };
        // Never written, or unreadable: an update would replace what it holds.
        let Some(mut content) = content else { return };
        content.push(json!({"type": "text", "text": RESTARTED}));
        let harness = format!("{HARNESS_PREFIX}{}", row.agent);
        let batch = self.options.run.stream_batch;
        let mut writer = TranscriptWriter::new(host.clone(), session_id, turn_id, &harness, batch);
        let close = Write::CloseAssistant {
            entry_id: entry_id.to_string(),
            content,
            stop_reason: StopReason::Error,
        };
        writer.apply(vec![close]).await;
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Preparation {
    Adopt,
    Delete,
}

struct Preparing<'a>(&'a Runs, String, Preparation);

impl Drop for Preparing<'_> {
    fn drop(&mut self) {
        let mut preparing = lock(&self.0.preparing);
        if preparing.get(&self.1) == Some(&self.2) {
            preparing.remove(&self.1);
        }
    }
}

/// Stops the idle processes of `convs` side by side.
pub(crate) async fn stop_idle(convs: &[Arc<Conversation>]) {
    let mut stops = JoinSet::new();
    spawn_idle_stops(convs, &mut stops);
    stops.join_all().await;
}

/// The stop of each idle process of `convs`, and of each one still stopping.
fn spawn_idle_stops(convs: &[Arc<Conversation>], stops: &mut JoinSet<()>) {
    for conv in convs {
        let parked = lock(&conv.live).take();
        let stopping = std::mem::take(&mut *lock(&conv.stopping));
        for parked in parked.into_iter().chain(stopping) {
            stops.spawn(parked.stop());
        }
    }
}

pub(crate) async fn load_row(
    host: &dyn Host,
    session_id: &str,
) -> Result<Option<SessionRow>, String> {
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

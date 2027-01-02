//! One turn: start the agent in the conversation's folder, open its ACP
//! session, apply the model, effort and mode, prompt, stream what the agent
//! says into the transcript, and report the end to the harness.

mod asking;

use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::allow::{self, ChatFolder, Named};
use crate::between::{self, Between, Parked};
use crate::cache::{AgentCache, OptionKind, ProbeStatus, SelectOption};
use crate::config::{AgentEntry, AutoAllow};
use crate::descriptors::EFFORT;
use crate::elicitation::{self, Form, MAX_NOTICE_MESSAGE_CHARS};
use crate::gateway::profile::{Access, Kind as Profile, Selection};
use crate::habits::{self, AsksBy, Begun, Habits, Modes};
use crate::handoff::{self, Handoff, Omitted, Rendered, range_hint};
use crate::launch::TurnEnd;
use crate::limits::{self, Said};
use crate::manager::Manager;
use crate::media::{self, Pictures};
use crate::model_options::{self, Picks};
use crate::names;
use crate::opencode;
use crate::options::{self, AgentOption, ChatMode, ChatRecord, ModeRule, OptionValue};
use crate::permission::{
    self, ASK_OPEN_FN, ASK_OPEN_TIMEOUT_MS, ASK_WITHDRAW_FN, AnswerRequest, Card, single_line,
};
use crate::pi;
use crate::process::{self, AgentProcess, SpawnError, SpawnSpec};
use crate::report::{self, Context, Delivery, ErrorKind, Report, TurnOutcome};
use crate::rpc::{Inbound, RpcClient, RpcError};
use crate::runtime::{
    Conversation, Live, Phase, RunTimings, SessionRow, TurnEvent, TurnRequest, TurnSender,
    clear_turn, lock, save_row, stop_idle,
};
use crate::subagents::Subagents;
use crate::transcript::{
    End, Mapper, StopReason, Write, declined_notice, early_stop_notice, stop_reason, stopped_notice,
};
use crate::uploads::{self, Folder, Prompt};
use crate::wire::{self, TurnTracker, Wire};
use crate::writer::{TranscriptWriter, WRITE_TIMEOUT_MS};

/// Lines of stderr the reply shows when the agent exits, cut to the last
/// `EXIT_TAIL_CHARS`; the report's reason keeps the last line only.
const EXIT_TAIL_LINES: usize = 20;
const EXIT_TAIL_CHARS: usize = 2000;
const REASON_CHARS: usize = 200;
/// Questions the card could not show get a notice up to this many times a
/// turn; later ones are only logged.
const MAX_UNSHOWN_QUESTION_NOTICES: u32 = 3;

// The note's first line and its two last sentences: `history::strip_iii` finds the note by them.
pub const NOTE_HEAD: &str =
    "[Note from iii, the workspace this conversation runs in. The person did not write this note.]";
pub const NOTE_TAIL: &str = "The person's message follows.";
pub const NOTE_TAIL_BEFORE_CONTEXT: &str =
    "The earlier part of this conversation follows, then the person's message.";

/// The iii note as a system prompt to append, for an agent that takes one: a
/// note before the person's words would be what the agent names its session
/// after (Codex reads the first 4,000 characters of the first prompt).
/// `instructions`: what the conversation's client says of it
/// ([`TurnRequest::instructions`]), at the end of each of the three notes.
pub fn iii_cli_system_prompt(turn_idle: Duration, instructions: Option<&str>) -> Value {
    json!({
        "mode": "append",
        "content": [{"type": "text", "text": note_with_tail(turn_idle, "", instructions, "")}],
    })
}

/// The first block of the first prompt of an agent session opened with
/// `session/new`, when the agent's shell can reach this engine with `iii`
/// and the agent takes no [`iii_cli_system_prompt`]. `turn_idle` is how long a silent agent keeps its
/// turn, which an `iii observe` must stay under.
pub fn iii_cli_note(turn_idle: Duration, instructions: Option<&str>) -> String {
    note_with_tail(turn_idle, "", instructions, &format!("\n{NOTE_TAIL}"))
}

/// [`iii_cli_note`] for a prompt that carries the earlier part of the
/// conversation before the person's message; `omitted` names what that part
/// left out.
pub fn iii_cli_note_before_context(
    turn_idle: Duration,
    omitted: Option<&Omitted>,
    instructions: Option<&str>,
) -> String {
    let hint = omitted.map(|o| range_hint(o) + "\n").unwrap_or_default();
    let tail = format!("\n{NOTE_TAIL_BEFORE_CONTEXT}");
    note_with_tail(turn_idle, &hint, instructions, &tail)
}

/// The file rule is for every reply, so it comes after the sentence that
/// limits what is above it to iii.
fn note_with_tail(
    turn_idle: Duration,
    hint: &str,
    instructions: Option<&str>,
    tail: &str,
) -> String {
    let said = instructions
        .map(|text| format!("\n\n{text}"))
        .unwrap_or_default();
    let limit = turn_idle.as_millis();
    let bound = limit / 2;
    format!(
        r#"{NOTE_HEAD}
You can call iii functions from your shell with the `iii` command line tool. It is on your PATH and already points at this workspace's engine.
It connects to the engine over the local network: if your shell runs in a sandbox, run `iii` with network access.
- Call a function: `iii call <function::id> key=value`, or `iii call <function::id> --json '{{"key": "value"}}'`. The result is printed as JSON.
- Find functions: `iii call engine::functions::list search=<words>` (or `prefix=<worker>::`). List the connected workers: `iii call engine::workers::list`.
- See what a function takes: `iii call engine::functions::info function_id=<function::id>`.
- This conversation's iii session id is in `$III_SESSION_ID` (its harness in `$III_HARNESS_ID`): pass it as `session_id` where a function asks for this conversation, such as `harness::observe`.
- Name another chat in your reply as @session(id="<its iii session id>"), never by a bare or guessed id: the person sees its title and can open it.
- Write to the agent of another conversation, when its work touches yours: `iii call harness::tell --json '{{"to": "<its id>", "message": "..."}}'`, as a command of its own. `iii call harness::peers` lists the last active ones of this project, with `all=true` of every one; `search=<words>` finds the others. iii adds which conversation writes. The reply comes to you as a message in this conversation: never poll for it.
- Run a sub-agent on iii's own harness: call `harness::spawn` with `task`, `model`, `parent_session_id` set to `$III_SESSION_ID` and `display` `{{"name": "<two or three words>"}}`, the name the person sees it by. It answers at once; when its `report` is `all`, the sub-agent's final reply comes back to you as a new message in this conversation when it ends. Otherwise no message comes: it already runs, so observe it as below now (on `capacity`, `harness::unobserve` one you no longer need first), then read its `harness::status` once the way below; if that read is final, use it and remove the observer as below, else wait for the observer's notification.
- To be notified when the turn of another session on iii's own harness ends (one you started with `harness::send`, say), call `harness::observe` before the send with `session_id` set to `$III_SESSION_ID`, `function_id` `session::on-status-changed` and `filters` `{{"input.session_id": {{"$eq": "<that session>"}}, "input.previous_status": {{"$eq": "working"}}, "input.status": {{"$in": ["done", "error"]}}}}`: that change is the end of its turn, success or error. Then read its reply with `iii call harness::status session_id=<that session> verbose=true`, field `result` (a failed turn's reason is in `result_error` and `failure`). It is final only when `status` there is `completed`, `failed` or `cancelled` and `observing` is false; otherwise observe the same way again, then read it once more. When a read right after observing is final, remove that observer: `iii call harness::unobserve session_id=$III_SESSION_ID id=<its observer_id>`.
- Wait for something to happen: `iii observe <function::id> --once --timeout-ms <ms>` prints the next call of that function as one JSON line and exits (`--filter` picks which call: `iii observe --help`). Use it instead of calling a function again and again, and wait for it in the same turn: a command left in the background does not bring you back once you have answered. This turn ends when you send nothing for {limit} ms, so keep `--timeout-ms` at most {bound} and run it again when it times out. If your `iii` has no `observe` command, poll with a pause instead.
- When the `directory::` functions exist, the full guide to iii is `iii call directory::skills::get id=iii`.
- When the `canvas::` functions exist, show screens on a canvas before you build them: the person sees them side by side in the iii app, plays them and writes notes on them, and the notes come to you as a message. Do it when they ask for a design, a prototype, a mockup or a new UI, or speak of a canvas. First read how to pull from one and save to it: `iii call directory::skills::get id=canvas`, then `id=canvas/craft`; with no guide there, `iii call engine::functions::list prefix=canvas::`. `canvas::notes::read` takes the person's notes: never call it for a look. Give your `session_id`, written out as `printenv III_SESSION_ID` prints it, in every `canvas::` call: without it the call counts as the person's, and their notes don't reach you.
- Workers (the programs that provide these functions) are managed by Compose, when the `compose::` functions exist. See what runs: `iii call compose::status`. Add a worker: `iii call compose::add worker=<name>`. Remove one: `iii call compose::remove worker=<name>`. Each of these two answers at once with an `operation_id` and works in the background: read `iii call compose::operation operation_id=<id>` until its `status` is `succeeded`, `failed` or `cancelled`, then confirm with `iii call engine::functions::list worker=<name>`. Restart one worker: `iii call compose::restart container=<name>`.
- Adding a worker runs new code and removing one takes its functions away: say what you are about to add, remove or restart before you do it. Always name one `container` when you restart, and never restart `acp-client`: a restart of the whole project, `compose::update`, `compose::down` and `compose::stop` can end this conversation, so leave those to the person.
{hint}Use these only when the person's request is about iii or needs one of its functions.
In every reply, link each file you name by its absolute path, with the line if you know it, so the person can open it: [retry.ts:47](/abs/path/retry.ts:47), a range as :47-51, a space as %20.{said}{tail}"#
    )
}

/// Why a turn ended before the agent answered its prompt.
enum Failure {
    SignIn,
    /// Text a person reads.
    Other(String),
    /// The agent has no such method: text a person reads.
    NoMethod(String),
    /// The session may still be there. A later turn can try to reopen it.
    KeepSession(String),
    /// The agent exited or stalled: the reply ends with `message`, the
    /// report carries the shorter `reason`.
    Agent {
        message: String,
        reason: String,
        kind: ErrorKind,
    },
}

/// How the prompt loop ended.
enum Ended {
    Answer(Result<Value, RpcError>),
    /// A v2 turn's end, said as a v1 prompt answer: the idle state, or the
    /// error that ended it.
    Idle(Result<Value, RpcError>),
    /// The cancel grace ran out.
    Killed,
    /// v2: the agent closed its output, after every frame it sent before was read.
    Closed,
    /// The agent sent nothing for the turn-idle timeout.
    Quiet,
    Gateway(String),
    Removed(String),
}

/// An update of the turn's own session whose pictures are being parked
/// apart from the turn's loop, so a stop and its deadline go on meanwhile;
/// `sent` is the update as the agent sent it, written without its pictures
/// when the turn drops the parking.
struct Preparing {
    sent: Value,
    prepared: Pin<Box<dyn Future<Output = Value> + Send>>,
}

/// A `session/prompt` of a v2 turn waiting for its answer; `own` is the
/// turn's first prompt, `id` the request id its fence names.
struct Prompted {
    id: u64,
    own: bool,
    answer: Pin<Box<dyn Future<Output = Result<Value, RpcError>> + Send>>,
}

impl From<RpcError> for Failure {
    fn from(error: RpcError) -> Self {
        // The reason decides before the code: an agent may reuse the sign-in code.
        if let Some(sentence) = error.in_use() {
            Failure::KeepSession(sentence)
        } else if error.is_auth_required() {
            Failure::SignIn
        } else if error.is_unknown_method() {
            Failure::NoMethod(error.to_string())
        } else {
            Failure::Other(error.to_string())
        }
    }
}

struct Turn {
    manager: Arc<Manager>,
    turn_idle: tokio::sync::OnceCell<Duration>,
    entry: AgentEntry,
    req: TurnRequest,
    /// The bare id in the separate gateway process. Its replies must never
    /// replace the model list or defaults of the person's ordinary profile.
    profile_model: Option<String>,
    /// The person's stricter choice, kept through the final check before the prompt.
    stricter: Option<&'static str>,
    row: SessionRow,
    mapper: Mapper,
    writer: TranscriptWriter,
    /// Parks the pictures of the agent's reply.
    pictures: Pictures,
    context: Option<Context>,
    last_progress: Option<Instant>,
    /// For the progress reports, which learn first that the turn is stale,
    /// and for a wait that a stop ends.
    events: TurnSender,
    /// The harness ended this turn already: nothing more is written, saved
    /// or reported.
    stale: bool,
    /// The agent's permission requests and questions so far, card or not.
    requests: u32,
    /// Questions answered `cancel` with a notice because no card showed them.
    unshown_questions: u32,
    /// The card waiting for the person; one at a time.
    question: Option<OpenQuestion>,
    /// Permission requests that needed a card while one was open, in order:
    /// each is judged again and shown once no card is open.
    waiting: VecDeque<Waiting>,
    /// What gave the agent its mode, where the chat's permission mode may.
    mode_rule: Option<ModeRule>,
    /// The mode an agent is in that keeps its own, where the chat's only says
    /// which it may be in.
    own_mode: Option<Option<String>>,
    /// The mode the agent's process starts in, where it takes one there.
    begun: Option<Begun>,
    /// The turn was stopped, or its agent exited: a permission request is
    /// answered `cancelled` and a question `cancel`, never shown.
    cancelling: bool,
    /// The "new agent session" notice, written once the turn knows whether
    /// the agent gets the earlier messages.
    held_notice: Option<NoResume>,
    /// The agent's sign-in count when the turn's process started.
    sign_ins: u64,
    /// Why the agent ended the turn early, from its stop reason: written
    /// after the turn's output.
    early_stop: Option<Value>,
    /// The person's last word was a no on a permission card, and the agent
    /// began nothing new since (`permission::goes_on`): what it was to.
    declined: Option<permission::Asker>,
    /// `Mapper::said` as the prompt went out: what came before it was not
    /// an answer to it.
    said_before_prompt: usize,
    /// The account and folder the turn's agent runs on (harness-hub W8).
    placed: crate::account::Placed,
    /// Why the turn runs on the built-in account, still to be said (D479).
    fallback_notice: Option<String>,
    /// The chat's options as the turn began: a pick made since is newer than
    /// the turn's `model_options`.
    options_before: ChatRecord,
    /// What became of the turn's `model_options`, still to be said.
    option_notices: Vec<String>,
    /// What stays out of the chat's folder, still to be said.
    folder_notice: Option<String>,
    /// This turn has settled whether to say what is known of the agent's
    /// asking: a chat on Full is asked for its mode once, not at each end.
    looked_at_asks: bool,
    /// The failure the turn's report carries, when its words alone don't
    /// say it may be tried again.
    failure: Option<crate::report::Failure>,
}

/// The two wordings of the "new agent session" notice.
struct NoResume {
    plain: String,
    with_context: String,
}

/// A permission request or a question shown as a card, its answer still
/// owed to the agent.
struct OpenQuestion {
    /// The agent's request id.
    id: Value,
    question_id: String,
    asked: Asked,
    rpc: RpcClient,
}

/// A permission request that waits behind an open card, not answered yet.
struct Waiting {
    /// The agent's request id.
    id: Value,
    params: Value,
    rpc: RpcClient,
}

enum Asked {
    Permission { card: Card, reject: Option<String> },
    Form(Form),
}

pub(crate) async fn run(
    manager: Arc<Manager>,
    conv: Arc<Conversation>,
    entry: AgentEntry,
    req: TurnRequest,
    row: SessionRow,
    held: Arc<tokio::sync::Mutex<Option<Live>>>,
    (sender, mut events): (TurnSender, UnboundedReceiver<TurnEvent>),
) {
    let writer = TranscriptWriter::new(
        manager.host().clone(),
        &req.session_id,
        &req.turn_id,
        &entry.harness_id(),
        manager.options.run.stream_batch,
    );
    let options_before = manager.chat_record(&req.session_id, &entry.key);
    let profile_model = manager.profile_model(&entry, req.model.as_deref());
    let mut turn = Turn {
        profile_model,
        stricter: None,
        options_before,
        option_notices: Vec::new(),
        turn_idle: tokio::sync::OnceCell::new(),
        sign_ins: manager.sign_in_count(&entry.key),
        mapper: Mapper::new(&req.turn_id),
        writer,
        pictures: Pictures::new(manager.host().clone(), &req.session_id),
        context: None,
        last_progress: None,
        events: sender,
        stale: false,
        requests: 0,
        unshown_questions: 0,
        question: None,
        waiting: VecDeque::new(),
        mode_rule: None,
        own_mode: None,
        begun: None,
        cancelling: false,
        held_notice: None,
        early_stop: None,
        declined: None,
        said_before_prompt: 0,
        placed: Default::default(),
        fallback_notice: None,
        folder_notice: None,
        looked_at_asks: false,
        failure: None,
        manager,
        entry,
        req,
        row,
    };
    // Held for the whole turn; a shutdown that aborts the turn finds the
    // process there once the guard is gone.
    let mut live = held.lock().await;
    let result = turn.drive(&conv, &mut live, &mut events).await;
    // A request read after the prompt ended may have opened one.
    turn.withdraw_all().await;
    // A progress report may have learned it after the prompt answered.
    while let Ok(event) = events.try_recv() {
        turn.note(&event);
    }
    // Nothing reads them from here: a steer or a card answer is turned down
    // at once, not once the report is out.
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    let at_no = turn.ended_at_no();
    if let Some(live) = live.as_mut() {
        let end = match &result {
            // What it still had open goes no further.
            Ok(_) if at_no => TurnEnd::Stopped,
            Ok(StopReason::Aborted) => TurnEnd::Stopped,
            Ok(StopReason::Error) | Err(_) => TurnEnd::Failed,
            Ok(_) => TurnEnd::Finished,
        };
        let mapper = &mut turn.mapper;
        let writes = live
            .subagents
            .turn_over(end, &turn.req.turn_id, mapper)
            .await;
        turn.write(writes).await;
        live.subagents.settled();
        if end == TurnEnd::Finished {
            turn.keep_window(&live.values).await;
        }
    }
    let report = turn.end(result).await;
    // Written before the report: once the harness has it, the next turn may
    // abort this one.
    let reply = turn.mapper.reply();
    turn.manager.settle_task(&report, reply, at_no).await;
    // Back before the report goes out, so the next turn finds it.
    if live.is_some() {
        between::park(&turn.manager, &conv, &mut live, &mut turn.mapper).await;
        // Checked after the process is back: `stop_agent` runs once the
        // entry is gone, and may have looked before.
        if !turn.manager.is_enabled(&turn.entry.key) {
            stop_idle(std::slice::from_ref(&conv)).await;
        }
    }
    let turn_id = turn.req.turn_id.clone();
    if let Some(handle) = lock(&conv.turn).as_mut().filter(|h| h.turn_id == turn_id) {
        handle.phase = Phase::Reporting;
    }
    let host = turn.manager.host().as_ref();
    if !turn.stale {
        turn.row.report = Some(report.clone());
        turn.save().await;
        // Delivered or stale, the turn is over for this worker either way.
        report::send_until_delivered(host, &report, &turn.timings().report_backoff).await;
    }
    clear_turn(host, &turn.req.session_id, &turn_id).await;
    let mut slot = lock(&conv.turn);
    if slot.as_ref().is_some_and(|h| h.turn_id == turn_id) {
        *slot = None;
    }
}

impl Turn {
    /// Only the ordinary profile speaks for the entry. A whole outcome
    /// replaces a probe already in flight, a later option update does not.
    async fn learn(&self, outcome: bool, f: impl FnOnce(&mut AgentCache) + Send) {
        if self.profile_model.is_none() {
            self.manager
                .write_cache(&self.entry.key, self.sign_ins, outcome, f)
                .await;
        }
    }

    async fn needs_full(&self) -> bool {
        self.profile_model.is_some()
            && Profile::of(&self.entry).is_some_and(|p| p.access == Access::Full)
            && self.manager.deciding_mode(&self.req.session_id).await != Some(ChatMode::Full)
    }

    fn fx_gateway(&self) -> bool {
        self.profile_model.is_some() && Habits::fx_acp(&self.entry)
    }

    fn launch(&self) -> String {
        let fingerprint = self.entry.fingerprint();
        match &self.profile_model {
            Some(id) => {
                let profile = Profile::of(&self.entry).expect("a gateway profile");
                profile.fingerprint(&fingerprint, id)
            }
            None => fingerprint,
        }
    }

    fn timings(&self) -> &RunTimings {
        &self.manager.options.run
    }

    /// `slot` holds the process while the turn runs; it is left empty when
    /// the process was stopped.
    async fn drive(
        &mut self,
        conv: &Conversation,
        slot: &mut Option<Live>,
        events: &mut UnboundedReceiver<TurnEvent>,
    ) -> Result<StopReason, Failure> {
        let builtins = self.manager.options.builtins;
        if let Some(missing) = self.manager.route(&self.entry).blocked() {
            return Err(Failure::Other(missing.to_string()));
        }
        if let Some(why) = self.unheld() {
            return Err(Failure::Other(why));
        }
        if self.needs_full().await {
            return Err(Failure::Other(format!(
                "{} uses a gateway model only in a chat on Full, and only while “Permission requests” of ACP agents follows the chat.",
                self.entry.name
            )));
        }
        let cwd = self.folder()?;
        self.placed = self.place().await?;
        self.fallback_notice = self.placed.fell_back.clone();
        // The process the task hands back stays in `conv.live` until it is
        // in `slot`, so a shutdown finds it in one or the other.
        let answered = lock(&conv.live).as_mut().map(Parked::wake);
        if let Some(answered) = answered {
            answered.await;
        }
        let parked = lock(&conv.live).take();
        *slot = parked.and_then(|parked| parked.take(conv));
        let asks = self.asks_from_start().await?;
        self.begun = self.begins_in().await;
        if self.fx_gateway() {
            if !self.manager.fx_manual(&self.req.session_id).await
                || self.begun.is_some_and(|b| b.mode != "ask")
                || self
                    .entry
                    .env
                    .get("FX_PERMISSION_MODE")
                    .is_some_and(|mode| mode != "ask")
            {
                return Err(Failure::Other(crate::gateway::fx::MANUAL.into()));
            }
            if self.begun.is_none() {
                self.begun = Some(Begun {
                    variable: "FX_PERMISSION_MODE",
                    mode: "ask",
                    by_chat: true,
                });
            }
        }
        if self.begun.is_some_and(|begun| begun.by_chat) && !self.row.mode_by_chat {
            self.row.mode_by_chat = true;
            self.row.asks_edits = true;
            self.save().await;
        }
        self.reuse(slot, &cwd, asks).await;
        if self.fx_gateway() && slot.is_some() {
            crate::gateway::fx::check_reuse(&self.entry)
                .await
                .map_err(Failure::Other)?;
        }
        let started = slot.is_none();
        let live = match slot {
            Some(kept) => {
                self.sign_ins = kept.sign_ins;
                kept
            }
            None => match self.start(&cwd, asks, events).await? {
                Some(started) => slot.insert(started),
                None => return Ok(StopReason::Aborted),
            },
        };
        if let Some(family) = crate::builtin::account_family(builtins, &self.entry) {
            let host = self.manager.host().clone();
            let own_folder = crate::builtin::account_home(family)
                .is_some_and(|variable| self.entry.env.contains_key(variable));
            let account = crate::account::in_use(&live.placed, family, own_folder);
            let due = live.in_use_due.clone();
            crate::account::write_in_use(
                host,
                &self.manager.in_use,
                &self.req.session_id,
                account.as_deref(),
                due,
            );
        } else if crate::builtin::replaces_family(builtins, &self.entry) {
            // A person's own entry runs on what its `env` says: nobody knows
            // its account, so the built-in's is no longer said to be in use.
            let host = self.manager.host().clone();
            let due = live.in_use_due.clone();
            crate::account::write_in_use(
                host,
                &self.manager.in_use,
                &self.req.session_id,
                None,
                due,
            );
        }
        // Now that the process has read them: it keeps those it started with.
        let lifted = self.lifted(&cwd);
        live.lifted |= lifted.is_some();
        if let Some(why) = lifted.filter(|_| !self.req.unheld) {
            self.stop_live(slot).await;
            self.failure = Some(crate::report::Failure {
                code: limits::NOT_HELD_CODE.to_string(),
                retryable: true,
            });
            return Err(Failure::Other(format!(
                "Nothing would hold {} to this conversation's limits, so it didn't get the message. {why}",
                self.entry.name
            )));
        }
        if let Err(failure) = self.apply(live, started).await {
            if live.process.rpc.is_closed() {
                self.lose(live).await;
                let live = slot.take().expect("the turn's process is up");
                return Err(self.exited(live.process).await);
            }
            return Err(failure);
        }
        let model = if let Some(id) = &self.profile_model {
            if self.fx_gateway()
                && live.values.mode().and_then(|m| m.current).as_deref() != Some("ask")
            {
                return Err(Failure::Other(crate::gateway::fx::MANUAL.into()));
            }
            let picked = Self::profile_selection(live, id)?;
            let fixed = live.gateway.as_ref().and_then(|g| g.fixed.as_ref());
            if !fixed.map_or_else(
                || crate::gateway::profile::selected(&live.values, picked.provider, &picked.acp_id),
                |fixed| fixed.confirmed(&live.values),
            ) {
                return Err(Failure::Other(
                    "The agent did not select the requested gateway model.".into(),
                ));
            }
            self.req.model.clone()
        } else {
            live.values.model().and_then(|m| m.current)
        };
        self.writer.set_model(model.as_deref().unwrap_or_default());
        live.set_model(model.as_deref().unwrap_or_default());
        self.prompt(slot, events).await
    }

    /// The account the turn's agent runs on, when its row runs on an
    /// account family; the words the turn fails with when it can't, and a
    /// failure that may be tried again when its owner didn't answer.
    async fn place(&mut self) -> Result<crate::account::Placed, Failure> {
        let family = crate::builtin::account_family(self.manager.options.builtins, &self.entry);
        let host = self.manager.host().as_ref();
        let account = self.req.account.as_ref();
        let placed = crate::account::place(host, family, account, &self.entry.name).await;
        placed.map_err(|unplaced| {
            if unplaced.retryable {
                self.failure = Some(crate::report::Failure {
                    code: crate::account::UNAVAILABLE_CODE.to_string(),
                    retryable: true,
                });
            }
            Failure::Other(unplaced.words)
        })
    }

    /// The account the turn runs on, for its reports, when it fell back from
    /// the one it was given to the built-in one (D479).
    fn ran_on(&self) -> Option<crate::report::RanOn> {
        let why = self.placed.fell_back.clone()?;
        let id = self.placed.account_id()?;
        let given = self.req.account.as_ref().map(|account| account.id.as_str());
        (given != Some(id)).then(|| crate::report::RanOn {
            id: id.to_string(),
            why: Some(why),
        })
    }

    /// Says the turn runs on the built-in account, once (D479).
    async fn write_fallback(&mut self) {
        let Some(message) = self.fallback_notice.take() else {
            return;
        };
        let data = json!({"reason": "account_fallback", "message": message, "tone": "warn"});
        let writes = self.mapper.notice("account_fallback", data);
        self.writer.apply(writes).await;
    }

    /// Says which of the turn's `model_options` were not taken, once.
    async fn write_options_notice(&mut self) {
        let told = std::mem::take(&mut self.option_notices);
        if told.is_empty() {
            return;
        }
        let data = json!({"reason": "model_options", "message": told.join(" "), "tone": "warn"});
        let writes = self.mapper.notice("model_options", data);
        self.writer.apply(writes).await;
    }

    /// Says what stays out of the chat's folder, once for a folder.
    async fn write_folder(&mut self) {
        let Some(message) = self.folder_notice.take() else {
            return;
        };
        let data = json!({"reason": "folder_not_trusted", "message": message, "tone": "warn"});
        let writes = self.mapper.notice("folder_not_trusted", data);
        self.writer.apply(writes).await;
        self.row.left_out = Some(self.row.cwd.clone());
    }

    /// Says once, in a chat that should ask, when nobody has seen the agent do
    /// so: the chat's mode promises more than is known then.
    async fn write_asks(&mut self) {
        if self.row.told_asks || self.looked_at_asks {
            return;
        }
        let table = self.manager.options.builtins;
        let known = crate::builtin::asks(table, &self.entry);
        let Some(message) = known.and_then(|asks| asks.notice(&self.entry.name)) else {
            return;
        };
        let (session_id, key) = (&self.req.session_id, &self.entry.key);
        let allowed = self.manager.level_now(session_id, key).await == AutoAllow::All;
        self.looked_at_asks = true;
        if allowed {
            return;
        }
        let data = json!({"reason": "asking_unchecked", "message": message, "tone": "info"});
        let writes = self.mapper.notice("asking_unchecked", data);
        self.writer.apply(writes).await;
        self.row.told_asks = true;
    }

    /// A stale turn writes and saves nothing more.
    fn note(&mut self, event: &TurnEvent) {
        if let TurnEvent::Stale = event {
            self.stale = true;
            self.writer.mute();
        }
    }

    fn folder(&self) -> Result<String, Failure> {
        let cwd = self.req.cwd.clone().filter(|c| !c.is_empty());
        let cwd = cwd.or_else(|| self.entry.cwd.as_ref().map(|c| c.display().to_string()));
        let Some(cwd) = cwd else {
            return Err(Failure::Other(format!(
                "This conversation has no folder: open the chat in a folder, or set a working folder for {} in the acp-client settings.",
                self.entry.name
            )));
        };
        // Checked before the spawn, which would fail with ENOENT, the error
        // of a missing command.
        if !Path::new(&cwd).is_dir() {
            return Err(Failure::Other(format!(
                "The folder {cwd} does not exist any more: open the chat in another folder."
            )));
        }
        Ok(cwd)
    }

    /// True when the agent session last ran in another folder than `cwd`
    /// and the agent would not move it there. Never for a session still
    /// marked adopted: the person asked for that one.
    fn moved(&self, cwd: &str) -> bool {
        let (was, now) = (Path::new(&self.row.cwd), Path::new(cwd));
        let same = || matches!((was.canonicalize(), now.canonicalize()), (Ok(a), Ok(b)) if a == b);
        !self.row.cwd.is_empty()
            && !self.row.adopted
            && was != now
            && !same()
            && !self.finds_sessions()
    }

    /// The agent finds a session by its id, in any folder and by any command.
    fn finds_sessions(&self) -> bool {
        crate::builtin::moves_sessions(self.manager.options.builtins, &self.entry)
    }

    /// Whether the conversation has limits and its agent asks in a mode
    /// that holds it to them (`limits.rs`).
    fn held(&self) -> bool {
        self.req.limited && !self.asks_in().is_empty()
    }

    /// Why the turn of a conversation with limits does not run, if it
    /// doesn't (`limits.rs`).
    fn unheld(&self) -> Option<String> {
        let name = &self.entry.name;
        if self.held() && self.manager.iii_url().is_none() {
            return Some(format!(
                "{name} is not told which iii engine it works for (`iii_cli` is off, or the worker's engine address cannot be passed on), so nothing would hold this conversation to its limits."
            ));
        }
        let command = may_read_as_slash(&prompt_blocks(&self.req.message, false));
        (self.req.limited && !self.req.person && command).then(|| {
            format!("A message no person wrote cannot start with \"/\": {name} would read it as a command.")
        })
    }

    /// Why the person's own rules in the agent let it past this conversation's
    /// limits, if one does (`rules.rs`).
    fn lifted(&self, cwd: &str) -> Option<String> {
        let account = self.placed.folder().map(Path::new);
        let folders = &self.manager.options.codex;
        let held = self.held().then_some(folders)?;
        held.lifted(account, Some(Path::new(cwd)))
    }

    fn asks_in(&self) -> &'static [&'static str] {
        crate::builtin::asks_in(self.manager.options.builtins, &self.entry)
    }

    /// Keeps the process the last turn left in `slot` when it can serve
    /// this one; else it is stopped.
    async fn reuse(&self, slot: &mut Option<Live>, cwd: &str, asks: bool) {
        let level = (self.manager).allows_alone(&self.req.session_id, &self.entry.key);
        let shared = self.manager.cache(&self.entry.key).await;
        let fits = slot.as_ref().is_some_and(|left| {
            // Two agents can share a launch, hence a fingerprint.
            left.key == self.entry.key
                && left.fingerprint == self.launch()
                && left.gateway.as_ref().is_none_or(|g| g.limit().is_none())
                && self.profile_model.as_ref().is_none_or(|id| Self::profile_selection(left, id).is_ok())
                && left.builtin == self.entry.builtin
                && left.app_server == self.manager.app_server_of(&self.entry)
                && left.cwd == cwd
                && left.asks_from_start == asks
                && left.begun == self.begun
                && !self.left_its_mode(left, shared.as_ref())
                // Another account is another agent process (harness-hub
                // W8, D466); how the account was chosen changes nothing.
                && left.placed.home == self.placed.home
                && left.placed.account_id() == self.placed.account_id()
                // At `edits` that folder decides: `cwd` still leads to it.
                && (level != AutoAllow::Edits || left.folder == ChatFolder::at(Path::new(cwd)))
                && !left.process.rpc.is_closed()
                // A shell it left running outside its sandbox, before the
                // limits, would go round them; so would a rule that the person
                // took away since, which it still has.
                && (!self.held() || left.limited && (!left.lifted || self.lifted(cwd).is_some()))
                // A sign-in or sign-out since it started: its agent may hold the old account.
                && left.sign_ins == self.manager.sign_in_count(&self.entry.key)
        });
        if !fits {
            Live::stop(slot, self.timings().stop_grace).await;
        }
    }

    /// The sub-agents still working end as lost, their cards written in
    /// this turn, and what the agent began between turns ends: the process
    /// is going.
    async fn lose(&mut self, live: &mut Live) {
        let writes = live.subagents.lose(&mut self.mapper).await;
        self.write(writes).await;
        live.subagents.settled();
        live.between.finish().await;
    }

    async fn stop_live(&mut self, slot: &mut Option<Live>) {
        if let Some(live) = slot.as_mut() {
            self.lose(live).await;
        }
        Live::stop(slot, self.timings().stop_grace).await;
    }

    /// Puts the conversation in what `iii call` sends to the functions that
    /// take the caller's own (`iii_caller_session`), with the entry's own
    /// defaults in `env`; an entry that sets them empty wants none. An engine
    /// that doesn't list its functions in `WITHIN` leaves the agent to say it,
    /// as the note tells it to.
    async fn say_whose(&self, env: &mut std::collections::BTreeMap<String, String>) {
        use iii_caller_session::{ENV, LIST, Takers, WITHIN, request};
        if env.get(ENV).is_some_and(|own| own.trim().is_empty()) {
            return;
        }
        let host = self.manager.host();
        let listed = host.call(LIST, request(), WITHIN.as_millis() as u64);
        let takers = match tokio::time::timeout(WITHIN, listed).await {
            Ok(Ok(list)) => Takers::in_list(&list),
            Ok(Err(error)) => {
                tracing::debug!(%error, "which functions take the caller's conversation was not read");
                Takers::default()
            }
            Err(_) => {
                tracing::debug!("which functions take the caller's conversation came too late");
                Takers::default()
            }
        };
        let there = env.get(ENV).map(String::as_str);
        if let Some(defaults) = takers.defaults(&self.req.session_id, there) {
            env.insert(ENV.to_string(), defaults);
        }
    }

    /// `None` when the turn was stopped before the agent was ready; its
    /// process is stopped then.
    async fn start(
        &mut self,
        cwd: &str,
        asks: bool,
        events: &mut UnboundedReceiver<TurnEvent>,
    ) -> Result<Option<Live>, Failure> {
        let engine_url = self.manager.iii_url();
        let agent_path = self.manager.agent_path_for(&self.entry);
        let harness_id = self.entry.harness_id();
        let refused = self.manager.v2_refused(&self.entry.key);
        let mut offer = wire::offer(self.entry.protocol, refused);
        self.sign_ins = self.manager.sign_in_count(&self.entry.key);
        // The account's folder over the entry's own: the person chose it (D465).
        let mut env = self.entry.env.clone();
        if let Some((variable, folder)) = &self.placed.home {
            env.insert(variable.to_string(), folder.clone());
        }
        if let Some(begun) = self.begun {
            if cfg!(windows) {
                env.retain(|key, _| !key.eq_ignore_ascii_case(begun.variable));
            }
            env.insert(begun.variable.to_string(), begun.mode.to_string());
        }
        // Keep the setting for reuse, even if this launch falls back.
        let app_server = self.manager.app_server_of(&self.entry);
        let mut route = self.manager.route(&self.entry);
        let server = matches!(app_server, Some(crate::route::Direct::OpenCode(_)));
        let mut once_only = Habits::of(&self.entry).is_goose();
        let mut rules = None;
        let asks_by = Habits::asks_by(&self.entry).filter(|_| asks);
        if asks && process::kilo_command(&self.entry.command) {
            process::kilo_asks(&mut env);
        }
        if asks_by == Some(AsksBy::Rules) || server {
            let version = self.manager.agent_version(&self.entry.key);
            let spec = SpawnSpec {
                command: &self.entry.command,
                args: &[],
                env: &env,
                engine_url: None,
                iii_env: &[],
                session: None,
                path: agent_path.as_deref(),
                cwd: Path::new(cwd),
                also: &[],
            };
            let settings = tokio::select! {
                settings = async {
                    if asks {
                        let given = opencode::settings(&spec, version.as_deref()).await?;
                        let direct = server && !given.once_only;
                        Ok::<_,String>((Some(given),direct))
                    } else {
                        Ok((None,opencode::installed(&spec).await))
                    }
                } => settings,
                Some(event) = next_stop(events) => {
                    self.note(&event);
                    return match event {
                        TurnEvent::Remove(why) => Err(Failure::Other(why)),
                        _ => Ok(None),
                    };
                }
            };
            let (given, direct) = settings.map_err(|why| self.asks_nobody(&why))?;
            if let Some(given) = given {
                env.insert(given.variable.to_string(), given.settings.clone());
                once_only = given.once_only;
                rules = Some(given);
            }
            if direct {
                route.direct = app_server;
            }
        }
        // The entry's own settings of that kind are the person's rules.
        route.asks = env.contains_key(opencode::SETTINGS);
        let gateway = tokio::select! {
            gateway = async {
                if let Some(id) = &self.profile_model {
                    let offer = self.manager.offer(&self.entry, false).await
                        .ok_or_else(|| Failure::Other("The gateway is unavailable.".into()))?;
                    let kind = Profile::of(&self.entry).expect("a gateway profile");
                    if let Some(variable) = kind.mode_env && !env.contains_key(variable)
                        && let Some(cache) = self.manager.cache(&self.entry.key).await
                        && let Some(mode) = cache.mode().and_then(|m| m.current)
                    {
                        env.insert(variable.into(), mode);
                    }
                    return offer.to_profile(kind, &mut env, kind.chat_home(&self.manager.options, &self.entry, &self.req.session_id), id).await.map(Some).map_err(Failure::Other);
                }
                let path = agent_path.as_deref();
                let gateway = self.manager.give_gateway(&self.entry, route, path, &mut env, false);
                let Some(gateway) = gateway.await else { return Ok(None) };
                // The models stand in the settings that hold the rules.
                let Some(rules) = &rules else {
                    return Ok(Some(gateway));
                };
                let spec = SpawnSpec {
                    command: &self.entry.command,
                    args: &[],
                    env: &env,
                    engine_url: None,
                    iii_env: &[],
                    session: None,
                    path,
                    cwd: Path::new(cwd),
                    also: &[],
                };
                let Err(why) = rules.holds_in(&spec).await else {
                    return Ok(Some(gateway));
                };
                tracing::warn!(agent = %self.entry.key, %why, "it starts without the gateway's models");
                env.insert(rules.variable.to_string(), rules.settings.clone());
                env.remove(crate::gateway::WORD);
                Ok(None)
            } => gateway?,
            Some(event) = next_stop(events) => {
                self.note(&event);
                return match event {
                    TurnEvent::Remove(why) => Err(Failure::Other(why)),
                    _ => Ok(None),
                };
            }
        };
        if self.row.asks_from_start != asks {
            self.row.asks_from_start = asks;
            self.save().await;
        }
        let mut args = self.entry.args.clone();
        if let Some(ask) = self.asking_now() {
            args.extend(ask.args.iter().map(|s| s.to_string()));
            if let Some(variable) = ask.variable {
                env.retain(|key, _| !key.eq_ignore_ascii_case(variable));
                env.insert(variable.into(), ask.mode.into());
            }
            once_only = true;
        }
        if let Some(fixed) = gateway.as_ref().and_then(|g| g.fixed.as_ref()) {
            args.extend_from_slice(&fixed.args);
        }
        self.say_whose(&mut env).await;
        let (process, inbound, opened, folder, pi_asks) = loop {
            // Each process gets its own copy of the extension.
            let mut launch;
            let (env, pi_asks) = if asks_by == Some(AsksBy::Extension) {
                launch = env.clone();
                let extension = pi::Asks::prepare(&mut launch)
                    .map_err(|error| self.asks_nobody(&error.to_string()))?;
                (&launch, Some(extension))
            } else {
                (&env, None)
            };
            let entry = &self.entry;
            // Before the process starts: `cwd` can lead elsewhere later. The
            // process starts in that same folder.
            // shortcut: off Unix a resolved path is a verbatim one, which programs
            // refuse as their folder; `cwd` as given there.
            let folder = ChatFolder::at(Path::new(cwd));
            let start = match &folder {
                Some(folder) if cfg!(unix) => folder.path(),
                _ => Path::new(cwd),
            };
            let spec = SpawnSpec {
                command: &entry.command,
                args: &args,
                env,
                engine_url: engine_url.as_deref(),
                iii_env: crate::builtin::iii_cli_env(self.manager.options.builtins, entry),
                // A process serves one conversation for its whole life.
                session: Some((&self.req.session_id, &harness_id)),
                path: agent_path.as_deref(),
                cwd: start,
                also: &[],
            };
            let resume = self.row.acp_session_id.as_deref().filter(|_| {
                self.row.fingerprint == entry.fingerprint()
                    && self.row.home.as_deref() == self.placed.folder()
                    && !self.moved(cwd)
            });
            let (process, mut inbound) = match route.spawn_at(&spec, resume) {
                Ok(spawned) => spawned,
                // Not there, or not one this computer can run.
                Err(_) if route.direct.is_some() => {
                    let missing = |missing: &str| Failure::Other(missing.to_string());
                    route.fall_back().map_err(missing)?;
                    continue;
                }
                Err(SpawnError::NotFound(_)) => {
                    return Err(Failure::Other(format!(
                        "`{}` was not found on the worker's PATH.",
                        entry.command
                    )));
                }
                Err(SpawnError::Failed(error)) => return Err(Failure::Other(error)),
            };
            let (offered, direct) = (route.offer(offer), route.direct.is_some());
            let opened = tokio::select! {
                opened = async {
                    let limit = self.timings().rpc;
                    let opened = self.open(&process, &mut inbound, cwd, offered, direct).await?;
                    match &pi_asks {
                        Some(asks) if !asks.loaded(limit).await => {
                            Err(self.asks_nobody("it did not load the extension that asks"))
                        }
                        _ => Ok(opened),
                    }
                } => opened,
                Some(event) = next_stop(events) => {
                    self.note(&event);
                    process.stop(self.timings().stop_grace).await;
                    return match event {
                        TurnEvent::Remove(why) => Err(Failure::Other(why)),
                        _ => Ok(None),
                    };
                }
            };
            // It never got through the handshake: too old, or no app server at all.
            if opened.is_err() && route.is_no_app_server(&process) {
                // shortcut: it is asked again at the next start, which takes a
                // moment; keep its version when that shows.
                process.stop(self.timings().stop_grace).await;
                let missing = |missing: &str| Failure::Other(missing.to_string());
                route.fall_back().map_err(missing)?;
                continue;
            }
            if opened.is_err() && process.rpc.refused_v2() {
                self.manager
                    .record_v2(&self.entry.key, &self.entry.fingerprint(), true)
                    .await;
                process.stop(self.timings().stop_grace).await;
                offer = Wire::V1;
                continue;
            }
            break (process, inbound, opened, folder, pi_asks);
        };
        match opened {
            Ok((acp_session_id, values, new)) => {
                // The note goes with the first prompt of a new agent session,
                // with the first prompt from here to an adopted one, or with
                // the first prompt that carries the owed earlier messages. A
                // slash command leaves them to the next prompt.
                let wants_note = self.row.context_owed || self.row.adopted;
                // Asked only when a note could go out: a missing `iii` warns.
                let iii_ok = wants_note
                    && (self.row.note_in_system
                        || engine_url.is_some() && self.iii_on_path(agent_path.as_deref(), cwd));
                let note_in_system = self.row.note_in_system;
                let iii_note = self.row.context_owed && iii_ok;
                // An adopted session never got the note: its first prompt from
                // here carries it. Nor did one whose first message never went out.
                let note_owed = iii_ok
                    && !note_in_system
                    && (self.row.context_owed || !new && self.row.adopted);
                let host = self.manager.host().clone();
                let (session_id, harness) = (&self.req.session_id, self.entry.harness_id());
                let batch = self.timings().stream_batch;
                let subagents = Subagents::new(host, session_id, &harness, batch);
                let between = Between::new(&subagents, &format!("{}_before", self.req.turn_id));
                Ok(Some(Live {
                    process,
                    inbound,
                    acp_session_id,
                    session_id: self.req.session_id.clone(),
                    limited: self.held(),
                    lifted: false,
                    values,
                    written: BTreeSet::new(),
                    key: self.entry.key.clone(),
                    fingerprint: self.launch(),
                    builtin: self.entry.builtin,
                    app_server,
                    sign_ins: self.sign_ins,
                    cwd: cwd.to_string(),
                    placed: self.placed.clone(),
                    in_use_due: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                    asks_from_start: asks,
                    begun: self.begun,
                    _pi_asks: pi_asks,
                    gateway,
                    once_only,
                    folder,
                    note_in_system,
                    note_owed,
                    iii_note,
                    subagents,
                    between,
                    named: Named::default(),
                    asked: Default::default(),
                }))
            }
            Err(_) if process.rpc.is_closed() => Err(self.exited(process).await),
            Err(failure) => {
                process.stop(self.timings().stop_grace).await;
                Err(failure)
            }
        }
    }

    /// Whether the agent's shell in `cwd` reaches this engine with `iii`.
    fn iii_reaches(&self, cwd: &str) -> bool {
        let path = self.manager.agent_path_for(&self.entry);
        self.manager.iii_url().is_some() && self.iii_on_path(path.as_deref(), cwd)
    }

    async fn system_note(&self) -> Value {
        let instructions = self.req.instructions.as_deref();
        iii_cli_system_prompt(self.turn_idle().await, instructions)
    }

    /// How long a silent agent keeps its turn: read once, so what the agent
    /// is told holds when the setting changes meanwhile.
    async fn turn_idle(&self) -> Duration {
        let read = async {
            match self.timings().turn_idle {
                Some(turn_idle) => turn_idle,
                None => self.manager.settings().await.1,
            }
        };
        *self.turn_idle.get_or_init(|| read).await
    }

    /// Whether `iii` is on the PATH the agent was started with in `cwd`.
    fn iii_on_path(&self, agent_path: Option<&str>, cwd: &str) -> bool {
        let entry = &self.entry;
        match process::find_on_agent_path("iii", &entry.env, agent_path, Path::new(cwd)) {
            Ok(()) => true,
            Err(path) => {
                // The PATH only at debug: it can be long and name private folders.
                tracing::warn!(agent = %entry.key, "iii is not on the agent's PATH, so the agent is not told how to call iii functions");
                tracing::debug!(agent = %entry.key, %path, "the PATH iii was looked up on");
                false
            }
        }
    }

    /// `initialize`, then the conversation's ACP session in `cwd`: the one
    /// the row names when the agent can resume or load it, else a new one,
    /// which the last value tells. `direct`: through a built-in bridge.
    /// What that says isn't kept once the setting is off, for an agent whose
    /// turns the adapter runs from then on.
    async fn open(
        &mut self,
        process: &AgentProcess,
        inbound: &mut UnboundedReceiver<Inbound>,
        cwd: &str,
        offer: Wire,
        direct: bool,
    ) -> Result<(String, AgentCache, bool), Failure> {
        let key = self.entry.key.clone();
        let fingerprint = self.launch();
        let mut values = AgentCache::new(&fingerprint);
        let params = wire::initialize_params(offer);
        let init = self.call(process, "initialize", params).await?;
        values.absorb_initialize(&init);
        let v2 = process.rpc.wire() == Wire::V2;
        if !direct || self.manager.app_server_of(&self.entry).is_some() {
            self.learn(true, |c| {
                c.absorb_initialize(&init);
                c.direct = direct;
                // Only an offer of 2 that was taken clears a refusal.
                if v2 && !direct {
                    c.v2_refused = false;
                }
            })
            .await;
        }
        let left_out = process.check_folder(values.agent_info.as_ref());
        let left_out = left_out.map_err(Failure::Other)?;
        let reopened = match self.row.acp_session_id.clone() {
            None => None,
            // Only a change between profiles loses access to the session.
            Some(_)
                if self.profile_model.is_some()
                    != crate::gateway::profile::gateway_session(&self.row.fingerprint) =>
            {
                self.no_resume(
                    format!("{} starts a new session in another profile without the earlier messages.", self.entry.name),
                    format!("{} starts a new session in another profile with the earlier messages as text.", self.entry.name),
                );
                None
            }
            // Never offered to an agent started another way, unless it finds
            // its sessions by their id.
            Some(_) if self.row.fingerprint != fingerprint && !self.finds_sessions() => {
                let name = &self.entry.name;
                // A built-in's command changes only when what is installed does.
                let why = if self.entry.builtin {
                    format!("{name} now starts with another command")
                } else {
                    format!("{name}'s settings changed")
                };
                self.no_resume(
                    format!("{why}, so this conversation starts a new agent session that does not remember the earlier messages."),
                    format!("{why}, so this conversation starts a new agent session, which gets the earlier messages as text."),
                );
                None
            }
            // Another account's agent keeps its sessions in another folder
            // and finds none of this one's (harness-hub W8, measured with
            // Codex): a new session there gets the earlier messages, and no
            // account's history or usage is copied into another's (D467).
            Some(_) if self.row.home.as_deref() != self.placed.folder() => {
                let (name, account) = (&self.entry.name, self.placed.account.as_ref());
                // A fallen-back turn's built-in account may have no name.
                let account = account.filter(|account| account.name.is_some());
                let why = match account {
                    Some(account) => format!(
                        "This conversation now runs on the {name} account {}, so {name} starts a new agent session there",
                        account.named()
                    ),
                    None => format!(
                        "This conversation now runs on {name}'s own account, so {name} starts a new agent session there"
                    ),
                };
                self.no_resume(
                    format!("{why}, which does not remember the earlier messages."),
                    format!("{why}, which gets the earlier messages as text."),
                );
                None
            }
            // Resumed in another folder, an agent may keep the session in
            // its first one, or refuse.
            Some(_) if self.moved(cwd) => {
                let why = format!(
                    "This chat's folder changed, so {} starts a new agent session there",
                    self.entry.name
                );
                self.no_resume(
                    format!("{why}, which does not remember the earlier messages."),
                    format!("{why}, which gets the earlier messages as text."),
                );
                None
            }
            Some(id) => self.reopen(process, inbound, &mut values, id, cwd).await?,
        };
        let mut note_in_system = false;
        let (id, new) = match reopened {
            Some(id) => (id, None),
            None => {
                let mut params = json!({"cwd": cwd, "mcpServers": []});
                self.allow_uploads(&values, &mut params);
                note_in_system = values.caps.system_prompt && self.iii_reaches(cwd);
                if note_in_system {
                    params["systemPrompt"] = self.system_note().await;
                }
                let session = self.call(process, "session/new", params).await?;
                let Some(id) = session.get("sessionId").and_then(Value::as_str) else {
                    return Err(Failure::Other(
                        "The agent opened a session without an id.".into(),
                    ));
                };
                values.absorb_session(&session);
                (id.to_string(), Some(session))
            }
        };
        // On an added account the agent's own sign-in stays as it was found
        // (D470).
        let own = !self.placed.added();
        let begun = self.begun.is_some();
        let habits = Habits::of(&self.entry);
        let begins_alone = !begun
            && habits.start_variable().is_some()
            && values.mode_id().is_some()
            && !takes_it_in_a_session(habits, &values);
        self.learn(true, |c| {
            if let Some(session) = &new {
                let saved = c.mode().and_then(|mode| mode.current);
                c.absorb_session(session);
                // The mode is this process's alone.
                match saved.filter(|_| begun) {
                    Some(saved) => c.set_current(OptionKind::Mode, &saved),
                    None if begun => {
                        let id = c.mode_id().unwrap_or_default();
                        c.forget_option(&id);
                    }
                    None => {}
                }
            } else if let Some(commands) = &values.available_commands {
                c.available_commands = Some(commands.clone());
            }
            // Reopened with no mode given, it is in the one it starts in.
            if new.is_none() && begins_alone {
                c.renew_mode(&values);
            }
            // A session opened, so the agent works now, whatever the
            // last probe found.
            if own {
                c.status = ProbeStatus::Ready;
                c.detail = None;
            }
        })
        .await;
        let modes = Modes::of(&self.entry, [&values]);
        if new.is_some() {
            self.row.acp_session_id = Some(id.clone());
            self.row.fingerprint = fingerprint;
            self.row.cwd = cwd.to_string();
            self.row.context_owed = true;
            let entry_id = &self.req.user_entry_id;
            self.row.context_before = (!entry_id.is_empty()).then(|| entry_id.clone());
            self.row.adopted = false;
            self.row.note_in_system = note_in_system;
            self.row.asks_edits |= !self.row.mode_by_chat;
            // A new Goose reports the mode we gave this process. Its probe
            // saw the person's own mode, which a chat on Full returns to.
            self.row.start_mode = if habits.is_goose() && begun {
                self.manager
                    .cache(&key)
                    .await
                    .and_then(|c| modes.current(&c))
            } else {
                modes.current(&values)
            };
            self.row.home = self.placed.folder().map(str::to_string);
            self.save().await;
        } else {
            // One adopted, or from before this was kept: what it lists is its
            // start mode, unless a mode was set in it that it may still have.
            let record = self.manager.chat_record(&self.req.session_id, &key);
            let set = modes.id(&values).is_some_and(|mode| {
                record.values.contains_key(&mode) || record.waiting.contains(&mode)
            });
            let known = set || self.row.start_mode.is_some() || self.row.mode_by_chat;
            let start = modes.current(&values).filter(|_| !known);
            if self.row.cwd != cwd || self.row.fingerprint != fingerprint || start.is_some() {
                // Resumed in another folder or by another command: the next
                // turn compares with this one.
                self.row.cwd = cwd.to_string();
                self.row.fingerprint = fingerprint;
                self.row.start_mode = start.or(self.row.start_mode.take());
                self.save().await;
            }
        }
        self.folder_notice = left_out.filter(|_| self.row.left_out.as_deref() != Some(cwd));
        Ok((id, values, new.is_some()))
    }

    /// Names the folder of the person's attached files in `params` as one
    /// the agent may read without asking (`additionalDirectories`), when the
    /// agent takes that field and the folder can be used. It is the whole
    /// uploads root, every session's turn folders in it: the same person's
    /// files on the same machine, and a turn's folder doesn't exist yet when
    /// the session opens. A folder per session would narrow it.
    fn allow_uploads(&self, values: &AgentCache, params: &mut Value) {
        if !values.caps.additional_directories {
            return;
        }
        let cache = self.manager.options.uploads_cache.clone();
        let root = cache
            .or_else(uploads::this_cache_folder)
            .and_then(|cache| uploads::root(&cache));
        if let Some(root) = root {
            params["additionalDirectories"] = json!([root.display().to_string()]);
        }
    }

    /// Resumes, else loads, the ACP session `id`. `None` when the agent can
    /// do neither or either failed: a new session follows, and the
    /// transcript says so.
    async fn reopen(
        &mut self,
        process: &AgentProcess,
        inbound: &mut UnboundedReceiver<Inbound>,
        values: &mut AgentCache,
        id: String,
        cwd: &str,
    ) -> Result<Option<String>, Failure> {
        let method = match (values.caps.resume, values.caps.load_session) {
            (true, _) => Some("session/resume"),
            (false, true) => Some("session/load"),
            (false, false) => None,
        };
        if let Some(method) = method {
            let mut params = wire::reopen_params(process.rpc.wire(), &id, cwd, false);
            self.allow_uploads(values, &mut params);
            if self.row.note_in_system
                && values.caps.system_prompt
                && self.manager.iii_url().is_some()
            {
                params["systemPrompt"] = self.system_note().await;
            }
            match self
                .replay(process, inbound, values, method, &id, params)
                .await
            {
                Ok(result) => {
                    values.absorb_session(&result);
                    return Ok(Some(id));
                }
                // The agent exited: the session it may still remember is kept.
                Err(failure) if process.rpc.is_closed() => return Err(failure),
                Err(
                    failure @ (Failure::SignIn | Failure::KeepSession(_) | Failure::Agent { .. }),
                ) => {
                    return Err(failure);
                }
                Err(Failure::Other(error) | Failure::NoMethod(error)) => {
                    tracing::warn!(session_id = %self.req.session_id, %method, %error, "the agent could not reopen its session");
                }
            }
        }
        let name = &self.entry.name;
        self.no_resume(
            format!("{name} could not resume this conversation and does not remember the earlier messages."),
            format!("{name} could not resume this conversation, so a new agent session gets the earlier messages as text."),
        );
        Ok(None)
    }

    /// Sends `method` for the ACP session `id` and, until it answers, drops
    /// what the agent replays of the conversation and its sub-agents: the
    /// transcripts already hold it. A v2 notice is new, and is written.
    async fn replay(
        &mut self,
        process: &AgentProcess,
        inbound: &mut UnboundedReceiver<Inbound>,
        values: &mut AgentCache,
        method: &str,
        id: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        let limit = self.timings().resume;
        let request = process.rpc.request_fenced(method, params);
        let mut answer = pin!(timeout(limit, request));
        // What comes after the answer's fence is live: an agent reports its
        // sub-agents' states again once the session is back.
        let mut fenced = false;
        let answer = loop {
            tokio::select! {
                Some(message) = inbound.recv(), if !fenced => match message {
                    Inbound::Fence(_) => fenced = true,
                    message => if let Some(n) = replayed(&process.rpc, values, id, message) {
                        self.write_replayed(&n).await;
                    },
                },
                answer = &mut answer => break answer,
            }
        };
        // An answer queues its fence first, so this stops there.
        if !fenced && matches!(answer, Ok(Ok(_) | Err(RpcError::Remote { .. }))) {
            while let Ok(message) = inbound.try_recv() {
                match message {
                    Inbound::Fence(_) => break,
                    message => {
                        if let Some(n) = replayed(&process.rpc, values, id, message) {
                            self.write_replayed(&n).await;
                        }
                    }
                }
            }
        }
        if let Some(missing) = process.missing_session {
            match &answer {
                Ok(Ok(_)) => {}
                Ok(Err(RpcError::Remote { code, .. })) if *code == missing => {}
                Ok(Err(e)) if e.is_auth_required() => return Err(Failure::SignIn),
                Ok(Err(e)) => return Err(Failure::KeepSession(e.to_string())),
                Err(_) => {
                    return Err(Failure::KeepSession(
                        "The agent took too long to reopen this session. Try again.".into(),
                    ));
                }
            }
        }
        Ok(answer.map_err(|_| too_late(method, limit))??)
    }

    /// Holds the notice until the prompt knows whether the earlier messages
    /// go with it; `end` writes it for a turn that never prompts.
    fn no_resume(&mut self, plain: String, with_context: String) {
        self.held_notice = Some(NoResume {
            plain,
            with_context,
        });
    }

    async fn write_no_resume(&mut self, with_context: bool) {
        let Some(notice) = self.held_notice.take() else {
            return;
        };
        let message = if with_context {
            notice.with_context
        } else {
            notice.plain
        };
        let data = json!({"reason": "no_resume", "message": message, "tone": "warn"});
        let writes = self.mapper.notice("no_resume", data);
        self.writer.apply(writes).await;
    }

    async fn call(
        &self,
        process: &AgentProcess,
        method: &str,
        params: Value,
    ) -> Result<Value, Failure> {
        let limit = self.timings().rpc;
        let answer = timeout(limit, process.rpc.request(method, params)).await;
        Ok(answer.map_err(|_| too_late(method, limit))??)
    }

    /// Sets the model and effort the turn asks for, then the chat's
    /// options, each where it differs from the session's or the agent's
    /// habits ask for it. What a process this turn `started` said while it
    /// opened is not the agent's own change.
    async fn apply(&mut self, live: &mut Live, started: bool) -> Result<(), Failure> {
        self.read_queued(live, started).await;
        let fixed = live.gateway.as_ref().and_then(|g| g.fixed.as_ref());
        let model = match &self.profile_model {
            Some(_) if fixed.is_some_and(|f| f.by_mode) => None,
            Some(id) => Some(Self::profile_selection(live, id)?.acp_id),
            None => self.req.model.clone(),
        };
        let habits = Habits::of(&self.entry);
        if habits.modes.mode_is_other {
            // Before the model: switching the agent sets that agent's own.
            let agent = |live: &Live| live.values.mode().and_then(|mode| mode.current);
            let before = agent(live);
            self.apply_options(live, true).await?;
            if agent(live) != before
                && let Some(model) = live.values.model()
            {
                // Which one that is it says later, if at all.
                live.values.forget_option(&model.id);
            }
        }
        self.apply_provider(live).await?;
        let listed = option(&live.values, OptionKind::Model);
        let confirmed = habits.models_come_late
            && listed.is_none_or(|listed| {
                let offers = |model: &String| listed.values.iter().any(|(v, _)| v == model);
                // An older engine takes its models another way.
                live.values.is_config_option(&listed.id)
                    && model.as_ref().is_some_and(offers)
                    && listed.current != model
            });
        match model {
            Some(model) if confirmed => {
                if !self.set_confirmed_model(live, &model).await? {
                    // The prompt reads the stop itself.
                    return Ok(());
                }
            }
            model => self.apply_value(live, OptionKind::Model, model).await?,
        }
        // Now the session lists what its model has.
        let list = match self.req.model_options.as_deref() {
            Some(list) => {
                let picks = self.manager.picks_of(&self.entry.key, list, &live.values);
                Some(picks.await)
            }
            None => None,
        };
        let effort = match &list {
            Some(picks) => self.take_picks(live, picks).await?,
            None => self.own_effort(live).await,
        };
        let strict_profile = self.profile_model.is_some()
            && (habits.is_goose() || live.gateway.as_ref().is_some_and(|g| g.fixed.is_some()));
        self.apply_value(live, OptionKind::Effort, effort.clone())
            .await?;
        self.apply_options(live, false).await?;
        if strict_profile
            && let Some(level) = effort
            && live.values.effort().and_then(|e| e.current).as_ref() != Some(&level)
        {
            return Err(Failure::Other(format!(
                "{} did not confirm the gateway effort.",
                self.entry.name
            )));
        }
        if let Some(picks) = &list {
            let (name, key) = (&self.entry.name, &self.entry.key);
            let record = self.manager.chat_record(&self.req.session_id, key);
            let untaken = model_options::untaken(name, picks, &record, &live.values);
            self.option_notices.extend(untaken);
        }
        Ok(())
    }

    fn profile_selection(live: &Live, id: &str) -> Result<Selection, Failure> {
        live.gateway
            .as_ref()
            .and_then(|given| given.profile_providers.get(id))
            .cloned()
            .ok_or_else(|| Failure::Other("The agent was not given that gateway model.".into()))
    }

    /// Before the model: an agent that offers several providers can list
    /// other models with each, and go to the new one's default.
    async fn apply_provider(&mut self, live: &mut Live) -> Result<(), Failure> {
        let mut options = live.values.chat_options().into_iter();
        let Some(option) = options.find(|o| o.id == model_options::PROVIDER) else {
            return Ok(());
        };
        // A gateway pick already names its connection. No stored preference
        // of the person's ordinary profile can choose another one.
        let picked = if let Some(id) = &self.profile_model {
            Self::profile_selection(live, id)?
                .provider
                .map(|p| OptionValue::Text(p.into()))
        } else {
            let session_id = self.req.session_id.clone();
            self.manager.settle_options(&session_id).await;
            let record = self.manager.chat_record(&session_id, &self.entry.key);
            let list = self.req.model_options.as_deref();
            model_options::provider(list, &record, &self.options_before)
        };
        // One it doesn't have is told with the other options.
        let picked = picked.filter(|value| option.offers(value));
        let Some(value) = picked.filter(|value| option.current.as_ref() != Some(value)) else {
            return Ok(());
        };
        let OptionValue::Text(text) = &value else {
            return Ok(());
        };
        let Some(params) = config_params(live, &option.id, text) else {
            return Ok(());
        };
        let set = self.set(live, "session/set_config_option", params, Some(&option.id));
        if !set.await? {
            // A gateway connection needs confirmation from the agent itself.
            if self.profile_model.is_some() {
                return Err(Failure::Other(
                    "The agent did not confirm the gateway connection.".into(),
                ));
            }
            live.values.set_option(&option.id, &value);
        }
        Ok(())
    }

    /// Takes the turn's `model_options` into the chat's record; answers the
    /// effort to set.
    async fn take_picks(
        &mut self,
        live: &mut Live,
        picks: &Picks,
    ) -> Result<Option<String>, Failure> {
        let (entry, session_id) = (&self.entry, &self.req.session_id);
        let (before, asked) = (&self.options_before, self.req.model.as_deref());
        let (told, at_default) = (self.manager)
            .take_model_options(entry, session_id, picks, before, &live.values, asked)
            .await
            .map_err(Failure::Other)?;
        self.option_notices.extend(told);
        let waits = (self.manager).chat_record(session_id, &entry.key).waiting;
        if picks.contains_key(EFFORT) || !waits.is_empty() {
            self.lend_effort(live).await;
        }
        if at_default {
            let start = (self.manager).start_effort(&entry.key, &live.values, asked);
            return Ok(start.await);
        }
        let effort = (self.manager).picked_effort(entry, session_id, picks, &live.values, asked);
        Ok(effort.await)
    }

    /// A session resumed without its options has the effort of the agent's
    /// last list.
    async fn lend_effort(&self, live: &mut Live) {
        if !live.values.lists_options()
            && live.values.effort().is_none()
            && let Some(shared) = self.manager.cache(&self.entry.key).await
            && let Some(effort) = shared.effort()
        {
            live.values.take_option(&shared, &effort.id);
        }
    }

    /// The effort of a turn with no `model_options`: its own, else what the
    /// chat's last list picked, where the model has it. One that only another
    /// model has is this model's default.
    async fn own_effort(&mut self, live: &mut Live) -> Option<String> {
        let exact = self.req.reasoning_effort.as_deref().map(str::trim);
        let exact = exact.filter(|effort| !effort.is_empty());
        let Some(named) = exact.or(self.req.thinking_level.as_deref()) else {
            return self.kept_effort(live);
        };
        let named = named.to_string();
        if exact.is_some() {
            self.lend_effort(live).await;
        }
        let option = live.values.effort_option();
        let offers = |value: &str| {
            let value = OptionValue::Text(value.to_string());
            option.as_ref().is_some_and(|option| option.offers(&value))
        };
        let none = named == model_options::NO_EFFORT && !offers(&named);
        if none || offers(&named) {
            self.keep_effort(&named).await;
        }
        let gone = option.is_some() && !none && !offers(&named) && {
            let shared = self.manager.cache(&self.entry.key).await;
            shared.is_some_and(|shared| shared.knows_effort(&named))
        };
        if !none && !gone {
            return Some(named);
        }
        let (key, asked) = (&self.entry.key, self.req.model.as_deref());
        let start = self.manager.start_effort(key, &live.values, asked).await;
        if gone {
            let named = OptionValue::Text(named);
            let told = model_options::level_gone(&self.entry.name, &named, start.is_some());
            self.option_notices.push(told);
        }
        start
    }

    fn kept_effort(&self, live: &Live) -> Option<String> {
        let record = (self.manager).chat_record(&self.req.session_id, &self.entry.key);
        let sent = record.sent.and_then(|mut sent| sent.remove(EFFORT));
        let picked = record.named_since.map(OptionValue::Text).or(sent)?;
        let option = live.values.effort_option()?;
        match picked {
            OptionValue::Text(effort) if option.offers(&OptionValue::Text(effort.clone())) => {
                Some(effort)
            }
            _ => None,
        }
    }

    /// Notes `effort` beside the chat's last list, if it had one, so that a
    /// later turn which says nothing goes on with this one.
    async fn keep_effort(&self, effort: &str) {
        let (session_id, key) = (&self.req.session_id, &self.entry.key);
        let record = self.manager.chat_record(session_id, key);
        if record.sent.is_none() || record.named_since.as_deref() == Some(effort) {
            return;
        }
        let note = |record: &mut ChatRecord| record.named_since = Some(effort.to_string());
        if let Err(error) = self.manager.write_options(key, session_id, note).await {
            tracing::warn!(session = %session_id, %error, "a turn's effort was not kept");
        }
    }

    /// Sets the session's model or effort where `value` differs from it, or
    /// where the agent's habits ask for a write: then what it is without one.
    async fn apply_value(
        &mut self,
        live: &mut Live,
        kind: OptionKind,
        value: Option<String>,
    ) -> Result<(), Failure> {
        let Some(option) = option(&live.values, kind) else {
            return Ok(());
        };
        let due = Habits::of(&self.entry).writes(kind) && !live.written.contains(&option.id);
        let offered = |value: &String| option.values.iter().any(|(v, _)| v == value);
        let current = option.current.clone().filter(|now| due && offered(now));
        let Some(value) = value.or(current) else {
            return Ok(());
        };
        if !option.values.iter().any(|(v, _)| *v == value) {
            let offers: Vec<&str> = option.values.iter().map(|(v, _)| v.as_str()).collect();
            return Err(Failure::Other(format!(
                "{} has no {} \"{value}\". It offers: {}.",
                self.entry.name,
                label(kind),
                offers.join(", ")
            )));
        }
        if option.current.as_deref() == Some(value.as_str()) && !due {
            return Ok(());
        }
        let (method, params) = match config_params(live, &option.id, &value) {
            Some(params) => ("session/set_config_option", params),
            // v2 has no set_mode or set_model: only config options are set.
            None if live.process.rpc.wire() == Wire::V2 => return Ok(()),
            None => (
                "session/set_model",
                json!({"sessionId": live.acp_session_id, "modelId": value}),
            ),
        };
        match self.set(live, method, params, None).await {
            // It has no options at all: the effort is of an earlier list.
            Err(Failure::NoMethod(_))
                if kind == OptionKind::Effort && live.values.lent.contains(&option.id) =>
            {
                live.values.give_back(&option.id);
                let told = format!(
                    "{} takes no effort as it runs now, so it goes by its own.",
                    self.entry.name
                );
                self.option_notices.push(told);
                return Ok(());
            }
            listed => {
                if !listed? {
                    if self.profile_model.is_some() && Habits::of(&self.entry).is_goose() {
                        return Err(Failure::Other(
                            "Goose did not confirm the gateway model or effort.".into(),
                        ));
                    }
                    if self.profile_model.is_some()
                        && Profile::of(&self.entry)
                            .is_some_and(|p| matches!(p.access, Access::Full | Access::Confirm(_)))
                    {
                        return Err(Failure::Other(
                            "The agent did not confirm the gateway model or effort.".into(),
                        ));
                    }
                    live.values.set_current(kind, &value);
                }
            }
        }
        live.written.insert(option.id);
        Ok(())
    }

    /// Refuses the message where the agent, which keeps its own mode, would ask
    /// less in `mode` than a chat on `chat` shows.
    fn asks_enough(&self, chat: Option<ChatMode>, mode: Option<&str>) -> Result<(), Failure> {
        let habits = Habits::of(&self.entry);
        if chat.is_none_or(|chat| habits.asks_enough(chat, mode)) {
            return Ok(());
        }
        Err(Failure::Other(format!(
            "{} would work in its mode “{}”, which asks you less than this chat's permission mode, so it didn't get the message. {}",
            self.entry.name,
            mode.unwrap_or("unknown"),
            self.starts_right_next()
        )))
    }

    /// What helps where such an agent asked too little: its next process starts
    /// in a mode that asks enough, unless iii gave this one that already, or
    /// the entry sets the variable.
    fn starts_right_next(&self) -> &'static str {
        let free = Habits::of(&self.entry).mode_variable(&self.entry).is_some();
        match free && self.begun.is_none() {
            true => "Send it again.",
            false => "Pick a mode for it in the composer that asks as much, or change the chat's.",
        }
    }

    /// The chat's values, else the entry's `mode` for the mode, else for a
    /// reset one what a new session starts with. The mode is what the chat's
    /// permission mode makes it, unless a person picked one or the entry has
    /// its own. A picked or reset option the
    /// session does not list is taken from the agent's shared list; a permission one a
    /// person picked that the agent no longer offers, or does not take,
    /// fails the turn, any other is skipped. With `mode_only` the agent's
    /// `mode` alone is set, and the rest waits for the next call.
    async fn apply_options(&mut self, live: &mut Live, mode_only: bool) -> Result<(), Failure> {
        let (session_id, key) = (self.req.session_id.clone(), self.entry.key.clone());
        // Here, not when the turn is taken: the harness waits only so long for that.
        self.manager.settle_options(&session_id).await;
        let mut record = self.manager.chat_record(&session_id, &key);
        let shared = self.manager.cache(&key).await;
        let shared = shared.unwrap_or_else(|| AgentCache::new(""));
        let mode = live.values.mode_id().or_else(|| shared.mode_id());
        // With limits, a mode that holds them is set as one the person
        // picked: the turn fails where the agent doesn't take it.
        let mut change = " Pick a mode in the composer.";
        if self.held() {
            let Some(id) = &mode else {
                return Err(Failure::Other(format!(
                    "{} offers no mode in which it asks before it runs a command, which this conversation's limits need.",
                    self.entry.name
                )));
            };
            let asks = |value: &OptionValue| matches!(value, OptionValue::Text(mode) if self.asks_in().contains(&mode.as_str()));
            // The loosest of them counts only as the person's own pick: the last
            // turn can have left it, in a chat that was on another mode then.
            let loosest = OptionValue::Text(self.asks_in()[0].to_string());
            let stays = |value: &OptionValue| {
                asks(value) && (*value != loosest || record.picks.contains(id))
            };
            if !record.values.get(id).is_some_and(stays) {
                // On Manual the strictest of them, as in a chat without limits.
                let chat = self.manager.deciding_mode(&session_id).await;
                let manual = self.row.asks_edits && chat == Some(ChatMode::Manual);
                let options = live.values.chat_options();
                let option = options.iter().find(|o| &o.id == id);
                let modes = Modes::of(&self.entry, [&live.values, &shared]);
                let first = option
                    .and_then(|o| modes.given(ChatMode::Manual, o, None))
                    .filter(|mode| manual && asks(mode))
                    .unwrap_or(loosest);
                record.values.insert(id.clone(), first);
            }
            record.picks.insert(id.clone());
            change = " This conversation's limits need that mode.";
        }
        // The option the chat's permission mode sets: the agent's mode, but
        // for an agent that keeps what it asks in another.
        let habits = Habits::of(&self.entry);
        let modes = Modes::of(&self.entry, [&live.values, &shared]);
        let asking = model_options::mode_ids(modes, &live.values, &shared, &record);
        let model = (live.values).turn_model(self.req.model.as_deref(), &shared);
        let ruled = modes.id(&live.values).or_else(|| modes.id(&shared));
        let theirs = (ruled != mode || self.entry.mode.is_none())
            && !(ruled.as_ref()).is_some_and(|id| record.picks.contains(id));
        let listed = [live.values.chat_options(), shared.chat_options()];
        let listed: Vec<AgentOption> = (listed.into_iter().flatten())
            .filter(|o| Some(&o.id) == ruled.as_ref())
            .collect();
        // Of a session from before this was kept, what a new one starts in.
        let start = self.row.start_mode.as_deref();
        let start = start.and_then(|start| modes.value(listed.first(), start));
        let start = start.or_else(|| modes.value(listed.first(), &modes.current(&shared)?));
        // Read only for an agent whose mode it can set. The shared list can be
        // of the version before, which fx still took a mode in.
        let first = match habits.keeps_its_mode() {
            true => 1,
            false => listed.len(),
        };
        let follows = listed.into_iter().take(first).find(|o| modes.fit(o));
        let follows = follows.filter(|_| theirs && !mode_only);
        let keeps = follows.is_none() && theirs && !mode_only && habits.keeps_its_mode();
        let chat = match follows.is_some() || keeps {
            true => self.manager.deciding_mode(&session_id).await,
            false => None,
        };
        let setting = self.manager.auto_allow();
        let chat = options::session_mode(chat, setting, Some(&self.row));
        if !self.row.asks_edits && matches!(chat, Some(ChatMode::Auto | ChatMode::Full)) {
            self.row.asks_edits = true;
            self.save().await;
        }
        // The chat's mode, where the agent keeps its own and only has to fit.
        let fits = chat.filter(|_| keeps);
        let goose_asks = habits.is_goose() && self.begun.is_some_and(|b| b.by_chat);
        if goose_asks {
            // A change in Goose's terminal need not reach a running client.
            live.written.remove("mode");
        }
        if goose_asks && (follows.is_none() || !live.values.is_config_option("mode")) {
            return Err(self.asks_nobody("it did not offer its approve mode over ACP"));
        }
        self.mode_rule = follows.map(|option| ModeRule {
            modes,
            option,
            start: start.clone(),
            chat,
        });
        // A Mode picked while the agent's thinking levels were offered as one was never a mode.
        let levels = live.values.modes_were_thinking_levels || shared.modes_were_thinking_levels;
        let never_a_mode = |values: &AgentCache, id: &str| {
            levels && id == "mode" && values.reported(id).is_none() && shared.reported(id).is_none()
        };
        let mut ids: Vec<String> = Vec::new();
        let listed = [live.values.chat_options(), shared.chat_options()];
        let listed = listed.into_iter().flatten().map(|o| o.id);
        for id in listed.chain(record.values.keys().cloned()) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        if self.profile_model.is_some() {
            ids.retain(|id| id != model_options::PROVIDER);
        }
        if let Some(ask) = self.asking_now() {
            if let Some(id) = &mode {
                let picked = record.values.get(id).filter(|_| record.picks.contains(id));
                let chosen = match picked {
                    Some(OptionValue::Text(value)) => Some(value.as_str()),
                    _ => self.entry.mode.as_deref(),
                };
                self.stricter = ask
                    .stricter
                    .iter()
                    .copied()
                    .find(|&mode| chosen == Some(mode));
                if self.stricter.is_none() && chosen.is_some_and(|choice| choice != ask.mode) {
                    return Err(Failure::Other(format!(
                        "{} needs its “{}” mode in a chat on Manual or Auto. Reset the mode or pick “{}”.",
                        self.entry.name, ask.mode, ask.mode
                    )));
                }
            }
            // The mode goes last, with a fresh confirmation even on a reused session.
            ids.retain(|id| Some(id) != mode.as_ref() && ask.disable != Some(id.as_str()));
        }
        ids.retain(|id| !mode_only || Some(id) == mode.as_ref());
        // The mode last: an option set after it could make the agent leave it.
        ids.sort_by_key(|id| (Some(id) == ruled.as_ref(), Some(id) == mode.as_ref()));
        let name = self.entry.name.clone();
        // Modes that are no option of a chat (fewer than two, legacy ones on
        // v2) must still have the settings' mode.
        let options = live.values.chat_options();
        if let (Some(value), Some(option)) = (&self.entry.mode, live.values.mode())
            && !option.values.iter().any(|(v, _)| v == value)
            && !options.iter().any(|o| Some(&o.id) == mode.as_ref())
            && !(mode.as_ref()).is_some_and(|id| record.values.contains_key(id))
        {
            let offers: Vec<&str> = option.values.iter().map(|(v, _)| v.as_str()).collect();
            return Err(Failure::Other(format!(
                "{name} has no mode \"{value}\". It offers: {}.",
                offers.join(", ")
            )));
        }
        let label = |option: &AgentOption| match Some(&option.id) == mode.as_ref() {
            true => "mode".to_string(),
            false => option.name.clone(),
        };
        // The config options alone confirm a picked option that was theirs
        // at any point of this: the legacy modes do not speak for one that a
        // later list leaves out.
        let mut config: BTreeSet<String> = BTreeSet::new();
        let mut note = |values: &AgentCache| {
            let theirs = record.picks.iter().filter(|id| values.is_config_option(id));
            config.extend(theirs.cloned());
        };
        note(&live.values);
        'options: for id in ids {
            let is_ruled = Some(&id) == ruled.as_ref();
            let known = [live.values.chat_options(), shared.chat_options()];
            let known = known.into_iter().flatten().find(|o| o.id == id);
            // It would save what it is given for each new session, so only what
            // the person asks for reaches it, no value it once reported itself.
            let kept = is_ruled && keeps;
            if kept {
                continue;
            }
            let by_chat = if goose_asks {
                Some(ChatMode::Manual)
            } else {
                chat
            };
            let by_chat = by_chat
                .filter(|_| is_ruled && theirs)
                .and_then(|chat| modes.given(chat, known.as_ref()?, start.as_ref()));
            let picked = record.values.get(&id).cloned();
            // The chat's permission mode set another before and no longer does.
            let left = is_ruled && theirs && by_chat.is_none() && self.row.mode_by_chat;
            let back = start.clone().filter(|_| left);
            let by_entry = (Some(&id) == mode.as_ref()).then(|| self.entry.mode.clone());
            let by_entry = by_entry.flatten().map(OptionValue::Text);
            // As the view shows it, so a reset reaches the agent: the mode this
            // session of Codex's started in, else what a new one starts with.
            let own = start.clone().filter(|start| {
                is_ruled
                    && theirs
                    && (known.as_ref()).is_some_and(|o| modes.fit(o) && o.offers(start))
            });
            let new = shared.reset_value(&model, &id, asking.contains(&id));
            // Another chat's session can have brought a shared list without it.
            let started = start.clone().filter(|_| is_ruled && theirs);
            let reset = own.or(new).or(started);
            let reset = reset.filter(|_| record.waiting.contains(&id));
            let listed = live.values.chat_options().into_iter().find(|o| o.id == id);
            // Written once per opened session: with nothing else to set, the
            // mode the session is in.
            let due = is_ruled
                && habits.writes(OptionKind::Mode)
                && known.as_ref().is_some_and(|o| modes.fit(o))
                && !live.written.contains(&id);
            let now = listed.as_ref().and_then(|o| o.current.clone());
            let now = now.or_else(|| start.clone()).filter(|_| due);
            let value = (by_chat.clone())
                .or(back.clone())
                .or(picked.clone())
                .or(by_entry.clone())
                .or(reset)
                .or(now);
            let Some(mut value) = value else {
                continue;
            };
            let person = record.picks.contains(&id);
            // The entry's own mode is changed in the settings, not the composer.
            let mut again = if picked.is_some() || by_chat.is_some() {
                change
            } else {
                ""
            };
            let unlisted = listed.is_none();
            let option = match listed {
                Some(option) => option,
                // The settings' mode alone is set only where the session lists it.
                None if picked.is_none()
                    && by_chat.is_none()
                    && back.is_none()
                    && !due
                    && !record.waiting.contains(&id) =>
                {
                    continue;
                }
                None => match shared.chat_options().into_iter().find(|o| o.id == id) {
                    Some(option) => {
                        live.values.take_option(&shared, &id);
                        note(&live.values);
                        AgentOption {
                            current: None,
                            ..option
                        }
                    }
                    None if person && !never_a_mode(&live.values, &id) => {
                        let value = json!(value);
                        return Err(Failure::Other(format!(
                            "{name} has no {id} {value}.{again}"
                        )));
                    }
                    None => continue,
                },
            };
            // Nobody picked this value: only a pick or the settings may fail the turn.
            if option.permission && !person && !option.offers(&value) {
                match by_entry {
                    Some(entry_mode) => (value, again) = (entry_mode, ""),
                    None => continue,
                }
            }
            if !option.offers(&value) {
                if !option.permission {
                    continue;
                }
                let label = label(&option);
                let offers = option.offered().join(", ");
                let value = json!(value);
                return Err(Failure::Other(format!(
                    "{name} has no {label} {value}. It offers: {offers}.{again}"
                )));
            }
            if by_chat.is_some() && !self.row.mode_by_chat {
                // Kept before the session's mode is set.
                self.row.mode_by_chat = true;
                self.row.asks_edits = true;
                self.save().await;
            }
            // Set in a session, it would be saved for the person's terminal too.
            if is_ruled
                && option.current.as_ref() != Some(&value)
                && habits.start_variable().is_some()
                && !takes_it_in_a_session(habits, &live.values)
            {
                let known = matches!(&value, OptionValue::Text(mode) if habits.mode_at_start(mode).is_some());
                let value = json!(value);
                return Err(Failure::Other(match known {
                    true => format!(
                        "{name} isn't in the mode {value}, which was picked while it started, so it didn't get the message. Send it again."
                    ),
                    false => format!(
                        "iii can't give {name} the mode {value} for this chat alone, so it didn't get the message. Pick another one in the composer."
                    ),
                }));
            }
            if option.current.as_ref() != Some(&value) || due {
                let text = match &value {
                    OptionValue::Bool(on) => on.to_string(),
                    OptionValue::Text(text) => text.clone(),
                };
                let (method, params) = match config_params(live, &id, &text) {
                    Some(params) => ("session/set_config_option", params),
                    None if live.process.rpc.wire() == Wire::V2 => continue,
                    None => (
                        "session/set_mode",
                        json!({"sessionId": live.acp_session_id, "modeId": text}),
                    ),
                };
                // An answer with no list (v1 `set_mode`) is taken at its
                // word, unless the agent reports another value than the one
                // picked. That may be older than the set, so it is set again.
                for _ in 0..2 {
                    let set = self.set(live, method, params.clone(), Some(&id)).await;
                    // It has no options at all, such as Kiro's older engine:
                    // this one is of an earlier list. A permission somebody
                    // picked, or the agent's own mode, still fails the turn.
                    let no_options = matches!(set, Err(Failure::NoMethod(_)));
                    let by_chat_alone = is_ruled && !person && Some(&id) != mode.as_ref();
                    if no_options && unlisted && (!option.permission || by_chat_alone) {
                        live.values.give_back(&id);
                        if is_ruled {
                            self.mode_rule = None;
                        }
                        continue 'options;
                    }
                    let listed = set?;
                    if habits.is_goose()
                        && is_ruled
                        && (by_chat.is_some() || goose_asks)
                        && (!listed
                            || live.values.listed(&id).and_then(|(_, now)| now).as_ref()
                                != Some(&value))
                    {
                        return Err(self.asks_nobody("it did not confirm its mode over ACP"));
                    }
                    note(&live.values);
                    if listed {
                        break;
                    }
                    match live.values.reported(&id) {
                        Some((_, Some(now)))
                            if (person || by_chat.is_some() || due) && now != value => {}
                        _ => {
                            live.values.set_option(&id, &value);
                            break;
                        }
                    }
                }
            }
            // Else the agent would go on in a mode that asks nobody.
            if (by_chat.is_some() || due)
                && let Some((_, Some(now))) = live.values.reported(&id)
                && now != value
            {
                let (label, value, now) = (label(&option), json!(value), json!(now));
                return Err(Failure::Other(format!(
                    "{name} did not take the {label} {value}: it reports {now}. Pick a mode in the composer."
                )));
            }
            // Only one the agent took: else the next turn writes it again.
            if due {
                live.written.insert(id.clone());
            }
            if back.is_some() {
                // Else a value nobody picked would win from the next turn on.
                if picked.is_some() {
                    self.manager.forget_unpicked(&session_id, &key, &id).await;
                }
                self.row.mode_by_chat = false;
                self.save().await;
            }
        }
        if mode_only {
            return Ok(());
        }
        if let Some(ask) = self.asking_now() {
            self.confirm_mode(live, ask).await?;
        }
        // Last: setting another option can have moved it too.
        let own = modes.current(&live.values);
        if let Err(failure) = self.asks_enough(fits, own.as_deref()) {
            if self.begun.is_none() {
                // What it starts in by itself is another than the list says.
                let values = &live.values;
                self.learn(true, |c| c.renew_mode(values)).await;
            }
            return Err(failure);
        }
        self.own_mode = keeps.then_some(own);
        // Also when the answer to a set left a picked option with one value, or none.
        for id in record
            .picks
            .iter()
            .filter(|id| !never_a_mode(&live.values, id))
        {
            let Some(wanted) = record.values.get(id) else {
                continue;
            };
            let reported = match config.contains(id) {
                true => live.values.listed(id),
                false => live.values.reported(id),
            };
            let what = match reported {
                Some((_, now)) if now.as_ref().is_none_or(|now| now == wanted) => continue,
                Some((option, now)) => {
                    let label = if Some(id) == mode.as_ref() {
                        "mode"
                    } else {
                        &option
                    };
                    let (wanted, now) = (json!(wanted), json!(now));
                    format!("did not take the {label} {wanted}: it reports {now}")
                }
                None => format!("has no {id} {}", json!(wanted)),
            };
            return Err(Failure::Other(format!("{name} {what}.{change}")));
        }
        // A reset mode nobody lists now could not be set: it waits on.
        let mut applied = record.clone();
        let reset = applied.waiting.contains("mode") && !applied.values.contains_key("mode");
        if reset && mode.is_none() && !never_a_mode(&live.values, "mode") {
            applied.waiting.remove("mode");
        }
        self.manager
            .options_applied(&session_id, &key, &applied)
            .await;
        Ok(())
    }

    /// Sets the model of an agent that says only later which one it is in, and
    /// waits until it lists this one as the current one. One it had listed
    /// before is taken at its word when nothing comes. False when the turn was
    /// stopped meanwhile.
    async fn set_confirmed_model(&self, live: &mut Live, model: &str) -> Result<bool, Failure> {
        let limit = self.timings().rpc;
        let method = "session/set_config_option";
        let known = live.values.model();
        let id = known.as_ref().map_or("model", |known| known.id.as_str());
        // What it reported before says nothing about this one.
        live.values.forget_option(id);
        let (rpc, session) = (&live.process.rpc, &live.acp_session_id);
        let params = wire::set_config_option(rpc.wire(), session, id, Some("select"), model);
        let (fence, answer) = rpc.send_fenced(method, params);
        let answer = timeout(limit, answer).await;
        let answer = match answer.map_err(|_| too_late(method, limit))? {
            // Kiro's older engine, in a session that didn't list its models.
            Err(error) if known.is_none() && error.is_unknown_method() => {
                let method = "session/set_model";
                let params = json!({"sessionId": session, "modelId": model});
                let answer = timeout(limit, rpc.request(method, params)).await;
                answer.map_err(|_| too_late(method, limit))??;
                return Ok(true);
            }
            answer => answer?,
        };
        self.read_until(live, true, Some(fence)).await;
        live.values.absorb_set_answer(&answer, true);
        let mut limit = pin!(sleep(self.timings().model_listed));
        loop {
            let now = live.values.model().and_then(|listed| listed.current);
            if now.as_deref() == Some(model) {
                return Ok(true);
            }
            let message = tokio::select! {
                biased;
                () = self.events.stopped() => return Ok(false),
                message = live.inbound.recv() => message,
                () = &mut limit => None,
            };
            let Some(message) = message else {
                if now.is_none() && known.is_some() {
                    live.values.set_current(OptionKind::Model, model);
                    return Ok(true);
                }
                let name = &self.entry.name;
                return Err(Failure::Other(match now {
                    Some(now) => {
                        format!("{name} did not take the model \"{model}\": it reports \"{now}\".")
                    }
                    None => format!("{name} has no model \"{model}\": it listed none."),
                }));
            };
            between::handle(&self.manager, &self.entry.key, live, message, false).await;
        }
    }

    /// Sends one option change. True when the answer listed the options,
    /// which then replace the session's: a new model can bring other effort
    /// levels, so what comes next is checked against them. What the agent said
    /// before its answer is older than that list, what it said after is newer.
    /// With `chat_option`, its id, only what it said since the last read is its value after.
    async fn set(
        &mut self,
        live: &mut Live,
        method: &str,
        params: Value,
        chat_option: Option<&str>,
    ) -> Result<bool, Failure> {
        let limit = self.timings().rpc;
        let (fence, answer) = live.process.rpc.send_fenced(method, params);
        let answer = timeout(limit, answer).await;
        let answer = answer.map_err(|_| too_late(method, limit))??;
        if let Some(id) = chat_option {
            live.values.forget_option(id);
        }
        self.read_until(live, true, Some(fence)).await;
        let keep_model = Habits::of(&self.entry).models_come_late;
        let listed = live.values.absorb_set_answer(&answer, keep_model);
        if listed {
            self.learn(false, |c| {
                c.keeping_currents(|c| {
                    c.absorb_set_answer(&answer, keep_model);
                });
            })
            .await;
        }
        self.read_queued(live, true).await;
        Ok(listed)
    }

    /// What the agent sent so far, read as between turns: it is older than
    /// what the turn sets next. Only what is queued now: a busy child must
    /// not hold off the turn. An option change that is the effect of the
    /// turn's `own` doing updates the session's list, never the chat's record.
    async fn read_queued(&self, live: &mut Live, own: bool) {
        self.read_until(live, own, None).await;
    }

    /// `read_queued`, no further than the answer with this `fence`.
    async fn read_until(&self, live: &mut Live, own: bool, fence: Option<u64>) {
        for _ in 0..live.inbound.len() {
            let Ok(message) = live.inbound.try_recv() else {
                break;
            };
            if matches!(message, Inbound::Fence(id) if Some(id) == fence) {
                break;
            }
            between::handle(&self.manager, &self.entry.key, live, message, !own).await;
        }
    }

    /// A stopped turn sends `session/cancel` once, and stops the process
    /// when the prompt has not answered within the cancel grace. It ends
    /// aborted whatever the prompt answers. An agent that exits, or sends
    /// nothing for the turn-idle timeout, fails the turn, and so does the
    /// removal of its entry.
    async fn prompt(
        &mut self,
        slot: &mut Option<Live>,
        events: &mut UnboundedReceiver<TurnEvent>,
    ) -> Result<StopReason, Failure> {
        let turn_idle = self.turn_idle().await;
        let grace = self.timings().stop_grace;
        // Images do not change the first text block.
        let slash = starts_with_slash(&prompt_blocks(&self.req.message, false));
        // A slash command would read the earlier messages as its argument:
        // they wait for the next message. Asked before the drain below, so
        // what the agent says meanwhile is between-turns output.
        // They end before the turn that opened the agent session, which has
        // what came after.
        let before = self
            .row
            .context_before
            .as_ref()
            .unwrap_or(&self.req.user_entry_id);
        let (handoff, raced) = if !self.row.context_owed || slash {
            (None, None)
        } else if before.is_empty() {
            tracing::debug!(session_id = %self.req.session_id, turn_id = %self.req.turn_id, "no user entry to render the earlier messages before");
            (None, None)
        } else {
            let host = self.manager.host().clone();
            let limit = self.timings().render_timeout;
            let (session_id, entry_id) = (&self.req.session_id, before);
            tokio::select! {
                handoff = handoff::render(host.as_ref(), session_id, entry_id, limit) => (Some(handoff), None),
                Some(event) = next_stop(events) => (None, Some(event)),
            }
        };
        let live = slot.as_mut().expect("the turn's process is up");
        // Read before the prompt goes out, so the between-turn side's; what
        // comes after it is this turn's.
        self.read_queued(live, false).await;
        live.between.close().await;
        self.mapper.take_compactions(live.between.mapper());
        // A turn stopped before its prompt never prompts.
        let pending =
            raced.or_else(|| std::iter::from_fn(|| events.try_recv().ok()).find(TurnEvent::stops));
        if let Some(event) = pending {
            return self.stopped_before_prompt(slot, event).await;
        }
        let nothing = matches!(handoff, Some(Handoff::Nothing));
        let (earlier, failed): (Option<Rendered>, Option<String>) = match handoff {
            Some(Handoff::Context(r)) => (Some(r), None),
            Some(Handoff::Nothing) | None => (None, None),
            Some(Handoff::Failed(error)) => (None, Some(error)),
        };
        self.write_no_resume(earlier.is_some()).await;
        self.write_fallback().await;
        self.write_options_notice().await;
        self.write_folder().await;
        self.write_asks().await;
        // Paid once the agent has read the message, also when there was nothing.
        let sent_context = earlier.is_some() || nothing;
        if let Some(error) = failed {
            tracing::warn!(session_id = %self.req.session_id, turn_id = %self.req.turn_id, %error, "could not render the earlier messages; they stay owed");
            let message = format!(
                "{} did not get the earlier messages of this conversation this time: they will be sent with the next message.",
                self.entry.name
            );
            let data = json!({"reason": "context_deferred", "message": message, "tone": "warn"});
            let writes = self.mapper.notice("context", data);
            self.writer.apply(writes).await;
        }
        let images = slot.as_ref().is_some_and(|live| {
            live.values.caps.prompt_image
                && self.profile_model.as_ref().is_none_or(|id| {
                    Self::profile_selection(live, id).is_ok_and(|model| model.sees)
                })
        });
        let builder = Prompt {
            host: self.manager.host().as_ref(),
            session_id: &self.req.session_id,
            folder: Folder::new(self.manager.options.uploads_cache.clone()),
            images,
        };
        // The message's files are fetched one by one: a stop meanwhile ends
        // the turn before the prompt, as it does before the earlier
        // messages.
        let built = tokio::select! {
            biased;
            Some(event) = next_stop(events) => Err(event),
            prompt = builder.build(&self.req.message) => Ok(prompt),
        };
        let mut prompt = match built {
            Ok(prompt) => prompt,
            Err(event) => return self.stopped_before_prompt(slot, event).await,
        };
        // All of the above takes a while, and the chat's mode can have changed
        // in it. Nothing waits between this and the prompt.
        let checked = tokio::select! {
            biased;
            Some(event) = next_stop(events) => Err(event),
            little = async {self.needs_full().await || self.asks_too_little().await} => Ok(little),
        };
        match checked {
            Ok(false) => {}
            Ok(true) if self.fx_gateway() => {
                return Err(Failure::Other(crate::gateway::fx::MANUAL.into()));
            }
            Ok(true) => {
                // Its next process gets a mode for the chat as it is then.
                let habits = Habits::of(&self.entry);
                let next =
                    match self.own_mode.is_none() || habits.mode_variable(&self.entry).is_some() {
                        true => "Send it again.",
                        false => self.starts_right_next(),
                    };
                return Err(Failure::Other(format!(
                    "{} didn't get the message: this chat's permission mode changed to one that asks more, or couldn't be read. {next}",
                    self.entry.name
                )));
            }
            Err(event) => return self.stopped_before_prompt(slot, event).await,
        }
        if Habits::of(&self.entry).is_goose()
            && self.begun.is_some_and(|b| b.by_chat)
            && !slot.as_ref().is_some_and(|live| {
                live.written.contains("mode")
                    && live.values.listed("mode").and_then(|(_, now)| now)
                        == Some(OptionValue::Text("approve".into()))
            })
        {
            return Err(self.asks_nobody("it did not confirm approve before the message"));
        }
        if let Some(ask) = self.asking_now() {
            let live = slot.as_mut().expect("the turn's process is up");
            self.read_queued(live, false).await;
            self.check_mode(live, ask)?;
        }
        prompt.extend(said_block(self.req.said.as_deref()));
        let live = slot.as_mut().expect("the turn's process is up");
        if let Some(r) = &earlier {
            prompt.insert(0, json!({"type": "text", "text": r.text}));
        }
        // The agent reads a first text block that starts with `/` as a slash
        // command; a note in front would make it plain text.
        let said = self.req.instructions.as_deref();
        let note = match &earlier {
            // The system prompt's note does not name what was left out.
            Some(r) if live.iii_note && (!live.note_in_system || r.omitted.is_some()) => {
                let omitted = r.omitted.as_ref();
                Some(iii_cli_note_before_context(turn_idle, omitted, said))
            }
            _ if live.note_owed && !slash => Some(iii_cli_note(turn_idle, said)),
            _ => None,
        };
        if let Some(note) = note {
            prompt.insert(0, json!({"type": "text", "text": note}));
            live.note_owed = false;
        }
        let params = json!({"sessionId": live.acp_session_id, "prompt": prompt});
        self.said_before_prompt = self.mapper.said();
        let rpc = live.process.rpc.clone();
        // On v2 the answer only says the message was taken in: an idle state
        // ends the turn, and each answer is read at its fence, in order with
        // the states around it.
        let v2 = rpc.wire() == Wire::V2;
        let mut tracker = TurnTracker::new(&live.acp_session_id);
        let mut prompts: Vec<Prompted> = Vec::new();
        let mut answer: Pin<Box<dyn Future<Output = Result<Value, RpcError>> + Send + '_>> =
            match v2 {
                false => Box::pin(rpc.request("session/prompt", params)),
                true => {
                    let (id, answer) = rpc.send_fenced("session/prompt", params);
                    let answer = Box::pin(answer);
                    prompts.push(Prompted {
                        id,
                        own: true,
                        answer,
                    });
                    tracker.sent();
                    Box::pin(std::future::pending())
                }
            };
        let batch = self.timings().stream_batch;
        let mut kill_at: Option<Instant> = None;
        // A stop's `session/cancel` for an agent that would drop it now: sent
        // once the agent began, at this time at the latest.
        let mut cancel_at: Option<Instant> = None;
        let mut begun = !Habits::of(&self.entry).drops_early_cancel;
        let acp_session_id = live.acp_session_id.clone();
        let cancel = || {
            let _ = rpc.notify("session/cancel", json!({"sessionId": acp_session_id}));
        };
        let mut last_inbound = Instant::now();
        let silent_for = turn_idle + sleep_of(&live.values);
        // The messages after an update being prepared wait for it, so the
        // transcript keeps their order.
        let mut preparing: Option<Preparing> = None;
        // Steers the agent answered with an error, each told by a notice.
        let mut lost = 0;
        // The own prompt's error answer, kept for a turn that ends at its idle.
        let mut failed = None;
        let ended = loop {
            // Each pass, so other traffic cannot starve it: output a quiet
            // command still owes its card comes as the next inbound.
            if v2 {
                rpc.flush();
            }
            // Never polled while `kill_at` is unset.
            let kill = sleep_until(kill_at.unwrap_or_else(Instant::now));
            let release = sleep_until(cancel_at.unwrap_or_else(Instant::now));
            let quiet = sleep_until(last_inbound + silent_for);
            tokio::select! {
                Some(reason) = async {live.gateway.as_ref()?.wait_for_limit().await},
                    if live.gateway.is_some() && kill_at.is_none() => break Ended::Gateway(reason),
                Some(message) = live.inbound.recv(), if preparing.is_none() => {
                    last_inbound = Instant::now();
                    begun = begun || habits::begun(&message, &acp_session_id);
                    if begun && cancel_at.take().is_some() {
                        cancel();
                    }
                    let end = match message {
                        Inbound::Fence(id) => {
                            // Another request's fence (an earlier turn's prompt, a
                            // reopen given up on) is not this turn's.
                            let at = prompts.iter().position(|p| p.id == id);
                            match at {
                                Some(i) => {
                                    let Prompted { own, answer, .. } = prompts.remove(i);
                                    // Handed over right after the fence, or dropped as the reader ends.
                                    let answer = answer.await;
                                    let ok = answer.is_ok();
                                    if !own && !ok {
                                        lost += 1;
                                        self.steer_lost(lost).await;
                                    }
                                    if own && !ok {
                                        failed = Some(answer);
                                    }
                                    tracker.answered(own, ok).map(|end| v2_end(end, failed.take()))
                                }
                                None => None,
                            }
                        }
                        Inbound::State { session_id, state } => {
                            tracker.state(&session_id, &state).map(|end| v2_end(end, failed.take()))
                        }
                        message => {
                            // A steer's echo: what the agent says next goes after the person's message.
                            if v2 && is_echo(&message, &live.acp_session_id) {
                                let writes = self.mapper.close_open();
                                self.write(writes).await;
                            }
                            if let Some(update) = self.dispatch(live, message).await {
                                // From the stop on, no picture is parked.
                                match kill_at {
                                    Some(_) => self.write_unprepared(&update).await,
                                    None => preparing = Some(self.preparing(update)),
                                }
                            }
                            None
                        }
                    };
                    if let Some(end) = end {
                        break Ended::Idle(end);
                    }
                    self.writer.tick().await;
                    live.tick().await;
                }
                update = async {
                    preparing.as_mut().expect("polled only while set").prepared.as_mut().await
                }, if preparing.is_some() => {
                    preparing = None;
                    // Parking is no silence of the agent's.
                    last_inbound = Instant::now();
                    self.write_prepared(&update).await;
                    self.writer.tick().await;
                    live.tick().await;
                }
                answer = &mut answer => break Ended::Answer(answer),
                Some(event) = events.recv() => match event {
                    TurnEvent::Remove(why) => break Ended::Removed(why),
                    TurnEvent::Answer(req, reply) => {
                        let delivered = self.answer(&req).await;
                        if delivered {
                            // The wait for the person is not the agent's silence.
                            last_inbound = Instant::now();
                        }
                        let _ = reply.send(delivered);
                    }
                    TurnEvent::Steer(prompt, row, reply) => {
                        let refusal = if !v2 {
                            Some("the agent speaks ACP version 1, which takes no message while it works")
                        } else if self.asking_now().is_some() {
                            Some("the agent must confirm its mode before the next message")
                        } else if Habits::of(&self.entry).is_goose() && self.begun.is_some_and(|b| b.by_chat) {
                            Some("Goose must confirm approve before the next message")
                        } else if may_read_as_slash(&prompt_blocks(&self.req.message, false)) {
                            // The agent holds a message until such a turn ends.
                            Some("the turn runs a slash command")
                        } else if prompts.iter().any(|p| p.own) {
                            Some("the agent has not taken the turn's own message in yet")
                        } else if failed.is_some() {
                            Some("the agent refused the turn's own message")
                        } else if !(self.manager.chat_record(&self.req.session_id, &self.entry.key))
                            .waiting
                            .is_empty()
                        {
                            Some("an option picked in the chat waits for the next turn")
                        } else if self.cancelling {
                            Some("the turn is stopping")
                        } else if self.question.is_some() {
                            Some("a question card of this turn is open")
                        } else if self.mode_waits().await {
                            Some("the chat's permission mode changed, which the next turn takes on")
                        } else {
                            None
                        };
                        // Answered first (the harness waits under its lock); the row before the agent has it, so no reply lands above it.
                        if reply.send(refusal.map_or(Ok(()), Err)).is_ok() && refusal.is_none() {
                            self.declined = None;
                            self.mapper.forget_notice();
                            self.write(vec![row]).await;
                            let params = json!({"sessionId": live.acp_session_id, "prompt": prompt});
                            let (id, answer) = rpc.send_fenced("session/prompt", params);
                            let answer = Box::pin(answer);
                            prompts.push(Prompted {
                                id,
                                own: false,
                                answer,
                            });
                            tracker.sent();
                        }
                    }
                    event => {
                        self.note(&event);
                        self.cancelling = true;
                        if kill_at.is_none() {
                            let now = Instant::now();
                            match begun {
                                true => cancel(),
                                false => cancel_at = Some(now + self.timings().cancel_hold),
                            }
                            // From the person's stop, not from the cancel.
                            kill_at = Some(now + self.timings().cancel_grace);
                        }
                        // ACP: the client answers a cancelled prompt's
                        // pending permission request `cancelled`.
                        self.withdraw_all().await;
                        // v2: the first end candidate ends a stopped turn.
                        if v2 && let Some(end) = tracker.cancel() {
                            break Ended::Idle(v2_end(end, failed.take()));
                        }
                    }
                },
                // One per pass, so a stop can come in between.
                () = std::future::ready(()), if self.question.is_none() && !self.waiting.is_empty() => {
                    self.show_waiting(live).await;
                }
                () = kill, if kill_at.is_some() => break Ended::Killed,
                () = release, if cancel_at.is_some() => {
                    cancel_at = None;
                    cancel();
                }
                // A pending cancel has its own deadline; a card waits for
                // the person, not the agent.
                () = quiet, if kill_at.is_none() && self.question.is_none() && preparing.is_none() => break Ended::Quiet,
                // v1 ends on its prompt's answer, failed at EOF; v2 once the queue is read (ready till then).
                () = rpc.closed(), if v2 && preparing.is_none() => {
                    if live.inbound.is_empty() {
                        break Ended::Closed;
                    }
                }
                () = sleep(batch) => {
                    self.writer.tick().await;
                    live.tick().await;
                }
            }
        };
        // The agent can answer in the same instant the relay tells us.
        // Its generic error must not replace the gateway's sentence.
        let ended = if kill_at.is_none()
            && !matches!(ended, Ended::Removed(_) | Ended::Gateway(_))
            && let Some(why) = live.gateway.as_ref().and_then(|g| g.limit())
        {
            Ended::Gateway(why)
        } else {
            ended
        };
        // The turn ended while it was held: the agent still hears of the
        // stop, unless it answered and has nothing left to cancel.
        if cancel_at.is_some() && !matches!(ended, Ended::Answer(_)) {
            cancel();
        }
        // The update being prepared came before anything still queued. A
        // turn that reads on finishes it; one stopped or ended drops it, and
        // what it parked goes at the turn's end.
        if let Some(pending) = preparing.take() {
            let read_on = matches!(ended, Ended::Answer(_) | Ended::Closed);
            if read_on && kill_at.is_none() {
                let update = pending.prepared.await;
                self.write_prepared(&update).await;
            } else {
                drop(pending.prepared);
                self.write_unprepared(&pending.sent).await;
            }
        }
        // A steer still unanswered at the end was never recorded, however
        // the turn ended; a removed conversation is gone with it.
        if !matches!(ended, Ended::Removed(_)) {
            let unanswered = prompts.iter().filter(|p| !p.own).count();
            for _ in 0..unanswered {
                lost += 1;
                self.steer_lost(lost).await;
            }
        }
        // While the process lives.
        self.withdraw_all().await;
        let idled = matches!(ended, Ended::Idle(_));
        let answer = match ended {
            Ended::Answer(Err(RpcError::Closed))
            | Ended::Idle(Err(RpcError::Closed))
            | Ended::Closed
                if kill_at.is_none() =>
            {
                self.cancelling = true;
                while let Ok(message) = live.inbound.try_recv() {
                    self.route(live, message, true).await;
                }
                self.lose(live).await;
                let live = slot.take().expect("the turn's process is up");
                return Err(self.exited(live.process).await);
            }
            // A v2 prompt that could not be sent after a stop: the process is gone too.
            Ended::Closed | Ended::Killed | Ended::Idle(Err(RpcError::Closed)) => {
                self.stop_live(slot).await;
                return Ok(StopReason::Aborted);
            }
            Ended::Answer(answer) | Ended::Idle(answer) => answer,
            Ended::Quiet => {
                let params = json!({"sessionId": live.acp_session_id});
                let _ = rpc.notify("session/cancel", params);
                // The cancel gets a moment to reach the agent before the stop:
                // until the prompt answers on v1, the agent goes idle on v2.
                if !v2 {
                    let _ = timeout(grace, &mut answer).await;
                } else if tracker.cancel().is_none() {
                    let idle = async {
                        while let Some(message) = live.inbound.recv().await {
                            if let Inbound::State { session_id, state } = message
                                && tracker.state(&session_id, &state).is_some()
                            {
                                return;
                            }
                        }
                    };
                    let _ = timeout(grace, idle).await;
                }
                self.stop_live(slot).await;
                // The agent's own error says more than its silence after it.
                if let Some(Err(error)) = failed.take() {
                    return Err(error.into());
                }
                let message = format!(
                    "{} said nothing for {} s, so acp-client stopped it.",
                    self.entry.name,
                    silent_for.as_secs_f32()
                );
                return Err(Failure::Agent {
                    reason: message.clone(),
                    message,
                    kind: ErrorKind::AgentStalled,
                });
            }
            Ended::Gateway(why) => {
                cancel();
                self.stop_live(slot).await;
                return Err(Failure::Other(why));
            }
            Ended::Removed(why) => {
                self.stop_live(slot).await;
                return Err(Failure::Other(why));
            }
        };
        // The agent got the prompt, also when it refused it: a block too long
        // for it must not come back on every turn. A sign-in error came
        // before the agent read anything, so the context stays owed. On v2 a
        // stop can end the turn before Codex took its own prompt in: still
        // unanswered, or answered "request cancelled" (-32800).
        let read = match &answer {
            _ if prompts.iter().any(|p| p.own) => false,
            Err(RpcError::Remote { code: -32800, .. }) if v2 => false,
            Ok(_) => true,
            Err(error @ RpcError::Remote { .. }) => !error.is_auth_required(),
            Err(RpcError::Closed) => false,
        };
        // An adopted session is settled once a prompt from here reached it
        // with nothing left to tell it; a slash command keeps the note owed.
        let settled = self.row.adopted && !live.note_owed;
        if read && (sent_context || settled) {
            if sent_context {
                self.row.context_paid();
            }
            if settled {
                self.row.adopted = false;
            }
            self.save().await;
        }
        // The reader hands over every update that came before the answer
        // before it resolves the answer; what a busy child sends after it
        // must not hold off the turn's end. A v2 turn read everything before
        // its end in order: what is queued came after it, between turns.
        let queued = if idled { 0 } else { live.inbound.len() };
        for _ in 0..queued {
            let Ok(message) = live.inbound.try_recv() else {
                break;
            };
            self.route(live, message, kill_at.is_none()).await;
        }
        if kill_at.is_some() {
            // The row keeps the agent session: the next turn opens it again.
            if Habits::for_process(&self.entry, &live.process).ends_with_a_stop {
                self.stop_live(slot).await;
            }
            return Ok(StopReason::Aborted);
        }
        let answer = answer.map_err(|error| {
            let sentence = Habits::of(&self.entry).missing_model(&error);
            sentence.map_or_else(|| error.into(), Failure::Other)
        })?;
        let acp = answer.get("stopReason").and_then(Value::as_str);
        // Some agents end their turn at a no, as OpenCode 2 does.
        if self.declined.is_some() && acp == Some("cancelled") {
            self.early_stop = Some(declined_notice());
            return Ok(StopReason::End);
        }
        self.early_stop = early_stop_notice(acp);
        Ok(stop_reason(acp))
    }

    /// The agent ended the turn because its request was declined.
    fn ended_at_no(&self) -> bool {
        let early = self.early_stop.as_ref();
        early.is_some_and(|data| data["reason"] == "declined")
    }

    /// A stop before the prompt went out: the agent never gets it. The
    /// entry's removal stops the process and fails the turn; any other stop
    /// ends it aborted.
    async fn stopped_before_prompt(
        &mut self,
        slot: &mut Option<Live>,
        event: TurnEvent,
    ) -> Result<StopReason, Failure> {
        self.note(&event);
        if let TurnEvent::Remove(why) = event {
            self.stop_live(slot).await;
            return Err(Failure::Other(why));
        }
        Ok(StopReason::Aborted)
    }

    /// The agent closed its output: waits for it to exit, and tells why the
    /// turn failed with the end of its stderr.
    async fn exited(&self, mut process: AgentProcess) -> Failure {
        let grace = self.timings().stop_grace;
        let exit = timeout(grace, process.wait()).await;
        let tail = process.stderr_tail(EXIT_TAIL_LINES);
        // Its output closed but it runs on: stopped like any other.
        let exit = match exit {
            Ok(exit) => exit,
            Err(_) => process.stop(grace).await,
        };
        let how = match (exit.code, exit.signal) {
            (Some(code), _) => format!(" (code {code})"),
            (None, Some(signal)) => format!(" (signal {signal})"),
            (None, None) => String::new(),
        };
        let name = &self.entry.name;
        let mut message = format!("{name} exited{how}.");
        if !tail.is_empty() {
            let start = tail.char_indices().rev().nth(EXIT_TAIL_CHARS - 1);
            message = format!("{message}\n\n{}", &tail[start.map_or(0, |(at, _)| at)..]);
        }
        let mut reason = format!("{name} exited{how}");
        if let Some(line) = tail.lines().last().filter(|l| !l.trim().is_empty()) {
            reason = format!("{reason}: {line}");
        }
        Failure::Agent {
            message,
            reason: reason.chars().take(REASON_CHARS).collect(),
            kind: ErrorKind::AgentExited,
        }
    }

    /// [`Turn::dispatch`], with the pictures of the turn's own update
    /// parked here (`park`), else written as their lines.
    async fn route(&mut self, live: &mut Live, message: Inbound, park: bool) {
        let Some(mut update) = self.dispatch(live, message).await else {
            return;
        };
        if park {
            self.pictures.prepare(&mut update).await;
            self.write_prepared(&update).await;
        } else {
            self.write_unprepared(&update).await;
        }
    }

    /// An update goes by its session: the conversation's own is this turn's,
    /// a sub-agent's goes to its child session, any other is dropped. One
    /// of the turn's own that carries pictures is handed back, for them to
    /// be parked first (`Pictures::prepare`).
    async fn dispatch(&mut self, live: &mut Live, message: Inbound) -> Option<Value> {
        let own = live.acp_session_id.as_str();
        self.declined
            .take_if(|no| permission::goes_on(&message, own, no));
        let (session, update) = match message {
            // Not `params["update"]`: that panics on an array or a scalar.
            Inbound::Notification { method, mut params } if method == "session/update" => (
                params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                params
                    .get_mut("update")
                    .map(Value::take)
                    .unwrap_or_default(),
            ),
            Inbound::Request {
                id,
                method,
                mut params,
            } => {
                match method == elicitation::METHOD {
                    true => self.question(&live.process.rpc, id, params).await,
                    false => {
                        let home = live.home();
                        live.asked.complete(&mut params, &home);
                        if live.once_only {
                            opencode::offer_once(&mut params);
                        }
                        let (rpc, folder) = (&live.process.rpc, live.folder.as_ref());
                        self.permission(rpc, folder, &mut live.named, id, params)
                            .await
                    }
                }
                return None;
            }
            // The agent stopped waiting for the open card's request, or for
            // one that waits behind it.
            Inbound::Notification { method, params } if method == "$/cancel_request" => {
                let id = params.get("requestId");
                if self.question.as_ref().is_some_and(|q| Some(&q.id) == id) {
                    self.withdraw().await;
                    self.save().await;
                } else if let Some(at) = self.waiting.iter().position(|w| Some(&w.id) == id) {
                    let taken = self.waiting.remove(at).expect("just found");
                    let _ = taken.rpc.respond(taken.id, Ok(permission::cancelled()));
                }
                return None;
            }
            Inbound::Notification { .. }
            | Inbound::Fence(_)
            | Inbound::State { .. }
            | Inbound::ReplayComplete { .. } => return None,
        };
        live.named.note(session.as_deref(), &update);
        live.asked.note(session.as_deref(), &update);
        let turn = Some(self.req.turn_id.as_str());
        if session.as_deref() != Some(live.acp_session_id.as_str()) {
            live.subagents
                .child(session.as_deref(), &update, turn)
                .await;
            return None;
        }
        let written = live.between.has_call(&update) || self.mapper.has_call_of(&update);
        let mut writes = Vec::new();
        let update = live.subagents.launched(
            update,
            (written, self.cancelling),
            turn,
            &mut self.mapper,
            &mut writes,
        );
        let Some(update) = update.await else {
            self.write(writes).await;
            live.subagents.settled();
            return None;
        };
        match update.get("sessionUpdate").and_then(Value::as_str) {
            Some("usage_update") => {
                live.values.absorb_update(&update);
                self.usage(&update);
            }
            Some("config_option_update" | "current_mode_update" | "available_commands_update") => {
                let before = live.values.chat_options();
                live.values.absorb_update(&update);
                let (session_id, key) = (&self.req.session_id, &self.entry.key);
                let after = live.values.chat_options();
                if self.profile_model.is_none() {
                    // First, so the windows are told the list the new value is in.
                    self.manager
                        .update_cache(key, self.sign_ins, |c| {
                            c.keeping_currents(|c| c.absorb_update(&update));
                        })
                        .await;
                    (self.manager)
                        .options_reported(session_id, key, &before, &after)
                        .await;
                }
            }
            Some(names::UPDATE) => {
                let manager = &self.manager;
                (manager.names).pass_on(manager.host(), &self.req.session_id, &update);
            }
            Some("subagent_update" | "session_message" | "session_message_chunk") => {
                let writes = live.subagents.conversation(&update, turn, &mut self.mapper);
                let writes = writes.await;
                self.write(writes).await;
                live.subagents.settled();
            }
            Some("tool_call" | "tool_call_update") if live.between.has_call(&update) => {
                live.between.update_call(&update).await;
            }
            // An update of a call that has its result writes nothing: its
            // pictures aren't parked again.
            _ if self.mapper.settled(&update) => {
                let writes = self.mapper.update(&update);
                self.write(writes).await;
            }
            _ if media::carries_pictures(&update) => return Some(update),
            // Nothing to park: as it is.
            _ => self.write_prepared(&update).await,
        }
        None
    }

    /// Parks the pictures of `update` apart from the turn's loop.
    fn preparing(&self, update: Value) -> Preparing {
        let mut pictures = self.pictures.clone();
        let sent = update.clone();
        let mut update = update;
        let prepared = Box::pin(async move {
            pictures.prepare(&mut update).await;
            update
        });
        Preparing { sent, prepared }
    }

    /// Writes an update `Pictures::prepare` resolved.
    async fn write_prepared(&mut self, update: &Value) {
        let writes = self.mapper.update_prepared(update);
        self.write(writes).await;
    }

    /// What [`replayed`] handed back: the session's name, or a notice.
    async fn write_replayed(&mut self, update: &Value) {
        if update["sessionUpdate"] == names::UPDATE {
            let manager = &self.manager;
            return (manager.names).pass_on(manager.host(), &self.req.session_id, update);
        }
        self.write_unprepared(update).await;
    }

    /// Writes an update as the agent sent it: each picture is its line.
    async fn write_unprepared(&mut self, update: &Value) {
        let writes = self.mapper.update(update);
        self.write(writes).await;
    }

    /// Writes to the transcript, and keeps the reply the boot sweep closes.
    async fn write(&mut self, writes: Vec<Write>) {
        let opened = writes.iter().find_map(|w| match w {
            Write::OpenAssistant { entry_id, .. } => Some(entry_id.clone()),
            _ => None,
        });
        if let Some(entry_id) = opened {
            self.row.assistant_entry_id = Some(entry_id);
            self.save().await;
        }
        self.writer.apply(writes).await;
    }

    /// The agent asks before a tool call. A request the chat's `auto_allow`
    /// level allows (`"edits"`: a read, or a file change in the chat's
    /// folder) is answered with its allow option at once, with no card.
    /// Otherwise the person answers on a card; one that comes while a card is
    /// open waits for its own, and one that cannot be a card is declined,
    /// never allowed on the person's behalf.
    async fn permission(
        &mut self,
        rpc: &RpcClient,
        folder: Option<&ChatFolder>,
        named: &mut Named,
        mut id: Value,
        mut params: Value,
    ) {
        // On v1 the keys the v2 normalizer sets are the agent's own: they never count.
        if rpc.wire() != Wire::V2
            && let Some(map) = params.as_object_mut()
        {
            map.remove(wire::V2_TITLE);
            map.remove(wire::V2_DESCRIPTION);
        }
        // Counted even when allowed, so the turn's question ids stay unique.
        self.requests += 1;
        let n = self.requests;
        // ACP: once the client cancelled, its answer is `cancelled`.
        if self.cancelling {
            let _ = rpc.respond(id, Ok(permission::cancelled()));
            return;
        }
        let held = self.held();
        let (manager, session_id, key) = (&self.manager, &self.req.session_id, &self.entry.key);
        // The limits decide where there are some, whatever the chat's mode is.
        let judged = async {
            match held {
                true => {
                    let said = limits::say(manager.host().as_ref(), session_id, &params);
                    (AutoAllow::Off, said.await)
                }
                false if self.fx_gateway() => (AutoAllow::Off, None),
                false => (manager.level_now(session_id, key).await, None),
            }
        };
        // The turn reads no event meanwhile, so a stop shows here first.
        let (level, said) = tokio::select! {
            biased;
            () = self.events.stopped() => {
                let _ = rpc.respond(id, Ok(permission::cancelled()));
                return;
            }
            judged = judged => judged,
        };
        // The folder the agent was started in: the stored row's can be an older one.
        let allow = allow::answer(level, &params, folder, named);
        named.note(params["sessionId"].as_str(), &params["toolCall"]);
        if let Some(allow) = allow {
            self.declined = None;
            let _ = rpc.respond(id, Ok(permission::selected(&allow)));
            return;
        }
        let reject = permission::reject_option(&params);
        let name = &self.entry.name;
        let once = permission::allow_once_option(&params);
        if let (Some(Said::Allow), Some(once)) = (&said, once) {
            self.declined = None;
            let _ = rpc.respond(id, Ok(permission::selected(&once)));
            return;
        }
        let card = match &said {
            Some(Said::Deny(why)) => {
                let refusal = reject.as_deref().map(permission::selected);
                let _ = rpc.respond(id, Ok(refusal.unwrap_or_else(permission::cancelled)));
                let what = permission::brief(permission::title(&params).unwrap_or("a command"));
                let verb = match limits::asks_for_access(&params) {
                    true => "have",
                    false => "run",
                };
                let message = format!("{name} may not {verb} “{what}” here. {why}");
                let data =
                    json!({"reason": "not_allowed_here", "message": message, "tone": "warn"});
                let writes = self.mapper.notice(&format!("refused_{n}"), data);
                self.writer.apply(writes).await;
                return;
            }
            Some(Said::Ask(said)) => limits::card(&params, name, said),
            // It offers no "once" to allow with.
            Some(Said::Allow) => limits::card(&params, name, &Value::Null),
            None if held => limits::card(&params, name, &Value::Null),
            None => permission::card(&params, name),
        };
        if let Some(card) = card {
            if self.question.is_some() {
                self.wait(rpc, id, params);
                return;
            }
            let asked = Asked::Permission {
                card,
                reject: reject.clone(),
            };
            match self.show(rpc, id, n, asked).await {
                Ok(()) => return,
                Err(back) => id = back,
            }
        }
        let answer = match &reject {
            Some(reject) => permission::selected(reject),
            None => permission::cancelled(),
        };
        let _ = rpc.respond(id, Ok(answer));
        let what = permission::title(&params)
            .map(|title| format!(" to “{}”", permission::brief(title)))
            .unwrap_or_default();
        let why = match permission::too_long(&params) {
            Some(chars) => format!(
                "with {chars} characters it is too long for a card, and nobody should say yes to what they can't read, so it was declined. Ask for smaller steps, or for a file."
            ),
            None => "it could not be shown as a question, so it was declined.".to_string(),
        };
        let mut message = format!("{} asked for permission{what} and {why}", self.entry.name);
        if permission::too_long(&params).is_none() && !permission::needs_person(&params) {
            message.push_str(" The agent's mode decides what it may do without asking.");
        }
        let data = json!({"reason": "permission_declined", "message": message, "tone": "warn"});
        let writes = self.mapper.notice(&format!("declined_{n}"), data);
        self.writer.apply(writes).await;
    }

    /// True when the chat asks more by now than the mode the agent has, or than
    /// what it started with. The next turn puts that right.
    async fn asks_too_little(&self) -> bool {
        if self.fx_gateway() {
            // The process already reported ask. Only Manual can use it.
            return !self.manager.fx_manual(&self.req.session_id).await;
        }
        if Habits::of(&self.entry).is_goose() && self.begins_in().await != self.begun {
            return true;
        }
        if !self.row.asks_from_start || self.asking().is_some() {
            match self.asks_from_start().await {
                Err(_) => return true,
                Ok(true) if !self.row.asks_from_start => return true,
                _ => {}
            }
        }
        if self.mode_rule.is_none() && self.own_mode.is_none() {
            return false;
        }
        let now = self.manager.deciding_mode(&self.req.session_id).await;
        let setting = self.manager.auto_allow();
        let now = options::session_mode(now, setting, Some(&self.row));
        let rule = self.mode_rule.as_ref();
        let own = self.own_mode.as_ref().map(|mode| mode.as_deref());
        rule.is_some_and(|rule| rule.tightened(now))
            || own.is_some_and(|mode| self.asks_enough(now, mode).is_err())
    }

    /// The mode the agent's process is to start in, for one that takes it
    /// there: the picked one, else the entry's, else what the chat's permission
    /// mode needs.
    async fn begins_in(&self) -> Option<Begun> {
        let habits = Habits::of(&self.entry);
        if !habits.keeps_its_mode() {
            return None;
        }
        let (session_id, key) = (&self.req.session_id, &self.entry.key);
        self.manager.settle_options(session_id).await;
        let shared = self.manager.cache(key).await;
        let shared = shared.unwrap_or_else(|| AgentCache::new(""));
        if !habits.is_goose() && takes_it_in_a_session(habits, &shared) {
            return None;
        }
        let record = self.manager.chat_record(session_id, key);
        let id = shared.mode_id().unwrap_or_else(|| "mode".into());
        let picked = record
            .values
            .get(&id)
            .filter(|_| record.picks.contains(&id));
        let picked = match picked {
            Some(OptionValue::Text(mode)) => Some(mode.clone()),
            _ => self.entry.mode.clone(),
        };
        if let Some(mode) = picked {
            // One iii doesn't know is refused before the message (`apply_options`).
            return Some(Begun {
                variable: habits.start_variable()?,
                mode: habits.mode_at_start(&mode)?,
                by_chat: false,
            });
        }
        let variable = habits.mode_variable(&self.entry)?;
        let chat = self.manager.deciding_mode(session_id).await;
        let setting = self.manager.auto_allow();
        let chat = options::session_mode(chat, setting, Some(&self.row));
        let saved = shared.mode().and_then(|mode| mode.current);
        let unknown = habits.is_goose()
            && self.profile_model.is_some()
            && !self.entry.env.contains_key(variable)
            && saved.is_none();
        let chat = if unknown {
            Some(ChatMode::Manual)
        } else {
            chat
        };
        let mode = habits.chat_starts_in(chat, saved.as_deref())?;
        Some(Begun {
            variable,
            mode,
            by_chat: true,
        })
    }

    /// Whether such an agent isn't in the mode its process started in any
    /// more, or went by itself to one that asks less than the one it saved: a
    /// new process puts that right.
    fn left_its_mode(&self, left: &Live, shared: Option<&AgentCache>) -> bool {
        let habits = Habits::of(&self.entry);
        if !habits.keeps_its_mode() || takes_it_in_a_session(habits, &left.values) {
            return false;
        }
        let now = left.values.mode().and_then(|mode| mode.current);
        let now = now.as_deref();
        if let Some(begun) = left.begun {
            return now != Some(begun.mode);
        }
        let saved = shared.and_then(|shared| shared.mode()?.current);
        let asks = |mode| habits.asks_enough(ChatMode::Auto, mode);
        asks(saved.as_deref()) && !asks(now)
    }

    /// Whether the agent's process is to start with what makes it ask.
    async fn asks_from_start(&self) -> Result<bool, Failure> {
        let (session_id, key) = (&self.req.session_id, &self.entry.key);
        Ok(match Habits::asks_by(&self.entry) {
            None if self.asking().is_none() => false,
            // In a chat on anything but Full, where the settings leave the
            // agent's own rules to the chat.
            None | Some(AsksBy::Rules) => {
                let chat = self.manager.deciding_mode(session_id).await;
                if chat.is_none() && self.profile_model.is_some() && self.asking().is_some() {
                    return Err(Failure::Other(format!(
                        "{} needs “Permission requests” of ACP agents to follow the chat and a known chat mode to use a gateway model.",
                        self.entry.name
                    )));
                }
                let setting = self.manager.auto_allow();
                options::setting_mode(chat, setting, self.row.asks_from_start)
                    .is_some_and(|chat| chat != ChatMode::Full)
            }
            // Wherever a request isn't allowed by itself: it has no rules of
            // its own that a setting could leave alone.
            Some(AsksBy::Extension) => {
                self.manager.level_now(session_id, key).await != AutoAllow::All
            }
        })
    }

    /// Why an agent that should ask did not start.
    fn asks_nobody(&self, why: &str) -> Failure {
        Failure::Other(format!(
            "{} would not ask before it acts, so this chat did not start it: {why}. Put the chat on Full to run it without asking.",
            self.entry.name
        ))
    }

    /// True when the chat's permission mode changed since this turn began, and
    /// would now give the agent another mode or another start. Also once the
    /// turn is told to stop, which it reads no event of meanwhile.
    async fn mode_waits(&self) -> bool {
        let waits = async {
            if self.needs_full().await {
                return true;
            }
            if self.fx_gateway() {
                return !self.manager.fx_manual(&self.req.session_id).await;
            }
            if self.asks_from_start().await.ok() != Some(self.row.asks_from_start)
                || self.begins_in().await != self.begun
            {
                return true;
            }
            let Some(rule) = &self.mode_rule else {
                return false;
            };
            let now = self.manager.deciding_mode(&self.req.session_id).await;
            let setting = self.manager.auto_allow();
            rule.moved(options::session_mode(now, setting, Some(&self.row)))
        };
        tokio::select! {
            biased;
            () = self.events.stopped() => true,
            waits = waits => waits,
        }
    }

    fn wait(&mut self, rpc: &RpcClient, id: Value, params: Value) {
        let rpc = rpc.clone();
        self.waiting.push_back(Waiting { id, params, rpc });
    }

    /// The next request that waited, judged now: the chat's mode may have changed.
    async fn show_waiting(&mut self, live: &mut Live) {
        if let Some(Waiting { id, params, rpc }) = self.waiting.pop_front() {
            self.permission(&rpc, live.folder.as_ref(), &mut live.named, id, params)
                .await;
        }
    }

    /// The agent asks the person a question (a form); `auto_allow` never
    /// answers it. A form the card can show opens one. Anything the person
    /// does not see is answered `cancel`, never `decline`, which would say
    /// the person refused.
    async fn question(&mut self, rpc: &RpcClient, mut id: Value, params: Value) {
        self.requests += 1;
        let n = self.requests;
        if self.cancelling {
            let _ = rpc.respond(id, Ok(elicitation::cancel()));
            return;
        }
        if self.question.is_none()
            && let Some(form) = elicitation::form(&params)
        {
            match self.show(rpc, id, n, Asked::Form(form)).await {
                Ok(()) => return,
                Err(back) => id = back,
            }
        }
        self.unshown(rpc, id, n, params["message"].as_str().unwrap_or_default())
            .await;
    }

    /// Answers the agent's question `id` `cancel` and says so in the chat,
    /// for the first few of a turn: the person does not see it.
    async fn unshown(&mut self, rpc: &RpcClient, id: Value, n: u32, message: &str) {
        let _ = rpc.respond(id, Ok(elicitation::cancel()));
        if self.unshown_questions >= MAX_UNSHOWN_QUESTION_NOTICES {
            tracing::debug!(session_id = %self.req.session_id, turn_id = %self.req.turn_id, n, "a question the card could not show was cancelled");
            return;
        }
        self.unshown_questions += 1;
        let name = &self.entry.name;
        let message = single_line(message, MAX_NOTICE_MESSAGE_CHARS);
        let message = match message.is_empty() {
            true => format!(
                "{name} asked a question that could not be shown as a question card, so the agent was told it went unanswered."
            ),
            false => format!(
                "{name} asked “{message}” and it could not be shown as a question card, so the agent was told it went unanswered."
            ),
        };
        let data = json!({"reason": "question_not_shown", "message": message, "tone": "warn"});
        let writes = self.mapper.notice(&format!("unshown_{n}"), data);
        self.writer.apply(writes).await;
    }

    /// Opens the card `q_<turn>_<n>` for the agent's request `id`, writes it
    /// and names it in the row; gives `id` back when `harness::ask::open`
    /// failed.
    async fn show(
        &mut self,
        rpc: &RpcClient,
        id: Value,
        n: u32,
        asked: Asked,
    ) -> Result<(), Value> {
        let request = match &asked {
            Asked::Permission { card, .. } => &card.request,
            Asked::Form(form) => &form.request,
        };
        let question_id = format!("q_{}_{n}", self.req.turn_id);
        let Some(details) = self.open_card(&question_id, request).await else {
            return Err(id);
        };
        let writes = self.mapper.card(&question_id, request.clone(), details);
        self.write(writes).await;
        self.row.question_id = Some(question_id.clone());
        self.save().await;
        self.question = Some(OpenQuestion {
            id,
            question_id,
            asked,
            rpc: rpc.clone(),
        });
        Ok(())
    }

    /// `harness::ask::open`'s `AskResponse` for the card `request`; `None`
    /// when it failed, the card then withdrawn in case the harness opened
    /// it after the wait ran out.
    async fn open_card(&self, question_id: &str, request: &Value) -> Option<Value> {
        let payload = json!({
            "session_id": self.req.session_id,
            "turn_id": self.req.turn_id,
            "question_id": question_id,
            "request": request,
        });
        let host = self.manager.host();
        let call = host.call(ASK_OPEN_FN, payload, ASK_OPEN_TIMEOUT_MS);
        let limit = Duration::from_millis(ASK_OPEN_TIMEOUT_MS);
        let opened = match timeout(limit, call).await {
            Ok(opened) => opened,
            Err(_) => Err("no answer in time".to_string()),
        };
        match opened {
            Ok(details) => Some(details),
            Err(error) => {
                tracing::warn!(session_id = %self.req.session_id, %question_id, %error, "could not open the question card");
                // A timeout reads like any other error, so every failure withdraws.
                let payload =
                    json!({"session_id": self.req.session_id, "question_id": question_id});
                if let Err(error) = host.call(ASK_WITHDRAW_FN, payload, WRITE_TIMEOUT_MS).await {
                    tracing::debug!(session_id = %self.req.session_id, %question_id, %error, "no card to withdraw");
                }
                None
            }
        }
    }

    /// The person's answer: `true` when it is for the open card, whose
    /// choice then goes to the agent.
    async fn answer(&mut self, req: &AnswerRequest) -> bool {
        let Some(q) = self.question.take_if(|q| q.question_id == req.question_id) else {
            return false;
        };
        self.declined = None;
        let outcome = match &q.asked {
            Asked::Permission { card, reject } => {
                // Before the agent has its answer, so its next command finds it.
                if let Some(keep) = card.keeps(req) {
                    let host = self.manager.host().as_ref();
                    limits::allow_here(host, &self.req.session_id, keep).await;
                }
                let outcome = permission::outcome_for(card, reject.as_deref(), req);
                self.declined = card.declined(&outcome);
                outcome
            }
            Asked::Form(form) => match elicitation::mistyped(form, req) {
                None => elicitation::outcome(form, req),
                Some(slip) => return self.ask_again(q, slip).await,
            },
        };
        let delivered = q.rpc.respond(q.id, Ok(outcome)).is_ok();
        self.row.question_id = None;
        self.save().await;
        delivered
    }

    /// The person typed what a field does not take: the form opens again as
    /// a new card that says so, and the agent's request waits on.
    async fn ask_again(&mut self, q: OpenQuestion, slip: String) -> bool {
        let OpenQuestion { id, asked, rpc, .. } = q;
        let Asked::Form(mut form) = asked else {
            return false;
        };
        // The line on what the field takes comes before the form's own.
        let why = form.request["about"]["why"].as_str().unwrap_or_default();
        let why = single_line(&format!("{slip} {why}"), elicitation::MAX_WHY_CHARS);
        form.request["about"] = json!({"why": why});
        self.requests += 1;
        let n = self.requests;
        self.row.question_id = None;
        if let Err(id) = self.show(&rpc, id, n, Asked::Form(form)).await {
            self.save().await;
            self.unshown(&rpc, id, n, "").await;
        }
        true
    }

    /// The turn ends or is stopped: the open card goes, and the agent is told
    /// `cancelled` for each request that waited behind it.
    async fn withdraw_all(&mut self) {
        for Waiting { id, rpc, .. } in std::mem::take(&mut self.waiting) {
            let _ = rpc.respond(id, Ok(permission::cancelled()));
        }
        self.withdraw().await;
    }

    /// The turn ends, or the agent takes its request back, with the card
    /// open: the request is answered `cancelled` (a question `cancel`) and
    /// the card is withdrawn.
    async fn withdraw(&mut self) {
        let Some(q) = self.question.take() else {
            return;
        };
        let answer = match q.asked {
            Asked::Permission { .. } => permission::cancelled(),
            Asked::Form(_) => elicitation::cancel(),
        };
        // A process that is gone has nothing to answer.
        let _ = q.rpc.respond(q.id, Ok(answer));
        self.row.question_id = None;
        let payload = json!({"session_id": self.req.session_id, "question_id": q.question_id});
        let host = self.manager.host();
        // Already answered, or settled by the harness as the turn ended.
        if let Err(error) = host.call(ASK_WITHDRAW_FN, payload, WRITE_TIMEOUT_MS).await {
            tracing::debug!(session_id = %self.req.session_id, question_id = %q.question_id, %error, "could not withdraw the card");
        }
    }

    /// The agent refused the `n`-th message steered into this turn.
    async fn steer_lost(&mut self, n: u32) {
        let message = format!(
            "A message you sent while {} worked did not reach it; send it again.",
            self.entry.name
        );
        let data = json!({"reason": "steer_lost", "message": message, "tone": "warn"});
        let writes = self.mapper.notice(&format!("steer_lost_{n}"), data);
        self.writer.apply(writes).await;
    }

    /// Keeps the context window and reports it, the first time and then at
    /// most once per `progress_every`. Never retried: the next one, or the
    /// completed report, carries a newer one.
    fn usage(&mut self, update: &Value) {
        let used = update.get("used").and_then(Value::as_u64);
        let size = update.get("size").and_then(Value::as_u64);
        let (Some(used), Some(size)) = (used, size) else {
            return;
        };
        let context = Context { used, size };
        self.context = Some(context);
        let every = self.timings().progress_every;
        if self.last_progress.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        self.last_progress = Some(Instant::now());
        let host = self.manager.host().clone();
        let report = Report::progress(&self.req.session_id, &self.req.turn_id, context)
            .ran_on(self.ran_on());
        let events = self.events.clone();
        tokio::spawn(async move {
            match report::send_once(host.as_ref(), &report).await {
                Ok(Delivery::Ok) => {}
                Ok(Delivery::Stale { .. }) => {
                    events.send(TurnEvent::Stale);
                }
                Err(error) => {
                    tracing::warn!(session_id = %report.session_id, turn_id = %report.turn_id, %error, "a progress report failed");
                }
            }
        });
    }

    /// Keeps the window the agent told for the model this turn ran on, for
    /// the list of models. Only at the end: before the model's first answer
    /// it can still be that of the model before.
    async fn keep_window(&self, values: &AgentCache) {
        let model = values.model().and_then(|m| m.current);
        let (Some(model), Some(context)) = (model, self.context) else {
            return;
        };
        let known = self.manager.cache(&self.entry.key).await;
        if known.is_some_and(|c| c.window_of(&model) == Some(context.size)) {
            return;
        }
        self.learn(false, |c| {
            c.learn_windows([(model, context.size)]);
        })
        .await;
    }

    /// Closes the transcript and answers the turn's completed report.
    async fn end(&mut self, result: Result<StopReason, Failure>) -> Report {
        use TurnOutcome::{Cancelled, Completed, Failed};
        self.write_no_resume(false).await;
        self.write_fallback().await;
        self.write_options_notice().await;
        self.write_folder().await;
        self.write_asks().await;
        // An agent that refuses quietly (a free tier that turned the request
        // down, say) ends its turn normally having said nothing.
        // A notice the agent sent after the prompt went out said something;
        // `/compact` asked for nothing more than the compaction.
        let empty = matches!(result, Ok(StopReason::End))
            && self.early_stop.is_none()
            && self.mapper.wrote_nothing()
            && self.mapper.said() == self.said_before_prompt
            && !is_compact(&prompt_blocks(&self.req.message, false));
        let (end, status, reason, error_kind) = match result {
            Ok(StopReason::Aborted) => (End::Stop(StopReason::Aborted), Cancelled, None, None),
            Ok(stop) => (End::Stop(stop), Completed, None, None),
            // An added account that isn't signed in says nothing of the
            // agent's own sign-in, which the harness's state shows (D470).
            Err(Failure::SignIn) if self.placed.added() => {
                let name = &self.entry.name;
                let account = self.placed.account.as_ref().map_or("", |a| a.named());
                let text = format!(
                    "The {name} account {account} isn't signed in: sign in to it in Agents › Harnesses, or choose another account for this conversation."
                );
                let kind = Some(ErrorKind::AuthRequired);
                (End::Error(text.clone()), Failed, Some(text), kind)
            }
            Err(Failure::SignIn) if self.profile_model.is_some() => {
                let text = "The agent could not sign in to the gateway.".to_string();
                (
                    End::Error(text.clone()),
                    Failed,
                    Some(text),
                    Some(ErrorKind::AuthRequired),
                )
            }
            Err(Failure::SignIn) => {
                let key = &self.entry.key;
                let cache = self.manager.cache(key).await;
                let text = cache
                    .unwrap_or_else(|| AgentCache::new(""))
                    .sign_in_detail(&self.entry.command, &self.entry.args);
                let detail = text.clone();
                self.learn(true, move |c| {
                    c.status = ProbeStatus::SignIn;
                    c.detail = Some(detail);
                })
                .await;
                let kind = Some(ErrorKind::AuthRequired);
                (End::Error(text.clone()), Failed, Some(text), kind)
            }
            Err(Failure::Other(text) | Failure::NoMethod(text) | Failure::KeepSession(text)) => {
                (End::Error(text.clone()), Failed, Some(text), None)
            }
            Err(Failure::Agent {
                message,
                reason,
                kind,
            }) => (End::Error(message), Failed, Some(reason), Some(kind)),
        };
        let writes = self.mapper.finish(end);
        self.writer.apply(writes).await;
        // Set only when the agent ended its prompt with no stop sent to it.
        let early_stop = self.early_stop.take();
        if status == Cancelled {
            // A turn the agent stopped itself was not stopped by the person.
            // Both notices go under one id: the harness writes "stopped by
            // user." there for every cancelled turn, and the first one stays.
            let data = early_stop.unwrap_or_else(stopped_notice);
            let notice = self.mapper.notice("stopped", data);
            self.writer.apply(notice).await;
        } else if let Some(data) = early_stop {
            let notice = self.mapper.notice("stopped_early", data);
            self.writer.apply(notice).await;
        }
        if empty {
            let message =
                "The agent ended the turn without writing anything. Its own log may say why.";
            let data = json!({"reason": "empty_turn", "message": message, "tone": "warn"});
            let notice = self.mapper.notice("empty", data);
            self.writer.apply(notice).await;
        }
        self.writer.flush().await;
        self.delete_unused_pictures();
        let (session_id, turn_id) = (&self.req.session_id, &self.req.turn_id);
        let failure = self.failure.take().filter(|_| status == Failed);
        Report::completed(
            session_id,
            turn_id,
            status,
            reason,
            error_kind,
            self.context,
        )
        .failing(failure)
        .ran_on(self.ran_on())
    }

    /// The pictures parked this turn that no write holds go, in the
    /// background so the report doesn't wait: a tool's snapshot a later one
    /// replaced, a call that ended without its result, an update a stop
    /// dropped while its pictures were parked. Each was never written, so
    /// nothing can point at it.
    fn delete_unused_pictures(&self) {
        let unused: Vec<String> = self
            .pictures
            .ids()
            .into_iter()
            .filter(|id| !self.mapper.wrote_picture(id))
            .collect();
        if unused.is_empty() {
            return;
        }
        let pictures = self.pictures.clone();
        tokio::spawn(async move { pictures.delete(&unused).await });
    }

    /// A lost row write costs only the boot sweep's view of this turn. A
    /// stale turn's row may name the next turn already.
    async fn save(&self) {
        if self.stale {
            return;
        }
        if let Err(error) = save_row(self.manager.host().as_ref(), &self.row).await {
            tracing::warn!(session_id = %self.req.session_id, turn_id = %self.req.turn_id, %error, "could not save the session row");
        }
    }
}

/// The next event that stops the turn, before its prompt. No card is open
/// there, so an answer finds none: its reply, dropped, says not delivered. A
/// steer has no prompt to join: its dropped reply refuses it.
async fn next_stop(events: &mut UnboundedReceiver<TurnEvent>) -> Option<TurnEvent> {
    loop {
        let event = events.recv().await?;
        if event.stops() {
            return Some(event);
        }
    }
}

/// A v2 turn's end as a v1 prompt answer says it: the idle state, whose
/// `error` stop is a failed prompt, or the prompt answer that ended it.
fn v2_end(end: wire::End, answer: Option<Result<Value, RpcError>>) -> Result<Value, RpcError> {
    match end {
        wire::End::Idle(state) if state["stopReason"] == "error" => {
            let error = state.get("error").and_then(Value::as_object);
            Err(RpcError::from_object(&error.cloned().unwrap_or_default()))
        }
        wire::End::Idle(state) => Ok(state),
        // Only an answer ends a turn this way.
        wire::End::PromptError => answer.unwrap_or(Err(RpcError::Closed)),
    }
}

/// A version from before the variable's modes: iii sets its mode in a session.
fn takes_it_in_a_session(habits: &Habits, values: &AgentCache) -> bool {
    let mode = values.mode_id();
    let mut options = values.chat_options().into_iter();
    options.any(|option| Some(&option.id) == mode.as_ref() && habits.modes.fit(&option))
}

/// A `user_message_chunk` of the conversation's own session `session`.
fn is_echo(message: &Inbound, session: &str) -> bool {
    matches!(message, Inbound::Notification { method, params }
        if method == "session/update"
            && params["sessionId"] == session
            && params["update"]["sessionUpdate"] == "user_message_chunk")
}

/// Keeps what a replayed message says about the session `session`'s
/// options and window, not a sub-agent's; answers what it asks, a
/// permission request or a question, as unseen. Hands back the session's name,
/// or a notice to write.
fn replayed(
    rpc: &RpcClient,
    values: &mut AgentCache,
    session: &str,
    message: Inbound,
) -> Option<Value> {
    match message {
        Inbound::Request { id, method, .. } => {
            let _ = rpc.respond(id, Ok(elicitation::unshown(&method)));
        }
        Inbound::Notification { method, params }
            if method == "session/update" && params["sessionId"] == session =>
        {
            let update = &params["update"];
            let kind = update.get("sessionUpdate").and_then(Value::as_str);
            match kind {
                Some("config_option_update" | "current_mode_update" | "usage_update") => {
                    values.absorb_update(update);
                }
                // v2 puts the resume answer's list here; a v1 load may replay an old one.
                Some("available_commands_update") if rpc.wire() == Wire::V2 => {
                    values.absorb_update(update);
                }
                // The name it has now, which may have changed while it was closed.
                Some(names::UPDATE) => return Some(update.clone()),
                // v2 replays no history before this answer, so these are live.
                Some("notice" | "compaction_update") if rpc.wire() == Wire::V2 => {
                    return Some(update.clone());
                }
                _ => {}
            }
        }
        Inbound::Notification { .. }
        | Inbound::Fence(_)
        | Inbound::State { .. }
        | Inbound::ReplayComplete { .. } => {}
    }
    None
}

fn too_late(method: &str, limit: Duration) -> Failure {
    Failure::Other(format!(
        "The agent did not answer {method} within {} s.",
        limit.as_secs_f32()
    ))
}

/// The params that set the session's config option `id`; `None` when it is none.
fn config_params(live: &Live, id: &str, value: &str) -> Option<Value> {
    let raw = live.values.config_options.iter().find(|o| o["id"] == id)?;
    let (wire, session_id) = (live.process.rpc.wire(), &live.acp_session_id);
    Some(wire::set_config_option(
        wire,
        session_id,
        id,
        raw["type"].as_str(),
        value,
    ))
}

fn option(values: &AgentCache, kind: OptionKind) -> Option<SelectOption> {
    match kind {
        OptionKind::Model => values.model(),
        OptionKind::Effort => values.effort(),
        OptionKind::Mode => values.mode(),
    }
}

/// How long the agent may sleep in a turn without a word, by the effort it is
/// at. Codex at `persistent` has a tool that waits up to 12 hours (its
/// `clock.sleep`), and its adapter tells nobody of it. One that exits meanwhile
/// is seen at once all the same.
fn sleep_of(values: &AgentCache) -> Duration {
    let effort = values.effort().and_then(|effort| effort.current);
    match effort.as_deref() {
        Some("persistent") => Duration::from_secs(12 * 60 * 60),
        _ => Duration::ZERO,
    }
}

fn label(kind: OptionKind) -> &'static str {
    match kind {
        OptionKind::Model => "model",
        OptionKind::Effort => "effort level",
        OptionKind::Mode => "mode",
    }
}

/// The first text block starts with `/`, as written.
pub(crate) fn starts_with_slash(prompt: &[Value]) -> bool {
    first_text(prompt).is_some_and(|text| text.starts_with('/'))
}

/// What was said aloud, as the end of a prompt: first, it would be what the
/// agent names its session after, and in the message, words of the person's.
pub(crate) fn said_block(said: Option<&str>) -> Option<Value> {
    said.map(|text| json!({"type": "text", "text": text}))
}

/// The first text block starts with `/` after leading blanks: the agent may
/// trim them and read a command (JavaScript's `trim` takes U+FEFF too).
pub(crate) fn may_read_as_slash(prompt: &[Value]) -> bool {
    let blank = |c: char| c.is_whitespace() || c == '\u{feff}';
    first_text(prompt).is_some_and(|text| text.trim_start_matches(blank).starts_with('/'))
}

/// The message is the `/compact` command, with or without an argument.
fn is_compact(prompt: &[Value]) -> bool {
    first_text(prompt)
        .and_then(|text| text.strip_prefix("/compact"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

fn first_text(prompt: &[Value]) -> Option<&str> {
    let block = prompt.iter().find(|block| block["type"] == "text")?;
    block["text"].as_str()
}

/// A user message's text and images as ACP blocks, its files left out:
/// what tells a slash command.
fn prompt_blocks(message: &Value, images: bool) -> Vec<Value> {
    let content = message.get("content").and_then(Value::as_array);
    let blocks: Vec<&Value> = content.into_iter().flatten().collect();
    uploads::plain(&blocks, images)
}

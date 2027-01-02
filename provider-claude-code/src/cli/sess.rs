//! What the worker keeps for each Chat conversation it runs, and for each
//! sub-agent (a child conversation of its own).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{mpsc, oneshot};

use crate::cli::chat_mode::ChatMode;
use crate::cli::hooks::futures_lite::BoxFuture;
use crate::cli::util::{BoundedMap, BoundedSet};

/// Bumped when the way `claude` starts changes: a session started otherwise
/// restarts at its next Chat turn.
pub const LAUNCH_VERSION: u32 = 1;

/// The version of a launch whose daemon forgot the background session
/// ([`Launch::forget`]): no [`LAUNCH_VERSION`], past or to come, is 0, so
/// such a launch fits no start with no flag, in any provider.
const FORGOTTEN: u32 = 0;

/// How the background session was started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Launch {
    pub version: u32,
    pub hooks: bool,
    pub stream: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The Claude Code account folder it was started in, whose daemon keeps
    /// its saved options (none: the worker's own folder). Another folder's
    /// daemon does not know it: it starts there with every flag again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<PathBuf>,
    /// Whether it was started with `--dangerously-skip-permissions`
    /// (`skip.rs`), from the turn or from `harness.claude_args`. None: it
    /// started before the setting, with the flags `harness.claude_args` gave
    /// it then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_permissions: Option<bool>,
    /// For one started before the setting (`skip_permissions` None):
    /// whether its transcript said it runs in `bypassPermissions` (the last
    /// mode it names, `skip::last_permission_mode`) when the worker read it,
    /// once. None: not read yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_seen: Option<bool>,
    /// A conversation rule that set a permission mode (accept edits) was
    /// removed, and the session stopped to drop it. Claude Code would
    /// resume it in the mode it last ran in (its daemon's saved flags, else
    /// its transcript), so the next start has the daemon forget it and
    /// passes the mode the remaining rules give (`rules.rs`
    /// `restart_mode`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mode_reset: bool,
    /// How long its held messages wait for the person, as its settings file
    /// says (`settings.rs`); 0 waits for good. None: Claude Code's own
    /// `dialogExpiry` decides, or the file said none yet when it started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_ms: Option<u64>,
    /// It was started on the conversation's own settings file, which says
    /// which conversation it is (`settings.rs`), not on the one they all
    /// shared before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_settings: bool,
    /// It was started as a conversation with limits (`limited.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    /// Where it was told to compact by itself (`window.rs`). None: Claude
    /// Code decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact: Option<crate::cli::window::AutoCompact>,
    /// The engine its shell was told (`III_URL` in its settings file). None:
    /// it was told none, or started before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_url: Option<String>,
    /// It was started as one that goes by the chat's permission mode
    /// (`handed_over.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follows: bool,
    /// The mode picked in the chat it was started in (`chat_mode.rs`). None:
    /// nobody had picked one, or it did not count here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChatMode>,
}

impl Launch {
    /// A daemon forgot the background session (`claude rm`: before a
    /// start with other permission flags, or a move) and nothing started
    /// since (that start stopped, or held): what this records is no longer
    /// saved anywhere, so the next start passes every flag again, whatever
    /// the turn asks. Resumed with none, Claude Code would run it without
    /// the worker's settings or the recorded permission flags. Said in
    /// `version` ([`FORGOTTEN`]), the field every provider that reads the
    /// record checks before a start with no flag: one rolled back to,
    /// which ignores a field it does not know, starts it with every flag
    /// too. The rest stays, for that start.
    pub fn forget(&mut self) {
        self.version = FORGOTTEN;
    }

    /// Whether [`Self::forget`] marked it.
    pub fn forgotten(&self) -> bool {
        self.version == FORGOTTEN
    }
}

/// What a Chat turn wants `claude` to run with.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Want {
    pub model: Option<String>,
    pub effort: Option<String>,
    /// The turn's `skip_permissions.on` (`skip.rs`); None from a harness
    /// that does not resolve the setting.
    pub skip_permissions: Option<bool>,
    /// The turn's `auto_compact` (`window.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_compact: Option<crate::cli::window::AutoCompact>,
    /// The mode picked in the turn's chat (`chat_mode.rs`).
    #[serde(default)]
    pub mode: Option<ChatMode>,
}

#[derive(Debug, Clone)]
pub struct Turn {
    pub id: String,
    /// The prompt for this turn reached the transcript (or there is none to wait for).
    pub prompt_seen: bool,
    /// The turn is a slash command.
    pub slash: bool,
    pub command_seen: bool,
    /// Opened for output Claude Code started by itself.
    pub wake: bool,
    pub started_at: u64,
    pub idle_since: Option<u64>,
    /// The Chat stopped the turn: nothing more is typed for it.
    pub stopping: bool,
    /// The turn types the person's message and has not yet: a failure now
    /// reports it `undelivered`, so the harness's retry hands it over again
    /// (chat-harnesses H23).
    pub untyped: bool,
    /// Claude Code ended its turn while a message sent into this one
    /// ([`Steer`]) was on its way: Claude Code runs it next, and this turn
    /// goes on until that ends.
    pub held: bool,
    /// What the turn wants `claude` to run with, for a turn that types its
    /// message: a run again after a sign-in error starts it the same way.
    pub want: Option<Want>,
    /// The transcript entry of the person's message the turn types, for a
    /// run again that types it (it never reached Claude Code).
    pub entry: Option<String>,
    /// The turn already ran again after a Claude Code sign-in error
    /// (`accounts.rs`): it does once, and a second one ends it.
    pub sign_in_retried: bool,
    /// From the end that found the sign-in error until the turn's message
    /// is typed again: a new turn that replaces it meanwhile reports it.
    pub recovering: bool,
    /// The account whose sign-in the turn runs again on, for its words.
    pub sign_in_label: Option<String>,
    /// A card opened before the turn typed its message, which waits behind
    /// it (`behind.rs`): only an agent's sub-agent's turn goes on then.
    pub behind: bool,
    /// The message it types waited behind a card, and is not the one the
    /// harness has for this turn: a failure before it is typed is not
    /// `undelivered`, and a retry types it (`unsent`).
    pub borrowed: bool,
    /// The message it types waited behind a card: how many turns failed
    /// before they typed it.
    pub waited: Option<u8>,
    /// Its message waited for a dialog (`wait_ready`): the person's words in
    /// the prompt are not sent with it.
    pub dialog: bool,
    /// The harness ran it when this worker started, and Claude Code does
    /// not: over, unless the harness is only now handing it over
    /// (`Worker::end_left_turn`).
    pub left: bool,
}

impl Turn {
    pub fn new(id: &str, now: u64) -> Self {
        Self {
            id: id.to_string(),
            prompt_seen: false,
            slash: false,
            command_seen: false,
            wake: false,
            started_at: now,
            idle_since: None,
            stopping: false,
            untyped: false,
            held: false,
            want: None,
            entry: None,
            sign_in_retried: false,
            recovering: false,
            sign_in_label: None,
            behind: false,
            borrowed: false,
            waited: None,
            dialog: false,
            left: false,
        }
    }

    /// Whether the turn is still at a message or a command of its own:
    /// nothing else goes into it.
    pub fn at_its_own(&self) -> bool {
        !self.behind && !self.held && (!self.prompt_seen || self.slash)
    }
}

/// A message the Chat sent into the running turn (chat-harnesses H24),
/// typed (or about to be) into Claude Code and not seen in its transcript
/// yet. Claude Code takes it at its next model step (a `queued_command`
/// attachment), or, when its turn ended first, runs it as its next prompt
/// (a user entry): either way it is matched by its text, so the Chat, which
/// has the message already, gets no second row and no turn of its own.
/// Saved with the conversation: a worker that restarts before Claude Code
/// runs it still knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Steer {
    /// The message's transcript entry.
    pub entry_id: String,
    /// The turn that took it.
    pub turn_id: String,
    /// What was typed; None while its attachments are saved (nothing is
    /// typed yet). In the form it is compared in.
    pub text: Option<String>,
    /// The same, as it was typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed: Option<String>,
    /// Claude Code's turn ended (a `turn_duration`, an interruption) since
    /// it was typed: Claude Code runs it right away, or never.
    #[serde(default)]
    pub held: bool,
}

/// An assistant message being mirrored from the transcript (blocks may come
/// in several lines with the same message id).
#[derive(Debug, Clone)]
pub struct Msg {
    pub entry_id: String,
    pub content: Vec<Value>,
    pub appended: bool,
    /// An append of it failed, and may have reached the Chat anyway: a later
    /// append is then a no-op on that entry, and the content follows in an update.
    pub append_failed: bool,
}

/// What a card's answer brings back.
#[derive(Debug, Clone, Default)]
pub struct CardAnswer {
    pub answers: Value,
    pub answer_text: Option<String>,
    pub dismissed: bool,
    /// The turn ended (or the conversation went away) before the answer.
    pub cancelled: bool,
    /// Cancelled because the person stopped the turn.
    pub stopped: bool,
    /// Cancelled because Claude Code went away: its card is withdrawn as
    /// `hook_gone`, any other cancelled one as `turn_stopped`.
    pub gone: bool,
    /// Who answered (`by.user` of `<ns>::harness::answer`, the device label).
    pub by: Option<String>,
}

/// How long a prompt the Chat sent may take to reach the transcript after a
/// card ended its turn; a prompt later than that was typed in the terminal.
pub const PROMPT_OWED_MS: u64 = 30_000;

/// A permission answer the worker could not give in Claude Code's terminal
/// (`permit.rs`): kept for `claude-code::permissions::retry-relay`.
#[derive(Debug, Clone)]
pub struct FailedRelay {
    pub question: String,
    pub tool: String,
    pub label: String,
    pub decision: crate::cli::permission::Decision,
    /// When the relay failed.
    pub at_ms: u64,
    /// The identity of the dialog the answer was for
    /// ([`crate::cli::pane::dialog_identity`]): Try again answers only it.
    pub dialog: Option<String>,
    /// How its dialog went, once known, while the harness has not taken the
    /// report ([`crate::cli::permit`] reports it again, never the keys).
    pub closed: Option<String>,
    /// Reports of `closed` the harness did not take, and when the next goes.
    pub reports: u32,
    pub next_report_ms: u64,
}

/// The most kept of [`Due`] in a conversation.
const DUE_KEPT: usize = 256;

/// A call of the harness about a message from another session, kept until it
/// is taken, over a restart too: how the message's card went, or the entry of
/// one Claude read. Each says the same however often it is sent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Due {
    pub function: String,
    pub payload: Value,
    /// Sent and not taken, how often the harness answered that with an
    /// error, and when it goes again (`u64::MAX`: on its way).
    #[serde(skip)]
    pub tries: u32,
    #[serde(skip)]
    pub refused: u32,
    #[serde(skip)]
    pub next_ms: u64,
}

impl Due {
    /// On its way at once: whoever makes it sends it ([`Worker::send_due`]).
    ///
    /// [`Worker::send_due`]: crate::cli::worker::Worker::send_due
    pub fn new(function: &str, payload: Value) -> Self {
        Self {
            function: function.into(),
            payload,
            tries: 0,
            refused: 0,
            next_ms: u64::MAX,
        }
    }

    /// A message Claude read, which goes after those read before it; how a
    /// card went waits for none.
    pub fn is_entry(&self) -> bool {
        self.function == "session::append"
    }

    /// The card or the entry it is about.
    pub fn about(&self) -> &str {
        let id = |key: &str| self.payload[key].as_str();
        id("question_id").or(id("entry_id")).unwrap_or_default()
    }

    pub fn is(&self, other: &Self) -> bool {
        self.function == other.function && self.payload == other.payload
    }
}

/// A permission Claude Code asked for with a card in the Chat, kept until
/// its terminal shows no dialog any more (`permit.rs`).
#[derive(Debug, Clone)]
pub struct Asked {
    pub question: String,
    pub tool: String,
    pub input: Value,
    pub label: String,
    /// What the person answered, and when; None while the card waits (or
    /// when it went without an answer).
    pub answer: Option<(crate::cli::permission::Decision, u64)>,
}

/// An MCP call Claude Code made, and which has not ended.
#[derive(Debug, Clone)]
pub struct OpenCall {
    pub id: String,
    pub tool: String,
    pub input: Value,
}

pub struct Pending {
    pub request: Value,
    pub tx: Option<oneshot::Sender<Option<CardAnswer>>>,
}

/// A card's answer that waits for the card's hook to come back.
pub struct EarlyAnswer {
    pub question: String,
    pub answer: CardAnswer,
    /// Told once the hook has it.
    pub taken: oneshot::Sender<()>,
}

/// Runs a session's Chat writes one after another, in order.
#[derive(Clone)]
pub struct Chain(mpsc::UnboundedSender<BoxFuture<()>>);

impl Chain {
    pub fn new() -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<BoxFuture<()>>();
        tokio::spawn(async move {
            while let Some(task) = rx.recv().await {
                task.await;
            }
        });
        Self(tx)
    }

    /// Queues `task` after the earlier ones; the receiver resolves when it ran.
    pub fn push(&self, task: BoxFuture<()>) -> oneshot::Receiver<()> {
        let (done_tx, done_rx) = oneshot::channel();
        let _ = self.0.send(Box::pin(async move {
            task.await;
            let _ = done_tx.send(());
        }));
        done_rx
    }
}

impl Default for Chain {
    fn default() -> Self {
        Self::new()
    }
}

pub struct LastEnd {
    pub at: u64,
    pub wake: bool,
}

pub struct Sess {
    pub session_id: String,
    pub cwd: String,
    /// The background session's short id (`claude attach <bg>`), once started.
    pub bg: Option<String>,
    /// Claude Code's session UUID (its transcript's name).
    pub claude_session_id: Option<String>,
    pub offset: u64,
    pub started: bool,
    pub launch: Option<Launch>,
    /// The Claude Code account the harness named for the last turn
    /// (`accounts.rs`); none runs as Claude Code's own sign-in.
    pub account: Option<crate::cli::accounts::SessAccount>,
    /// The folder Claude Code runs in for this conversation (`folder.rs`):
    /// its account's, or none for the worker's own. Its transcript, and its
    /// background session's daemon, are there.
    pub config_dir: Option<PathBuf>,
    // Runtime only.
    /// Why the running turn fails, noticed before it ends.
    pub failure: Option<crate::cli::accounts::Failure>,
    pub partial: Vec<u8>,
    pub busy: bool,
    pub turn: Option<Turn>,
    /// The message of the last turn the worker types, until it is typed: a
    /// retry (H23) of a turn that failed before handing it over types it
    /// rather than `continue`.
    pub unsent: Option<Value>,
    /// The `user_entry_id` of the last message typed into Claude Code: the
    /// harness hands it over again when its start call timed out after this
    /// worker typed it, and Claude Code then continues instead.
    pub typed_entry: Option<String>,
    /// What its Claude Code session has to hear of the conversation before it
    /// (`earlier.rs`).
    pub earlier: Option<crate::cli::earlier::Owed>,
    /// It has heard that, and the harness does not know yet.
    pub heard: bool,
    /// Held while Claude Code starts or restarts for the conversation: one
    /// launch at a time, which owns the background session and its pane.
    pub launching: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Held by a Try again (`permit.rs`): one at a time, so a second waits
    /// for the first's outcome instead of reading one off the screen.
    pub retrying: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// Messages sent into the running turn that Claude Code has not shown
    /// in its transcript yet, oldest first.
    pub steers: Vec<Steer>,
    /// Types them one after another, in the order they were taken: two
    /// typed at once would mix, and Claude Code reads them in typing order.
    pub typing: Chain,
    /// Names on their way to the harness (`named.rs`), which the transcript
    /// does not wait for.
    pub naming: Chain,
    /// Chat turns on the way for something that already runs in Claude Code
    /// (a prompt typed in the terminal, a wake): idempotency keys, oldest first.
    pub external: VecDeque<String>,
    pub messages: BoundedMap<String, Msg>,
    /// Tool call id -> the function id the Chat shows.
    pub calls: BoundedMap<String, String>,
    /// The `SendMessage` calls not answered yet, by call id (`peer.rs`).
    pub sends: BoundedMap<String, crate::cli::peer::Going>,
    /// The transcript's reader looks up who got a message, until then at
    /// most: a reply waits for that too (`catch_up`).
    pub looks_until: Option<tokio::time::Instant>,
    /// Model messages the stream proxy wrote; the transcript fills in only what it missed.
    pub streamed: BoundedSet<String>,
    pub chain: Chain,
    /// Question cards waiting for the person, oldest first.
    pub asks: Vec<(String, Pending)>,
    /// Answers that were here before their hook ([`EarlyAnswer`]).
    pub early_answers: Vec<EarlyAnswer>,
    pub waking: bool,
    /// What the last wake said in the Chat.
    pub woke_for: Option<String>,
    /// Claude Code finished (turn_duration) before the Chat's turn for it started.
    pub ended_without_turn: bool,
    pub last_activity: u64,
    pub last_child_scan: u64,
    pub last_end: Option<LastEnd>,
    /// The turn left behind that ended ([`Turn::left`]): not accepted any
    /// more, should the harness hand it over only now.
    pub left_ended: Option<String>,
    pub quiet_until: u64,
    pub compacted_at: u64,
    /// Following a transcript Claude Code also rewrites in place (it shortens
    /// old lines): the last bytes read, to notice a rewrite, and what was
    /// handled, so a reread repeats nothing.
    pub tail_bytes: Option<Vec<u8>>,
    pub seen: BoundedSet<String>,
    pub last_ts: Option<String>,
    /// While set, entries not newer than this timestamp were handled
    /// already: a reread of a rewritten transcript, or a copy of the session
    /// (another model) whose transcript starts with the conversation so far,
    /// and may be written over several reads. Cleared by the first newer entry.
    pub floor: Option<String>,
    /// Agent id -> the child conversation's session id.
    pub children: Vec<(String, String)>,
    /// Agent ids of the sub-agents whose child conversation the person
    /// deleted: Claude Code keeps their files, and a scan must not open
    /// them again.
    pub deleted_children: Vec<String>,
    /// Its background sessions that `claude rm` was not to forget
    /// (`forget_bg`): their daemons may still list them.
    pub left: Vec<Left>,
    /// An iii agent started this conversation as its sub-agent
    /// (`delegated.rs`): it never runs with more permission than the
    /// person's own conversations.
    pub delegated: bool,
    /// Whether it is still this worker's to write into (`whose.rs`).
    pub whose: crate::cli::whose::Whose,
    /// When the chat was last handed over to Claude Code (ms), as the harness
    /// says it: what is here of it from before that is over.
    pub handed_over_at: Option<i64>,
    /// The harness holds its iii calls to limits (`limited.rs`).
    pub limited: bool,
    /// It was handed over and asks as the chat's permission mode says
    /// (`handed_over.rs`).
    pub follows: Option<crate::cli::handed_over::Follows>,
    /// What was said aloud in it and Claude Code has not read, for the hook of
    /// its next prompt ([`crate::cli::turns::keep_said`]).
    pub said: Option<String>,
    /// What its client tells Claude Code about it, after the iii note in the
    /// system prompt (chat-harnesses Part 9, H47). Claude Code keeps the
    /// system prompt of the conversation's first request until it compacts
    /// (2.1.358), so another text restarts nothing.
    pub instructions: Option<String>,
    // Sub-agents only.
    pub parent: Option<String>,
    pub agent_id: Option<String>,
    pub file: Option<PathBuf>,
    pub seeded: bool,
    pub done: bool,
    /// When it finished; 0 when it stopped without finishing.
    pub done_at: u64,
    pub title: Option<String>,
    pub ready: bool,
    /// Finished, and restored after Claude Code wrote it while this worker
    /// was away: the next scan looks at it although nothing is left to read.
    pub wrote_while_away: bool,
    /// When the conversation's stored status was last read back, or set to
    /// `working` (`keep_child_working`).
    pub status_checked_at: u64,
    /// When a turn whose prompt Claude Code has not shown last asked the
    /// daemon whether the session still runs (`turns.rs`, `liveness`).
    pub alive_checked_at: u64,
    /// Claude Code copied the conversation to another account (`owner.rs`)
    /// and the copy's Claude session id is not known yet: the first hook,
    /// request or listing that names an unknown id for it is the copy's.
    pub copy_pending: bool,
    // Conversations only.
    /// Its background shells and monitors, its sub-agents' included (H26).
    pub background: crate::cli::background::Tracker,
    /// Permission answers left in the terminal, newest last (at most 8).
    pub failed_relays: Vec<FailedRelay>,
    /// The permissions asked for whose dialog may still show, oldest first.
    pub asked: Vec<Asked>,
    /// The MCP calls that have not ended, its sub-agents' included, as the
    /// transcripts tell them.
    pub open_calls: Vec<OpenCall>,
    /// The open calls (tool and input) whose dialog got its answer here.
    pub given: Vec<(String, Value)>,
    /// PermissionRequest hooks waiting for an answer (no terminal card meanwhile).
    pub hooks_in_flight: u32,
    /// The open terminal card (`cc_term_…`) and the dialog it is about.
    pub term_card: Option<(String, String)>,
    /// The dialog (its identity) whose options the Chat could not choose, or
    /// the person turned down there: its next card is for the terminal.
    pub term_by_hand: Option<String>,
    /// The harness opened no card while another waits (`stale_turn`: one from
    /// before 1.28 opens none with no turn running), until none does.
    pub none_beside: bool,
    /// Looks in a row that did not find the terminal card's dialog: one
    /// may miss a dialog that still waits (a redraw drawn halfway, a hint
    /// in place of its footer for a moment), so it went on the second.
    pub term_missed: u32,
    /// The message of another session Claude Code holds, and its card
    /// (`message.rs`).
    pub held: Option<crate::cli::message::Held>,
    /// A held message's dialog seen on one look, and when.
    pub held_look: Option<(crate::cli::held::Dialog, u64)>,
    /// Messages delivered here whose transcript line is still to come.
    pub let_through: Vec<crate::cli::peer::Given>,
    /// Messages Claude Code let go of because its setting accepts all, whose
    /// transcript line is still to come.
    pub released: Vec<crate::cli::peer::Holding>,
    /// The prompt Claude Code answers is a message from another session,
    /// whose line has not been read yet.
    pub peer_prompt: bool,
    /// What the harness has to take and has not yet.
    pub due: Vec<Due>,
    /// Transcript lines about such messages, from while the worker was away
    /// and not handled yet.
    pub away: Vec<Value>,
    /// The last prompt Claude Code read, by the id it gives each turn of its
    /// own (`turnPromptId`, a hook's `prompt_id`), and when.
    pub prompt: Option<(String, u64)>,
    /// What the Chat typed last, while Claude Code may put it back in its
    /// prompt (`put_back.rs`).
    pub typed: Option<crate::cli::put_back::Typed>,
    /// The number Claude Code gave the last long paste from the Chat.
    pub pasted: Option<u32>,
    /// The person's words in the prompt kept a message from being sent, and
    /// keep the next ones too (`Pane::keeps_words`).
    pub kept: Arc<AtomicBool>,
    /// A Stop came while a held message's dialog was up, where Escape would
    /// decline the message: Claude stops at its next tool call, or once the
    /// dialog went. Only in the turn of its own it ran then.
    pub stop_owed: Option<crate::cli::message::Owed>,
    /// Since when the pane shows a dialog no card is about.
    pub dialog_since: Option<(u64, String)>,
    /// When the person last stopped a turn (`<ns>::harness::cancel`): a hook
    /// Claude Code drops just after went with the Stop, not with its worker.
    pub stopped_ms: u64,
    /// When a card ended the asking turn before its prompt reached the
    /// transcript (the hook can beat it): the next prompt there, within
    /// [`PROMPT_OWED_MS`], is the Chat's, not one typed in the terminal.
    pub prompt_owed: Option<u64>,
    /// The launch only waits for Claude Code's prompt (`turns.rs` `wait_ready`).
    pub ready_wait: bool,
    /// Messages typed once Claude Code's question is answered (`behind.rs`).
    pub behind: Vec<crate::cli::behind::Behind>,
    /// A turn failed before it typed the first of them: they wait for the
    /// next turn, which starts Claude Code if it does not run.
    pub behind_failed: bool,
    /// That next turn came.
    pub behind_starts: bool,
    /// The launch under way is for the message a folder's card held back
    /// (`unsent`), whatever turn runs, and what that one wanted.
    pub owes_unsent: Option<Want>,
    /// Looks in a row that found the prompt free for them.
    pub behind_looks: u8,
    /// Since when neither the prompt nor a dialog showed.
    pub behind_blind: Option<u64>,
    /// A restart the turns want waits for Claude Code to be idle, and the
    /// Chat was told so (once, until it happens).
    pub restart_held_told: bool,
    /// A move to another account waits (D392), and the Chat was told so:
    /// the account in use it was to move to (`in_use.rs`). Told again for
    /// another account.
    pub move_held_told: Option<String>,
    /// The account Claude Code runs on, and whether the conversation's
    /// metadata says so yet (D390, `in_use.rs`).
    pub in_use: crate::cli::in_use::InUse,
    /// "Switch now" stops what holds a move (`switch.rs`), as many as run:
    /// what the stop causes opens no Chat turn meanwhile, and any other
    /// wake waits in [`Self::wake_after_switch`].
    pub switching: u32,
    /// The tasks a stop for a switch ends (sub-agents' ids, background
    /// commands'), each until when (ms): what Claude Code says of them opens
    /// no turn, also after the switch, until their end is told or the time
    /// is over.
    pub stop_tasks: std::collections::HashMap<String, u64>,
    /// The stop of a switch typed into Claude Code (Escape for its answer,
    /// its stop of sub-agents): its output until the switch ends is what
    /// the stop caused.
    pub stop_output: bool,
    /// The wakes that came during a switch, each reason once: their turn
    /// opens once the switch ends.
    pub wake_after_switch: Vec<String>,
    /// One "Switch now" at a time; a second one waits for the first.
    pub switch: std::sync::Arc<tokio::sync::Mutex<()>>,
    /// The account a "Switch now" stopped Claude Code for and has not
    /// started it on yet: the worker's next start finishes it.
    pub switch_to: Option<crate::cli::accounts::SessAccount>,
    /// The last "Switch now" that answered: to which account, how many had
    /// answered then, and its answer, for one that waited for it.
    pub last_switch: Option<(String, u64, Value)>,
    /// What a "Switch now" stopped before Claude Code starts on the new
    /// account: the start's notice names it (D391).
    pub switch_ended: Option<crate::cli::in_use::Ended>,
    /// Claude Code's sign-in error in a wake whose Chat turn had not come
    /// yet: that turn fails on it when it comes (D396).
    pub early_failure: Option<crate::cli::accounts::Failure>,
    /// The name the harness was last given (`named.rs`).
    pub named: crate::cli::named::Named,
    /// The attachments saved for it, while they are as they were saved.
    pub copies: Vec<crate::cli::attachments::SavedCopy>,
    /// The Claude session `/bg` moved this one to in the person's terminal,
    /// while nothing was said there: [`Self::claude_session_id`] has the
    /// conversation until then, and [`Self::bg`] is this one's (`adopt.rs`).
    pub moved_to: Option<String>,
    /// Its session began outside the Chat, and the worker has not started it
    /// yet: the conversation only follows it (`adopt.rs`).
    pub outside: bool,
}

impl Sess {
    pub fn new(session_id: &str, cwd: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            cwd: cwd.to_string(),
            bg: None,
            claude_session_id: None,
            offset: 0,
            started: false,
            launch: None,
            account: None,
            config_dir: None,
            failure: None,
            partial: Vec::new(),
            busy: false,
            turn: None,
            unsent: None,
            typed_entry: None,
            earlier: None,
            heard: false,
            launching: Default::default(),
            retrying: Default::default(),
            steers: Vec::new(),
            typing: Chain::new(),
            naming: Chain::new(),
            external: VecDeque::new(),
            messages: BoundedMap::new(200),
            calls: BoundedMap::new(2_000),
            sends: BoundedMap::new(2_000),
            looks_until: None,
            streamed: BoundedSet::new(500),
            chain: Chain::new(),
            asks: Vec::new(),
            early_answers: Vec::new(),
            waking: false,
            woke_for: None,
            ended_without_turn: false,
            last_activity: 0,
            last_child_scan: 0,
            last_end: None,
            left_ended: None,
            quiet_until: 0,
            compacted_at: 0,
            tail_bytes: None,
            seen: BoundedSet::new(20_000),
            last_ts: None,
            floor: None,
            children: Vec::new(),
            deleted_children: Vec::new(),
            left: Vec::new(),
            delegated: false,
            whose: Default::default(),
            handed_over_at: None,
            limited: false,
            follows: None,
            instructions: None,
            said: None,
            parent: None,
            agent_id: None,
            file: None,
            seeded: false,
            done: false,
            done_at: 0,
            title: None,
            ready: false,
            wrote_while_away: false,
            status_checked_at: 0,
            alive_checked_at: 0,
            copy_pending: false,
            background: Default::default(),
            failed_relays: Vec::new(),
            asked: Vec::new(),
            open_calls: Vec::new(),
            given: Vec::new(),
            hooks_in_flight: 0,
            stopped_ms: 0,
            prompt_owed: None,
            ready_wait: false,
            behind: Vec::new(),
            owes_unsent: None,
            behind_failed: false,
            behind_starts: false,
            behind_looks: 0,
            behind_blind: None,
            restart_held_told: false,
            move_held_told: None,
            in_use: Default::default(),
            switching: 0,
            stop_tasks: Default::default(),
            stop_output: false,
            wake_after_switch: Vec::new(),
            switch: Default::default(),
            switch_to: None,
            last_switch: None,
            switch_ended: None,
            early_failure: None,
            named: Default::default(),
            copies: Vec::new(),
            moved_to: None,
            outside: false,
            term_card: None,
            held: None,
            held_look: None,
            let_through: Vec::new(),
            released: Vec::new(),
            peer_prompt: false,
            due: Vec::new(),
            away: Vec::new(),
            prompt: None,
            typed: None,
            pasted: None,
            kept: Default::default(),
            stop_owed: None,
            term_by_hand: None,
            none_beside: false,
            term_missed: 0,
            dialog_since: None,
        }
    }

    /// Its transcript is another now, which starts with the conversation so
    /// far: read from the start, skipping what was handled.
    pub fn read_from_the_start(&mut self) {
        self.offset = 0;
        self.partial.clear();
        self.tail_bytes = None;
        self.floor = self.last_ts.clone();
    }

    /// The conversation goes on without its Claude Code session: the next
    /// turn starts a new one. What is the conversation's own stays: its
    /// folder and account, how it was launched (a turn that names no option
    /// keeps it), what the harness still has to take, and the locks and queues
    /// others may hold. Its sub-agents are over with the session: their
    /// conversations stay in the Chat, and a restart no longer follows them.
    pub fn start_over(&mut self) {
        let mut next = Self::new(&self.session_id, &self.cwd);
        next.account = self.account.take();
        next.config_dir = self.config_dir.take();
        next.launch = self.launch.take();
        if let Some(launch) = next.launch.as_mut() {
            launch.forget();
        }
        next.in_use = std::mem::take(&mut self.in_use);
        next.children = std::mem::take(&mut self.children);
        next.deleted_children = std::mem::take(&mut self.deleted_children);
        next.left = std::mem::take(&mut self.left);
        next.delegated = self.delegated;
        next.limited = self.limited;
        next.follows = self.follows;
        next.handed_over_at = self.handed_over_at;
        next.instructions = self.instructions.take();
        next.named = std::mem::take(&mut self.named);
        next.background = std::mem::take(&mut self.background);
        next.due = std::mem::take(&mut self.due);
        next.failed_relays = std::mem::take(&mut self.failed_relays);
        next.launching = self.launching.clone();
        next.retrying = self.retrying.clone();
        next.switch = self.switch.clone();
        next.last_switch = self.last_switch.take();
        std::mem::swap(&mut next.typing, &mut self.typing);
        std::mem::swap(&mut next.naming, &mut self.naming);
        std::mem::swap(&mut next.chain, &mut self.chain);
        next.last_activity = self.last_activity;
        next.stopped_ms = self.stopped_ms;
        *self = next;
    }

    /// The name used in logs.
    pub fn label(&self) -> String {
        match (&self.parent, &self.agent_id, &self.bg) {
            (Some(_), Some(agent), _) => format!("sub-agent {agent}"),
            (_, _, Some(bg)) => format!("bg {bg}"),
            _ => format!("conversation {}", self.session_id),
        }
    }

    pub fn turn_id(&self) -> Option<String> {
        self.turn.as_ref().map(|t| t.id.clone())
    }

    /// Keeps `due` until the harness takes it.
    pub fn keep_due(&mut self, due: Due) {
        self.due.push(due);
        if self.due.len() > DUE_KEPT {
            let lost = self.due.remove(0);
            tracing::warn!(session = %self.session_id, function = %lost.function, about = lost.about(), "too much waits for the harness: the oldest is let go of");
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SavedState {
    #[serde(default)]
    pub sessions: Vec<SavedSession>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted: Vec<Deleted>,
    /// What the person answered about the sessions in their terminals.
    #[serde(
        default,
        skip_serializing_if = "crate::cli::terminals::Terminals::is_default"
    )]
    pub terminals: crate::cli::terminals::Terminals,
}

/// A background session a daemon may still list, and start again on its
/// conversation's settings file (`settings.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    /// The Claude Code folder of its daemon.
    pub folder: PathBuf,
    pub bg: String,
}

/// A deleted conversation, for as long as sessions of it are left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deleted {
    pub session_id: String,
    /// For its settings file, written again at each boot.
    #[serde(default)]
    pub delegated: bool,
    pub left: Vec<Left>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SavedSession {
    pub session_id: String,
    pub cwd: String,
    #[serde(default)]
    pub bg: Option<String>,
    #[serde(default)]
    pub claude_session_id: Option<String>,
    #[serde(default)]
    pub offset: u64,
    #[serde(default)]
    pub started: bool,
    #[serde(default)]
    pub calls: Vec<(String, String)>,
    #[serde(default)]
    pub launch: Option<Launch>,
    #[serde(default)]
    pub last_ts: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::cli::accounts::SessAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<PathBuf>,
    #[serde(default)]
    pub children: Vec<SavedChild>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deleted_children: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<Left>,
    /// An iii agent's sub-agent (`delegated.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delegated: bool,
    /// [`Sess::earlier`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<crate::cli::earlier::Owed>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heard: bool,
    /// A conversation with limits (`limited.rs`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<crate::cli::handed_over::Follows>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_over_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// Messages sent into the turn that Claude Code had not shown yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steers: Vec<Steer>,
    /// Its background shells and monitors (H26): what runs, then the
    /// newest ended.
    #[serde(
        default,
        skip_serializing_if = "crate::cli::background::Tracker::is_empty"
    )]
    pub background: crate::cli::background::Tracker,
    /// The account its Claude Code runs on, and whether its metadata says
    /// so yet (D390).
    #[serde(default, skip_serializing_if = "crate::cli::in_use::InUse::is_empty")]
    pub in_use: crate::cli::in_use::InUse,
    /// A "Switch now" stopped Claude Code for this account and had not
    /// started it there yet (`switch.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_to: Option<crate::cli::accounts::SessAccount>,
    /// Messages that wait for Claude Code's question (`behind.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub behind: Vec<crate::cli::behind::Behind>,
    /// The message of another session its terminal asks about (`message.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<crate::cli::message::Held>,
    /// Messages delivered here that the transcript had not shown yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub let_through: Vec<crate::cli::peer::Given>,
    /// [`Sess::prompt`], [`Sess::typed`] and [`Sess::stop_owed`]: Claude Code
    /// goes on while the worker is away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<(String, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed: Option<crate::cli::put_back::Typed>,
    /// Where a worker before `typed` kept a `!` command.
    #[serde(default, skip_serializing)]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pasted: Option<u32>,
    /// [`Sess::kept`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_owed: Option<crate::cli::message::Owed>,
    /// [`Sess::away`]: `offset` is past them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub away: Vec<Value>,
    /// [`Sess::due`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub due: Vec<Due>,
    /// [`Sess::copies`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copies: Vec<crate::cli::attachments::SavedCopy>,
    /// [`Sess::moved_to`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// [`Sess::outside`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SavedChild {
    pub agent_id: String,
    pub session_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub last_ts: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// provider-claude-code as of 1c3e03b06 (released as 0.9.1): its launch
    /// record and its decision to resume a session with no flag, copied as
    /// they were (`sess.rs`; `skip.rs`; `turns.rs`, `ensure_claude_for`),
    /// with what they read of the turn passed in. Frozen: never changed with
    /// the code above.
    mod at_1c3e03b06 {
        use std::path::PathBuf;

        use serde::Deserialize;

        pub const LAUNCH_VERSION: u32 = 1;
        const FLAG: &str = "--dangerously-skip-permissions";

        #[derive(Debug, Clone, PartialEq, Deserialize)]
        pub struct Launch {
            pub version: u32,
            pub hooks: bool,
            pub stream: bool,
            pub model: Option<String>,
            pub effort: Option<String>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub config_dir: Option<PathBuf>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub skip_permissions: Option<bool>,
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub skip_seen: Option<bool>,
            #[serde(default, skip_serializing_if = "std::ops::Not::not")]
            pub mode_reset: bool,
        }

        /// What `ensure_claude_for` read of the turn: `Want`'s fields.
        pub struct Want {
            pub model: Option<String>,
            pub effort: Option<String>,
            pub skip_permissions: Option<bool>,
        }

        fn in_args(claude_args: &[String]) -> bool {
            claude_args.iter().any(|a| a == FLAG)
        }

        fn runs_skipping(launch: Option<&Launch>, delegated: bool) -> bool {
            !delegated
                && launch.is_some_and(|l| l.skip_permissions.or(l.skip_seen).unwrap_or(false))
        }

        fn wanted(on: bool, delegated: bool, claude_args: &[String]) -> bool {
            !delegated && (on || in_args(claude_args))
        }

        fn fits(
            want: Option<bool>,
            launch: Option<&Launch>,
            delegated: bool,
            claude_args: &[String],
        ) -> bool {
            want.is_none_or(|on| {
                launch.is_none()
                    || wanted(on, delegated, claude_args) == runs_skipping(launch, delegated)
            })
        }

        /// `resume_as_it_was`: true, it ran `bg::start(.., Some(uuid), &[])`
        /// for a session with a transcript, no flag at all.
        pub fn resume_as_it_was(
            launch: Option<Launch>,
            want: &Want,
            folder: Option<PathBuf>,
            wanted: Option<PathBuf>,
            delegated: bool,
            claude_args: &[String],
        ) -> bool {
            let moving = folder != wanted;
            let fits_folder = !moving && launch.as_ref().is_some_and(|l| l.config_dir == wanted);
            let fits_flags = launch.as_ref().is_some_and(|l| {
                l.version == LAUNCH_VERSION
                    && want
                        .model
                        .as_ref()
                        .is_none_or(|m| Some(m) == l.model.as_ref())
                    && want
                        .effort
                        .as_ref()
                        .is_none_or(|e| Some(e) == l.effort.as_ref())
            });
            let fits_skip = fits(
                want.skip_permissions,
                launch.as_ref(),
                delegated,
                claude_args,
            );
            let fits_mode = launch.as_ref().is_none_or(|l| !l.mode_reset);
            fits_flags && fits_folder && fits_skip && fits_mode
        }
    }

    // Prevents: a provider rolled back to one from before the mark (0.9.1)
    // resuming with no flag a session whose daemon forgot it, as it ignores
    // a field it does not know: Claude Code would run without the worker's
    // settings or the recorded permission flags (PR #2313 review).
    #[test]
    fn a_forgotten_launch_starts_with_every_flag_in_a_provider_from_before_the_mark() {
        let folder = Some(PathBuf::from("/home/dev/.claude-accounts/work"));
        let mut launch = Launch {
            version: LAUNCH_VERSION,
            hooks: true,
            stream: true,
            model: Some("opus".into()),
            effort: Some("high".into()),
            config_dir: folder.clone(),
            skip_permissions: Some(true),
            skip_seen: None,
            mode_reset: false,
            waits_ms: None,
            own_settings: true,
            limited: false,
            auto_compact: None,
            engine_url: None,
            follows: false,
            mode: None,
        };
        // What sessions.json holds, read by that provider.
        let read_there = |launch: &Launch| -> at_1c3e03b06::Launch {
            serde_json::from_slice(&serde_json::to_vec(launch).unwrap()).unwrap()
        };
        // Every turn in the same folder: asking nothing, or what the start
        // recorded.
        let turns = [
            (None, None, None),
            (None, None, Some(true)),
            (Some("opus"), Some("high"), None),
            (Some("opus"), Some("high"), Some(true)),
        ];
        let resumes_with_no_flag = |launch: &at_1c3e03b06::Launch| -> Vec<bool> {
            turns
                .iter()
                .map(|(model, effort, skip)| {
                    let want = at_1c3e03b06::Want {
                        model: model.map(str::to_string),
                        effort: effort.map(str::to_string),
                        skip_permissions: *skip,
                    };
                    at_1c3e03b06::resume_as_it_was(
                        Some(launch.clone()),
                        &want,
                        folder.clone(),
                        folder.clone(),
                        false,
                        &[],
                    )
                })
                .collect()
        };
        // One a daemon holds: resumed with no flag, by every such turn (the
        // record is the same version as theirs: a new LAUNCH_VERSION, which
        // they restart every session for, needs this test seen again).
        const _: () = assert!(LAUNCH_VERSION == at_1c3e03b06::LAUNCH_VERSION);
        assert!(
            resumes_with_no_flag(&read_there(&launch))
                .iter()
                .all(|plain| *plain)
        );
        launch.forget();
        assert!(launch.forgotten());
        let bytes = serde_json::to_vec(&launch).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.contains(r#""version":0"#), "{text}");
        assert!(!text.contains("forgotten"), "{text}");
        let there: at_1c3e03b06::Launch = serde_json::from_slice(&bytes).unwrap();
        assert!(resumes_with_no_flag(&there).iter().all(|plain| !plain));
        // The rest as it was, for the start with every flag.
        assert_eq!(
            (
                there.model.as_deref(),
                there.effort.as_deref(),
                there.skip_permissions,
                there.config_dir.as_ref()
            ),
            (Some("opus"), Some("high"), Some(true), folder.as_ref())
        );
        // This provider reads the mark back.
        let again: Launch = serde_json::from_slice(&bytes).unwrap();
        assert!(again.forgotten());
    }
}

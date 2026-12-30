//! Application state and everything that changes it: keys, live engine
//! events and the answers to background calls. Drawing lives in `ui`.

pub(crate) mod browse;
pub(crate) mod changes;
pub(crate) mod connect;
pub(crate) mod drafts;
mod field;
mod keys;
mod modes;
mod outbox;
mod paste;
pub(crate) mod preview;
mod sessions;
pub(crate) mod workspace;
use workspace::PaneRequest;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

pub(crate) use self::field::ComposerOwner;
use self::field::Field;
use self::modes::{AfterWrite, Discovery, Gate, GateDiscovery, ModeGate, ModeWrites, PICK_NOTICE};
use self::outbox::{HELD_PREFIX, Held, Outbox, Submissions};
use self::sessions::SessionBook;
use crate::composer::Composer;
use crate::engine::{Engine, SLOW_CALL_TIMEOUT_MS, Subscription, session_filter};
use crate::event::{AppEvent, ModeWrite, Reply, Topic};
use crate::images::{self, ImageStore, MAX_IMAGES_PER_MESSAGE, PastedImage};
use crate::model::{
    AgentInfo, Approval, AskLookup, AskQuestion, ContextReport, Entry, Item, ModelInfo,
    ProviderInfo, QueuedMessage, SessionMeta, SkillInfo, StatusReport, TailPage, Tone, Transcript,
    TreeNode, build_items, entries_from, pending_ask,
};
use crate::text::{self, now_ms};
use crate::traces::{SpanNode, TraceSummary, TracesState};
use crate::ui::{Highlight, TranscriptCache};

/// The structural floor the console sends too: everything through
/// `agent_call`, minus the control plane a chat must not drive.
const FUNCTION_DENY: &[&str] = &[
    "approval::*",
    "configuration::register",
    "configuration::ensure",
    "shell::workspace::*",
];

pub const PERMISSION_MODES: [&str; 3] = ["manual", "auto", "full"];

pub const EFFORTS: &[&str] = &[
    "default", "off", "minimal", "low", "medium", "high", "xhigh",
];

const SLASH_COMMANDS: &[(&str, &str)] = &[
    ("/compact", "summarise the conversation and free context"),
    ("/new", "new conversation"),
    ("/connect", "connect a model provider"),
    ("/model", "switch model"),
    ("/effort", "reasoning effort"),
    ("/agent", "agent profile of the next conversation"),
    ("/tree", "sub-agents of this conversation"),
    ("/traces", "trace explorer"),
    ("/rename", "rename the conversation"),
    ("/fork", "fork the conversation"),
    ("/help", "keyboard shortcuts"),
    ("/commands", "list and search commands"),
    ("/quit", "quit"),
];

const COMMANDS: &[(&str, &str, &str)] = &[
    ("new", "New conversation", "Ctrl-N  :new"),
    (
        "sessions",
        "Search conversations and messages",
        "Ctrl-S  :sessions",
    ),
    ("edit", "Open conversation by ID", ":edit <session>  (:e)"),
    ("connect", "Connect a model provider", ":connect"),
    ("model", "Switch model", "Ctrl-P  :model"),
    ("effort", "Reasoning effort", ":effort"),
    ("agent", "Agent profile (next conversation)", ":agent"),
    ("compact", "Compact the conversation", ":compact"),
    ("tree", "Sub-agents of this conversation", "Ctrl-G  :tree"),
    ("parent", "Go to the parent session", ":parent"),
    ("traces", "Traces", "Ctrl-T  :traces"),
    ("traces this", "Traces of this conversation", ":traces this"),
    ("approvals", "Pending approvals", ":approvals"),
    ("queue", "Remove a queued message", ":queue"),
    ("rename", "Rename the conversation", ":rename"),
    ("artifacts", "Conversation artifacts", "F2  :artifacts"),
    ("changes", "Review edits in this turn", ":changes"),
    ("side", "Open a side chat in a second pane", ":side"),
    ("summarize", "Summarize this side chat", ":summarize"),
    (
        "bring-back",
        "Bring its summary to the parent draft",
        ":bring-back",
    ),
    (
        "side-keep",
        "Keep side chat as a conversation",
        ":side-keep",
    ),
    ("side-close", "Close side chat and return", ":side-close"),
    ("fork", "Fork the conversation", ":fork"),
    ("delete", "Delete the conversation", ":delete"),
    ("stop", "Stop the turn", "Ctrl-C  :stop"),
    ("reload", "Reload", ":reload"),
    (
        "permissions",
        "Choose a permission mode",
        ":permissions <mode>  (:perm)",
    ),
    (
        "sidebar",
        "Show or hide the conversation list",
        "Ctrl-W o  :sidebar",
    ),
    (
        "commands",
        "List and search commands",
        "Ctrl-K  :commands  (:palette)",
    ),
    ("help", "Keyboard shortcuts", "F1  :help"),
    ("quit", "Quit", ":quit  (:q)"),
];

#[derive(Clone)]
pub struct Config {
    pub cwd: String,
    pub session: Option<String>,
    pub model: Option<String>,
    pub agent: String,
    pub vim: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Composer,
    Transcript,
    Sidebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Insert,
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Chat,
    Traces,
}

pub struct Notice {
    pub text: String,
    pub tone: Tone,
    at: Instant,
}

#[derive(Debug, Clone)]
pub struct PickItem {
    pub label: String,
    pub detail: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Command,
    Provider,
    Model,
    Effort,
    Agent,
    Tree,
    SubAgents,
    Queue,
    Session,
    Artifacts,
    Changes,
}

pub struct Picker {
    pub title: String,
    pub items: Vec<PickItem>,
    pub query: String,
    pub sel: usize,
    pub purpose: Purpose,
    pub status: String,
    pub ticket: u64,
    pub opened: Instant,
    image_entry: Option<String>,
    back: Option<Box<Picker>>,
}

impl Picker {
    fn new(title: &str, purpose: Purpose, items: Vec<PickItem>) -> Self {
        Self {
            title: title.to_string(),
            items,
            query: String::new(),
            sel: 0,
            purpose,
            status: String::new(),
            ticket: 0,
            opened: Instant::now(),
            image_entry: None,
            back: None,
        }
    }

    /// Indices of the items whose label or detail holds every query word.
    pub fn filtered(&self) -> Vec<usize> {
        if self.purpose == Purpose::Session && !self.query.trim().is_empty() {
            return (0..self.items.len()).collect();
        }
        let words: Vec<String> = self
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        self.items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                let hay = format!("{} {}", item.label, item.detail).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn chosen(&self) -> Option<&PickItem> {
        self.filtered()
            .get(self.sel)
            .and_then(|&i| self.items.get(i))
    }

    fn replace_items(&mut self, items: Vec<PickItem>) {
        let previous = self.chosen().map(|row| row.value.clone());
        self.items = items;
        self.sel = previous
            .and_then(|id| {
                self.filtered()
                    .iter()
                    .position(|&i| self.items[i].value == id)
            })
            .unwrap_or(0);
    }
}

pub enum ConfirmAction {
    Delete(String),
    /// Turn on approval-gate's full mode for the current conversation.
    FullMode,
}

/// An approval's identity: its session, its function call and since when it
/// waits. The same call can be held again for something else.
pub type ApprovalKey = (String, String, Option<i64>);

pub fn approval_key(approval: &Approval) -> ApprovalKey {
    (
        approval.session_id.clone(),
        approval.function_call_id.clone(),
        approval.pending_at,
    )
}

/// Whether a decision key may resolve `first`, the approval on top now: only
/// when it is the card the last frame drew. On a mismatch (a decision or an
/// event changed the card since) the card is forgotten until `sync` records
/// the next drawn one, so no key of the same batch can resolve a request
/// that was never on screen.
fn card_allows(card: &mut Option<ApprovalKey>, first: &ApprovalKey) -> bool {
    if card.as_ref() == Some(first) {
        return true;
    }
    *card = None;
    false
}

fn is_approval(approval: &Approval, session_id: &str, function_call_id: &str) -> bool {
    approval.session_id == session_id && approval.function_call_id == function_call_id
}

/// What the person decided on a held call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Allow,
    AllowForSession,
    Deny,
}

/// Why a decision did not go as asked.
#[derive(Debug)]
pub struct Undone {
    said: String,
    /// Nobody said whether it counted: its card comes back, to try again.
    unanswered: bool,
}

/// Whether what failed may have been done all the same: it ran out of time, or
/// whoever had it went away. approval-gate passes on the failure of its own
/// call as text, so the text is what is read (as `iii_activity::channel` does).
fn may_have_counted(error: &anyhow::Error) -> bool {
    let said = format!("{error:#}").to_lowercase();
    [
        "timed out",
        "(timeout)",
        "invocation_stopped",
        "iii is not connected",
        "websocket error",
    ]
    .iter()
    .any(|sign| said.contains(sign))
}

/// Send the answer to one hold and say what came of it, in plain words: an
/// error of the engine is not shown. The rule for the rest of the session
/// (`always`) is saved only once that answer counted: a card whose hold is over
/// allows no later call either.
async fn settle<F, Fut>(
    call: F,
    decision: Decision,
    approval: &Approval,
    resolve: Value,
    always: Value,
) -> Result<String, Undone>
where
    F: Fn(&'static str, Value) -> Fut,
    Fut: Future<Output = anyhow::Result<Value>>,
{
    let function_id = &approval.function_id;
    let answer = call("approval::resolve", resolve).await.map_err(|e| Undone {
        said: match may_have_counted(&e) {
            true => format!("No response in time: your answer to {function_id} may or may not have counted. If it still asks, try again"),
            false => format!("Nothing was decided on {function_id}: the machine did not respond. Try again"),
        },
        unanswered: true,
    })?;
    if answer["resolved"] == false {
        return Err(Undone {
            said: match answer["standing"].as_str() {
                Some("approved") => format!("{function_id} was already approved"),
                Some("ran") => format!("{function_id} was already approved, and it ran"),
                Some("denied") => format!("{function_id} was already denied"),
                _ => format!(
                    "Nothing was decided: {function_id} was already answered, or changed since you read it"
                ),
            },
            unanswered: false,
        });
    }
    Ok(match decision {
        Decision::Allow => match approval.folder() {
            Some(folder) => format!("Allowed {function_id} to open {folder} for this call"),
            None => format!("Allowed {function_id}"),
        },
        Decision::AllowForSession => {
            call("approval::approve-always", always)
                .await
                .map_err(|e| Undone {
                    said: match may_have_counted(&e) {
                        true => format!("Allowed {function_id} once: the rule for this session may not have been saved"),
                        false => format!("Allowed {function_id} once: the rule for this session was not saved"),
                    },
                    unanswered: false,
                })?;
            format!("Allowed {function_id} for this session")
        }
        Decision::Deny => format!("Denied {function_id}: tell the agent what to do instead"),
    })
}

/// The approval card's choices, in order. An allow for the session is a rule
/// for the function, so a call held for a folder has none: its folder opens
/// for that call only.
pub(crate) fn card_choices(approval: &Approval) -> &'static [Decision] {
    match approval.asks_for_access() {
        true => &[Decision::Allow, Decision::Deny],
        false => &[Decision::Allow, Decision::AllowForSession, Decision::Deny],
    }
}

/// What `approval::approve-always`, when `decision` is for the session, and
/// `approval::resolve` are called with. The gate takes an allow for a call in
/// another namespace only from a client that names it, as the card does.
fn decision_payloads(approval: &Approval, decision: Decision) -> (Option<Value>, Value) {
    let mut resolve = json!({
        "session_id": approval.session_id,
        "function_call_id": approval.function_call_id,
        "decision": if decision == Decision::Deny { "deny" } else { "allow" },
    });
    // The hold on the card: the gate settles no other.
    if let Some(pending_at) = approval.pending_at {
        resolve["pending_at"] = json!(pending_at);
    }
    let mut always =
        json!({ "session_id": approval.session_id, "function_id": approval.function_id });
    if let Some(namespace) = approval.other_namespace() {
        resolve["namespace"] = json!(namespace);
        always["namespace"] = json!(namespace);
    }
    if approval.asks_for_access() && decision != Decision::Deny {
        resolve["access_duration"] = json!("once");
    }
    let always = (decision == Decision::AllowForSession).then_some(always);
    (always, resolve)
}

/// A live approval event, kept while an `approval::list-pending` read is in
/// flight and replayed over its snapshot, which may predate it.
enum ApprovalEvent {
    Created(Approval),
    /// Decided here: that hold leaves, not a later one of the same call.
    Decided(ApprovalKey),
    Resolved {
        session_id: String,
        function_call_id: String,
        /// The `pending_at` of the hold that ended; none from an older gate.
        pending_at: Option<i64>,
        /// When it ended (ms epoch).
        resolved_at: Option<i64>,
    },
}

/// Whether the hold since `shown` is the one that ended. The same call can be
/// held again before that end is heard; an older gate does not say which hold
/// it was, so it is one that began before the end.
fn hold_ended(shown: Option<i64>, pending_at: Option<i64>, resolved_at: Option<i64>) -> bool {
    match (shown, pending_at, resolved_at) {
        (Some(shown), Some(ended), _) => shown == ended,
        (Some(shown), None, Some(at)) => shown < at,
        _ => true,
    }
}

impl ApprovalEvent {
    fn apply(&self, list: &mut Vec<Approval>) {
        match self {
            Self::Created(approval) => {
                let same = |a: &&mut Approval| {
                    is_approval(a, &approval.session_id, &approval.function_call_id)
                };
                match list.iter_mut().find(same) {
                    // The newest record is the one that waits.
                    Some(held) if held.pending_at < approval.pending_at => *held = approval.clone(),
                    Some(_) => {}
                    None => list.push(approval.clone()),
                }
            }
            Self::Decided(key) => list.retain(|a| approval_key(a) != *key),
            Self::Resolved {
                session_id,
                function_call_id,
                pending_at,
                resolved_at,
            } => list.retain(|a| {
                !(is_approval(a, session_id, function_call_id)
                    && hold_ended(a.pending_at, *pending_at, *resolved_at))
            }),
        }
    }
}

pub enum Popup {
    Connect(connect::Dialog),
    Help,
    Review {
        file: String,
        hunks: Vec<changes::Hunk>,
        layout: crate::ui::ReviewLayout,
        at: usize,
        scroll: usize,
        back: Picker,
    },
    Picker(Picker),
    Detail {
        title: String,
        body: String,
        scroll: usize,
        layout: (u16, Vec<ratatui::text::Line<'static>>),
        preview: Option<preview::Preview>,
        back: Picker,
        entry: Option<String>,
    },
    /// The selection is bound to an approval's identity, not to a row: a
    /// list that changes under it never moves a decision onto another call.
    Approvals {
        key: Option<ApprovalKey>,
    },
    Confirm {
        message: String,
        action: ConfirmAction,
    },
    Rename {
        input: Composer,
        session_id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestKind {
    Slash,
    File,
}

pub struct Suggest {
    pub kind: SuggestKind,
    pub start: usize,
    pub query: String,
    pub items: Vec<PickItem>,
    pub sel: usize,
}

pub struct AskState {
    pub call_id: String,
    pub questions: Vec<AskQuestion>,
    pub index: usize,
    /// Option cursor; `options.len()` is the free-text "Outro".
    pub sel: usize,
    pub checked: Vec<bool>,
    pub answers: Vec<String>,
    /// The composer holds the free-text answer to the current question.
    pub typing_other: bool,
}

impl AskState {
    fn new(call_id: String, questions: Vec<AskQuestion>) -> Self {
        let checked = vec![false; questions.first().map_or(0, |q| q.options.len())];
        Self {
            call_id,
            questions,
            index: 0,
            sel: 0,
            checked,
            answers: Vec::new(),
            typing_other: false,
        }
    }

    pub fn question(&self) -> Option<&AskQuestion> {
        self.questions.get(self.index)
    }
}

/// A message ready for `harness::send`, waiting for its conversation's
/// chosen mode.
struct Parked {
    message_id: String,
    text: String,
    request: Value,
}

pub struct App {
    pub engine: Engine,
    tx: UnboundedSender<AppEvent>,
    pub cwd: String,
    navigation: u64,
    aside_parent: Option<String>,
    pane_request: Option<PaneRequest>,
    browse: browse::Browser,
    pub(crate) graphics: Option<crate::graphics::Graphics>,
    drafts: drafts::Drafts,
    direct_meta: Option<SessionMeta>,
    pub should_quit: bool,
    sub_agent_return: Option<(Option<String>, Picker)>,
    pub view: View,
    pub focus: Focus,
    pub show_sidebar: bool,
    /// Every call and thought drawn expanded (Ctrl-O).
    pub verbose: bool,
    /// The approval-gate mode of the current session: manual, auto or full.
    pub permission_mode: Option<String>,
    /// A mode chosen before the session existed, applied once it does.
    pending_mode: Option<String>,
    /// Permission-mode writes, numbered and serialized per session.
    mode_writes: ModeWrites,
    /// Messages held back from new conversations until their chosen mode
    /// is set.
    outbox: Outbox,
    /// Per session, the first message whose skills resolved, waiting for
    /// the latest chosen mode to be confirmed before `harness::send`.
    parked: HashMap<String, Parked>,
    /// Messages on their way and not confirmed: quitting waits for them.
    submissions: Submissions,
    /// Bumped by every `harness::status` read; older answers drop.
    status_gen: u64,
    /// Bumped by every settings read and every confirmed mode write: a
    /// read answered after a newer one, or after a write, drops.
    settings_gen: u64,
    pub observer_count: usize,
    /// The queued message the composer is rewriting.
    /// Queued messages whose removal the engine confirmed, by (session,
    /// entry id): an edit of one that fails later is not reopened.
    unqueued: HashSet<(String, String)>,
    /// Who owns the message field: the draft, a queued edit (and the draft
    /// it set aside), or an answer; and the retry key of a given-back draft.
    field: Field,
    pub approval_sel: usize,
    /// The approval the card showed in the last frame: an inline decision
    /// key resolves it only, never one that took its place since.
    approval_card: Option<ApprovalKey>,
    /// The approval whose `target` the last frame showed in full, with it.
    pub(crate) approval_seen: Option<(ApprovalKey, Vec<String>)>,
    /// Lines the selected request's arguments are scrolled in :approvals.
    pub approval_detail_scroll: usize,

    /// Conversation rows and the live turn status of every session.
    pub sessions: SessionBook,
    pub(crate) sub_agents: sessions::SubAgents,
    pub sessions_loaded: bool,
    pub sidebar_sel: usize,
    sessions_refresh_due: Option<Instant>,
    /// A `session::list` read is on the wire; at most one more waits.
    sessions_in_flight: bool,
    sessions_again: bool,

    pub current: Option<String>,
    /// A session this TUI minted that has not run a turn yet: the agent
    /// profile still applies to it.
    fresh: bool,
    pub transcript: Transcript,
    pub items: Vec<Item>,
    items_version: u64,
    /// Whether a turn was running when `items` were built.
    items_turn_active: bool,
    /// First observed start of each unfinished call in this pane.
    pub running_calls: HashMap<String, Instant>,
    pub waiting_for_reply: bool,
    pub summary_light: Highlight,
    pub sel_item: Option<usize>,
    pub expanded: HashSet<String>,
    /// Lines scrolled up from the bottom; 0 follows the newest line.
    pub scroll: usize,
    /// Bumped when what the transcript draws changes without new entries.
    pub view_version: u64,
    pub reveal_selection: bool,
    pub cache: TranscriptCache,
    transcript_subs: Vec<Subscription>,
    pub pending_user: Option<(String, String)>,
    pub queued: Vec<QueuedMessage>,
    pub context: Option<ContextReport>,
    fetching: HashSet<String>,

    pub composer: Composer,
    history: Vec<String>,
    /// Pasted images by placeholder number, kept for the process's life.
    images: ImageStore,
    /// The field generation of each clipboard or pasted-file read in
    /// flight.
    pastes_in_flight: Vec<u64>,
    /// Enter was pressed while a paste of this field generation was read:
    /// the send happens once it lands.
    submit_waiting: Option<u64>,

    pub(crate) connection: connect::Connection,
    pub agents: Vec<AgentInfo>,
    pub skills: Vec<SkillInfo>,
    /// The model the next send names, as `provider::model`.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub agent: String,
    /// Whether approval-gate runs, once discovery answered.
    gate: GateDiscovery,

    pub popup: Option<Popup>,
    pub suggest: Option<Suggest>,
    pub ask: Option<AskState>,
    dismissed_asks: HashSet<String>,
    /// When to fetch the entries of a pending ask again after a failed
    /// range read, and how many tries in a row failed (for the backoff).
    ask_retry_at: Option<Instant>,
    ask_retry_attempts: u32,
    pub approvals: Vec<Approval>,
    /// Bumped by every `approval::list-pending` read; older answers drop.
    approvals_gen: u64,
    /// Live approval events seen while that read is in flight.
    approval_log: Option<Vec<ApprovalEvent>>,
    /// Approvals decided here whose `approval::resolve` has not answered:
    /// hidden from every pending-list snapshot until it settles.
    deciding: HashSet<ApprovalKey>,
    pub tree: Vec<TreeNode>,
    /// Whether `tree` holds the open conversation's read. Until it does, it
    /// is empty: a sub-agent picker brought back keeps the rows and the
    /// selection it was left with, and the read reconciles them.
    tree_loaded: bool,
    pub traces: TracesState,

    pub notice: Option<Notice>,
    pub spinner: usize,
    pub mode: Mode,
    pub vim: bool,
    /// Keys of a command still being typed: a count, an operator, a `g`/`z`
    /// prefix or `Ctrl-w`.
    pub pending: String,
    pub command_line: Option<Composer>,
    register: String,
    register_linewise: bool,
    /// A conversation this TUI started, titled from its first message once
    /// `harness::send` has created it.
    title_for: Option<(String, String)>,
    /// The first Ctrl-C on an empty composer arms quitting for a moment.
    quit_armed: Option<Instant>,
    _global_subs: Vec<Subscription>,
}

fn parse<T: DeserializeOwned>(value: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(value)?)
}

fn list_of<T: DeserializeOwned>(value: &Value, keys: &[&str]) -> Vec<T> {
    keys.iter()
        .find_map(|key| value.get(*key))
        .and_then(|list| list.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|item| serde_json::from_value(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// How long to wait before the next try after `failures` failed range
/// reads in a row: 2, 4, 8, 16 s, then 30 s.
fn ask_retry_delay(failures: u32) -> Duration {
    Duration::from_secs((2u64 << failures.min(4)).min(30))
}

/// The permission mode in an answer of approval-gate, which keeps a session's
/// settings under `settings`.
fn answered_mode(answer: &Value) -> Option<String> {
    let mode = answer.pointer("/settings/mode")?;
    mode.as_str().map(str::to_string)
}

/// `approval::set-mode`: the mode now in force, as the engine answers it
/// (the requested one when the answer does not say).
async fn set_mode(engine: &Engine, session_id: &str, mode: &str) -> Result<String, String> {
    engine
        .call(
            "approval::set-mode",
            json!({ "session_id": session_id, "mode": mode }),
        )
        .await
        .map(|v| answered_mode(&v).unwrap_or_else(|| mode.to_string()))
        .map_err(err)
}

/// Remove held message `id` (`:queue`). Its session is captured before the
/// removal; if the message owned the field, that edit ends and the draft it
/// set aside comes back. Returns the session, whose queue should move on.
fn remove_held(
    outbox: &mut Outbox,
    field: &mut Field,
    composer: &mut Composer,
    id: &str,
) -> Option<String> {
    let session_id = outbox.session_of(id).map(str::to_string);
    if !outbox.remove(id) {
        return None;
    }
    // On top the draft comes back; suspended under an answer, the answer
    // stays and the draft shows when it ends.
    if field.remove_edit(composer, id) {
        outbox.end_edit();
    }
    session_id
}

/// Whether `approval` has a decision made here still in flight.
fn in_flight(deciding: &HashSet<ApprovalKey>, approval: &Approval) -> bool {
    deciding.contains(&approval_key(approval))
}

/// A pending-list snapshot as shown: the events logged while it was read
/// are replayed over it, and approvals whose decision is still in flight
/// stay hidden whenever the read started.
fn settle_snapshot(
    mut list: Vec<Approval>,
    log: &[ApprovalEvent],
    deciding: &HashSet<ApprovalKey>,
) -> Vec<Approval> {
    for event in log {
        event.apply(&mut list);
    }
    list.retain(|a| !in_flight(deciding, a));
    list
}

/// Apply an approval event to the live list and, while a pending-list read
/// runs, log it so the read's reply replays it over its snapshot.
fn record_event(
    list: &mut Vec<Approval>,
    log: Option<&mut Vec<ApprovalEvent>>,
    event: ApprovalEvent,
) {
    event.apply(list);
    if let Some(log) = log {
        log.push(event);
    }
}

/// The key the person's draft goes out with when it is the text of a
/// failed send to `current`, sent again unchanged. Only the draft
/// submission takes it; generated text (answers) never reaches this. With
/// no conversation open the key is still taken, so it never outlives the
/// send and turns a later message into a retry.
fn draft_key(field: &mut Field, current: Option<&str>, text: &str) -> Option<String> {
    field.take_key(current.unwrap_or_default(), text)
}

/// A free-text answer starts with `text`: it takes the field, and the
/// editor goes to INSERT so what follows is typed into it, whichever mode
/// the option list was driven from. Returns that mode.
fn start_answer(field: &mut Field, composer: &mut Composer, text: &str) -> Mode {
    field.begin_answer(composer, text);
    Mode::Insert
}

/// A queue removal the engine confirmed: the row leaves the cached queue
/// first, so Up cannot reopen it before the status refresh answers; then an
/// edit of it leaves the field (the draft comes back, or an answer over it
/// stays as it is). True when an edit was dropped.
fn forget_unqueued(
    queued: &mut Vec<QueuedMessage>,
    field: &mut Field,
    composer: &mut Composer,
    entry_id: &str,
) -> bool {
    queued.retain(|q| q.entry_id != entry_id);
    field.remove_edit(composer, entry_id)
}

/// Where a rejected queued edit's text goes.
#[derive(Debug, PartialEq, Eq)]
enum RejectedEdit {
    /// The message still exists: the edit opens again.
    Reopen,
    /// The field is not free for it: the text goes to history.
    ToHistory,
    /// The message was removed meanwhile: there is nothing to reopen.
    Removed,
}

/// A queued edit was rejected. `removed`: the (session, entry) pairs whose
/// removal the engine confirmed; `accepts`: the field takes text back.
fn rejected_edit(
    removed: &HashSet<(String, String)>,
    session_id: &str,
    entry_id: &str,
    accepts: bool,
) -> RejectedEdit {
    if removed.contains(&(session_id.to_string(), entry_id.to_string())) {
        RejectedEdit::Removed
    } else if accepts {
        RejectedEdit::Reopen
    } else {
        RejectedEdit::ToHistory
    }
}

/// The message an answered question sends: one `header: answer` line per
/// question.
fn answers_message(ask: &AskState) -> String {
    ask.questions
        .iter()
        .zip(&ask.answers)
        .map(|(q, a)| format!("{}: {a}", q.header))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `msg-` id (the `idempotency_key`) a message goes out with: the key
/// of the failed send it retries, else a new one.
fn outgoing_message_id(key: Option<String>) -> String {
    key.unwrap_or_else(|| format!("msg-{}", Uuid::new_v4()))
}

/// The `session` block of a send. session-manager stores it only when the
/// send creates the session, so every send can carry it: the folder it
/// records is the one the conversation was started in, which is how a later
/// start in that folder finds it again (the console records the same
/// `fs_scope`).
fn session_init(cwd: &str) -> Value {
    json!({ "metadata": { "surface": "tui", "fs_scope": { "root": cwd } } })
}

fn err(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn ctrl(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
}

fn alt(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::ALT)
}

fn short_model(key: &str) -> &str {
    key.split_once("::").map_or(key, |(_, model)| model)
}

impl App {
    /// `drafts`: the draft queue this pane shares with the other one.
    fn new(
        engine: Engine,
        tx: UnboundedSender<AppEvent>,
        config: &Config,
        drafts: &drafts::Writer,
    ) -> Self {
        Self {
            drafts: drafts::Drafts::new(drafts, tx.clone()),
            navigation: 0,
            aside_parent: None,
            pane_request: None,
            browse: browse::Browser::default(),
            graphics: None,
            direct_meta: None,
            engine,
            tx,
            cwd: config.cwd.clone(),
            should_quit: false,
            sub_agent_return: None,
            view: View::Chat,
            focus: Focus::Composer,
            show_sidebar: false,
            verbose: false,
            permission_mode: None,
            pending_mode: None,
            mode_writes: ModeWrites::default(),
            outbox: Outbox::default(),
            parked: HashMap::new(),
            submissions: Submissions::default(),
            status_gen: 0,
            settings_gen: 0,
            observer_count: 0,
            field: Field::default(),
            unqueued: HashSet::new(),
            approval_sel: 0,
            approval_card: None,
            approval_seen: None,
            approval_detail_scroll: 0,
            sessions: SessionBook::default(),
            sub_agents: sessions::SubAgents::default(),
            sessions_loaded: false,
            sidebar_sel: 0,
            sessions_refresh_due: None,
            sessions_in_flight: false,
            sessions_again: false,
            current: None,
            fresh: false,
            transcript: Transcript::default(),
            items: Vec::new(),
            items_version: 0,
            items_turn_active: false,
            running_calls: HashMap::new(),
            waiting_for_reply: false,
            summary_light: Highlight::Off,
            sel_item: None,
            expanded: HashSet::new(),
            scroll: 0,
            view_version: 0,
            reveal_selection: false,
            cache: TranscriptCache::default(),
            transcript_subs: Vec::new(),
            pending_user: None,
            queued: Vec::new(),
            context: None,
            fetching: HashSet::new(),
            composer: Composer::default(),
            history: Vec::new(),
            images: ImageStore::default(),
            pastes_in_flight: Vec::new(),
            submit_waiting: None,
            connection: connect::Connection::default(),
            agents: Vec::new(),
            skills: Vec::new(),
            model: config.model.clone(),
            effort: None,
            agent: config.agent.clone(),
            gate: GateDiscovery::default(),
            popup: None,
            suggest: None,
            ask: None,
            dismissed_asks: HashSet::new(),
            ask_retry_at: None,
            ask_retry_attempts: 0,
            approvals: Vec::new(),
            approvals_gen: 0,
            approval_log: None,
            deciding: HashSet::new(),
            tree: Vec::new(),
            tree_loaded: false,
            traces: TracesState::default(),
            notice: None,
            spinner: 0,
            mode: Mode::Insert,
            vim: config.vim,
            pending: String::new(),
            command_line: None,
            register: String::new(),
            register_linewise: false,
            quit_armed: None,
            title_for: None,
            _global_subs: Vec::new(),
        }
    }

    pub fn start(&mut self, session: Option<String>) {
        let subs = vec![
            self.engine.subscribe(
                Topic::ModelCatalogChanged,
                "router::models::on-changed",
                None,
            ),
            self.engine.subscribe(
                Topic::ModelCatalogChanged,
                "router::provider::on-changed",
                None,
            ),
            self.engine
                .subscribe(Topic::SessionCreated, "session::on-created", None),
            self.engine
                .subscribe(Topic::SessionMeta, "session::on-meta-updated", None),
            self.engine
                .subscribe(Topic::SessionStatus, "session::on-status-changed", None),
            self.engine
                .subscribe(Topic::SessionDeleted, "session::on-deleted", None),
            self.engine
                .subscribe(Topic::MessageQueued, "harness::on-message-queued", None),
            self.engine
                .subscribe(Topic::ApprovalCreated, "approval::on-pending-created", None),
            self.engine.subscribe(
                Topic::ApprovalResolved,
                "approval::on-pending-resolved",
                None,
            ),
        ];
        self._global_subs = subs;
        self.load_sessions();
        self.load_catalogs();
        if let Some(id) = session {
            self.open_session(id);
        }
    }

    // ------------------------------------------------------------ plumbing

    fn spawn<F>(&self, future: F)
    where
        F: Future<Output = Reply> + Send + 'static,
    {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let reply = future.await;
            let _ = tx.send(AppEvent::Reply(reply));
        });
    }

    pub fn notify(&mut self, text: impl Into<String>, tone: Tone) {
        self.notice = Some(Notice {
            text: text.into(),
            tone,
            at: Instant::now(),
        });
    }

    /// Whether approval-gate runs on this engine.
    pub fn approval_gate(&self) -> bool {
        self.gate.gate() == Gate::Present
    }

    pub fn current_meta(&self) -> Option<&SessionMeta> {
        let id = self.current.as_deref()?;
        self.sessions
            .row(id)
            .or_else(|| self.direct_meta.as_ref().filter(|m| m.session_id == id))
    }

    pub fn session_title(&self, id: &str) -> String {
        self.sessions
            .row(id)
            .map_or_else(|| id.to_string(), |s| s.display_title().to_string())
    }

    /// Whether the session runs a turn, listed or not (a sub-agent opened
    /// from the tree has no row).
    pub fn session_working(&self, id: &str) -> bool {
        self.sessions.status(id) == Some("working")
    }

    pub fn is_working(&self) -> bool {
        self.current
            .as_deref()
            .is_some_and(|id| self.session_working(id))
    }

    /// What the current session's turn is doing, while it runs.
    pub fn working_reason(&self) -> Option<&str> {
        let id = self.current.as_deref()?;
        self.sessions
            .reason(id)
            .filter(|_| self.session_working(id))
    }

    /// Root sessions, newest first: sub-agents live in the tree view.
    pub fn sidebar_sessions(&self) -> Vec<&SessionMeta> {
        self.sessions
            .rows()
            .iter()
            .filter(|s| crate::folder::is_user_root(s))
            .collect()
    }

    pub fn model_label(&self) -> String {
        if let Some(model) = self
            .current_meta()
            .and_then(|m| m.metadata.pointer("/side_chat_lock/model"))
            .and_then(Value::as_str)
        {
            return short_model(model).to_owned();
        }
        if let Some(key) = &self.model {
            return short_model(key).to_string();
        }
        if let Some(key) = self.current_meta().and_then(SessionMeta::model_key) {
            return short_model(key).to_string();
        }
        if let Some(model) = self.agent_info().and_then(|a| a.model.as_deref()) {
            return short_model(model).to_string();
        }
        self.default_model().map_or_else(
            || {
                match self.connection.status {
                    connect::Status::Missing => "no model connected",
                    connect::Status::Unavailable => "model router unavailable",
                    connect::Status::Checking => "checking models",
                    connect::Status::Ready => "default model",
                }
                .to_string()
            },
            |(_, m)| m,
        )
    }

    fn agent_info(&self) -> Option<&AgentInfo> {
        self.agents.iter().find(|a| a.id == self.agent)
    }

    /// First configured provider's default model.
    fn default_model(&self) -> Option<(String, String)> {
        self.connection.catalog.default_model()
    }

    pub fn context_window(&self) -> Option<u64> {
        let key = self
            .model
            .as_deref()
            .or_else(|| self.current_meta().and_then(SessionMeta::model_key))?;
        let (provider, id) = key.split_once("::")?;
        self.connection
            .catalog
            .models
            .iter()
            .find(|m| m.provider == provider && m.id == id)
            .and_then(|m| m.context_window)
    }

    // --------------------------------------------------------------- loads

    /// Read the conversation list: at most one read on the wire, and one
    /// more after it however many were asked for meanwhile.
    fn load_sessions(&mut self) {
        // The pane with the global observers reads one snapshot for both panes.
        if self._global_subs.is_empty() {
            self.sessions_again = true;
            return;
        }
        if self.sessions_in_flight {
            self.sessions_again = true;
            return;
        }
        self.sessions_in_flight = true;
        // Status events that arrive while the read runs are newer than it.
        let epoch = self.sessions.epoch();
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = sessions::read_all(&engine).await.map_err(err);
            Reply::Sessions { epoch, result }
        });
    }

    fn load_catalogs(&mut self) {
        self.load_model_catalog(false);
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine.call("directory::agents::list", json!({})).await;
            Reply::Agents(result.map(|v| list_of(&v, &["agents"])).map_err(err))
        });
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "directory::skills::list",
                    json!({ "include_description": false }),
                )
                .await;
            Reply::Skills(
                result
                    .map(|v| list_of(&v, &["skills", "items"]))
                    .map_err(err),
            )
        });
        // Only the answer to the latest discovery request applies.
        let generation = self.gate.request();
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::functions::list", json!({ "prefix": "approval::" }))
                .await
                .map(|v| {
                    v.get("functions")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter_map(|f| f.get("function_id")?.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .map_err(err);
            Reply::Functions { generation, result }
        });
    }

    fn load_tail(&mut self, older: bool) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let mut payload = json!({
            "session_id": session_id,
            "limit": 40,
            "include_image_data": false,
        });
        let generation = self.browse.tail_generation;
        let jump = self.browse.jump.clone();
        if let Some(entry) = &jump {
            payload["until_entry_id"] = json!(entry);
        }
        if older {
            let Some(oldest) = self.transcript.oldest_id() else {
                return;
            };
            payload["before_entry_id"] = json!(oldest);
            self.transcript.loading_older = true;
        }
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("session::messages-tail", payload)
                .await
                .and_then(parse::<TailPage>)
                .map_err(err);
            Reply::Tail {
                session_id,
                older,
                generation,
                result,
            }
        });
    }

    fn load_status(&mut self) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        // Reads can answer out of order: only the latest one applies.
        self.status_gen += 1;
        let generation = self.status_gen;
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "harness::status",
                    json!({ "session_id": session_id, "verbose": true }),
                )
                .await
                .map(|v| serde_json::from_value::<StatusReport>(v).unwrap_or_default())
                .map_err(err);
            Reply::Status {
                session_id,
                generation,
                result,
            }
        });
    }

    fn load_tree(&self) {
        let Some(root) = self.current.clone() else {
            return;
        };
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("harness::session-tree", json!({ "root_session_id": root }))
                .await
                .map(|v| list_of(&v, &["sessions"]))
                .map_err(err);
            Reply::Tree { root, result }
        });
    }

    fn load_observers(&self) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "harness::observers::list",
                    json!({ "session_id": session_id }),
                )
                .await
                .map(|v| {
                    v.get("observers")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len)
                })
                .map_err(err);
            Reply::Observers { session_id, result }
        });
    }

    fn load_settings(&mut self) {
        if !self.approval_gate() {
            return;
        }
        let Some(session_id) = self.current.clone() else {
            return;
        };
        self.settings_gen += 1;
        let generation = self.settings_gen;
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "approval::get-settings",
                    json!({ "session_id": session_id }),
                )
                .await
                .map_err(err)
                .and_then(|v| answered_mode(&v).ok_or_else(|| "no mode in the answer".into()));
            Reply::Settings {
                session_id,
                generation,
                result,
            }
        });
    }

    /// Approvals waiting on the current conversation or one of its
    /// sub-agents.
    pub fn current_approvals(&self) -> Vec<&Approval> {
        let Some(current) = self.current.as_deref() else {
            return Vec::new();
        };
        self.approvals
            .iter()
            .filter(|a| {
                a.session_id == current || self.tree.iter().any(|n| n.session_id == a.session_id)
            })
            .collect()
    }

    pub fn approval_index(&self, key: &ApprovalKey) -> Option<usize> {
        self.approvals.iter().position(|a| approval_key(a) == *key)
    }

    /// Answer the approval card: 0 allows once, 1 allows the function for
    /// the rest of the session, 2 denies it.
    pub(crate) fn resolve_approval(&mut self, choice: usize) {
        let Some(approval) = self.current_approvals().first().map(|a| (*a).clone()) else {
            return;
        };
        if !card_allows(&mut self.approval_card, &approval_key(&approval)) {
            self.approval_sel = 0;
            self.notify(
                "The approval card changed; read it and press again",
                Tone::Warn,
            );
            return;
        }
        let Some(&decision) = card_choices(&approval).get(choice) else {
            return;
        };
        if !self.may_decide(&approval, decision) {
            return;
        }
        self.approval_sel = 0;
        self.decide(approval, decision);
        if decision == Decision::Deny {
            self.focus = Focus::Composer;
            self.enter_insert();
        }
    }

    /// Whether `decision` counts: an allow only once the person could read
    /// what it gives, a deny always. Says why not.
    pub(crate) fn may_decide(&mut self, approval: &Approval, decision: Decision) -> bool {
        if decision == Decision::Deny {
            return true;
        }
        if approval.asks_for_access() && approval.folder().is_none() {
            self.notify(
                "This client can't show what this call asks for: decide in the console",
                Tone::Warn,
            );
            return false;
        }
        let target = approval.target();
        let seen = self.approval_seen.as_ref();
        if target.is_empty() || seen == Some(&(approval_key(approval), target)) {
            return true;
        }
        self.notify(
            "Not allowed yet: where this call runs or what it opens isn't all on screen. Enlarge the terminal or scroll up, then press again",
            Tone::Warn,
        );
        false
    }

    /// Send a decision. The approval leaves the screen at once so the next
    /// one shows; it comes back when nobody said that the decision counted.
    pub(crate) fn decide(&mut self, approval: Approval, decision: Decision) {
        // Logged like an event, so a pending-list read already in flight
        // cannot bring it back when it answers; and held as in flight, so a
        // read started before the engine settles it cannot either.
        let key = approval_key(&approval);
        self.record_approval_event(ApprovalEvent::Decided(key.clone()));
        self.deciding.insert(key.clone());
        let (always, resolve) = decision_payloads(&approval, decision);
        let always = always.unwrap_or_default();
        let engine = self.engine.clone();
        self.spawn(async move {
            let call = |id: &'static str, payload| {
                let engine = engine.clone();
                async move { engine.call(id, payload).await }
            };
            let result = settle(call, decision, &approval, resolve, always).await;
            Reply::Decided {
                approval: Box::new(approval),
                result,
            }
        });
    }

    /// Shift-Tab: the next approval-gate mode for this conversation.
    pub(crate) fn cycle_permission(&mut self) {
        if !self.approval_gate() {
            self.notify("Permission modes need the approval-gate worker", Tone::Warn);
            return;
        }
        let current = self
            .permission_mode
            .clone()
            .or_else(|| {
                // A new conversation's chosen mode, not confirmed yet.
                self.current
                    .as_deref()
                    .and_then(|id| self.mode_writes.chosen(id))
                    .map(str::to_string)
            })
            .or_else(|| self.pending_mode.clone())
            .unwrap_or_else(|| "manual".to_string());
        let at = PERMISSION_MODES
            .iter()
            .position(|m| *m == current)
            .unwrap_or(0);
        let next = PERMISSION_MODES[(at + 1) % PERMISSION_MODES.len()];
        if next == "full" {
            self.popup = Some(Popup::Confirm {
                message: "Full mode runs every call without asking, destructive ones included. Turn it on for this conversation?".to_string(),
                action: ConfirmAction::FullMode,
            });
            return;
        }
        self.set_permission(next);
    }

    /// Switch the approval-gate mode. With a session, the status line keeps
    /// the last mode the engine confirmed until `approval::set-mode`
    /// answers, and a choice made while a write is on the wire waits for
    /// it; without a session, the mode waits for the first message.
    pub(crate) fn set_permission(&mut self, mode: &str) {
        match self.current.clone() {
            Some(session_id) => {
                // A new conversation still waiting for its mode, or whose
                // first message has not gone out, takes this choice as its
                // own: its next send waits for it. No other session changes.
                let unsent = self.outbox.is_unsent(&session_id);
                match self.mode_writes.choose(&session_id, mode, unsent) {
                    Some(seq) => {
                        self.notify(format!("Permissions: switching to {mode}…"), Tone::Info);
                        self.issue_mode_write(session_id, mode.to_string(), seq);
                    }
                    None => self.notify(
                        format!("Permissions: {mode} pending, after the change in progress"),
                        Tone::Info,
                    ),
                }
            }
            None => {
                self.permission_mode = Some(mode.to_string());
                self.pending_mode = Some(mode.to_string());
                self.notify(
                    format!("Permissions: {mode} from the first message"),
                    Tone::Info,
                );
            }
        }
    }

    /// Put mode write `seq`, already numbered and marked in flight, on the
    /// wire.
    fn issue_mode_write(&self, session_id: String, mode: String, seq: u64) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = set_mode(&engine, &session_id, &mode).await;
            Reply::ModeSet {
                session_id,
                write: ModeWrite { seq, result },
            }
        });
    }

    /// The session's write on the wire settled: the choice that waited for
    /// it, if any, goes out now.
    fn mode_write_settled(&mut self, session_id: &str, ok: bool) {
        if let Some((mode, seq)) = self.mode_writes.settle(session_id, ok) {
            self.issue_mode_write(session_id.to_string(), mode, seq);
        }
    }

    /// Ctrl-S: every conversation, filtered as you type.
    pub(crate) fn open_sessions(&mut self) {
        self.browse.search_due = None;
        self.browse.search_entries.clear();
        self.browse.hits = None;
        self.popup = Some(Popup::Picker(Picker::new(
            "Sessions",
            Purpose::Session,
            vec![],
        )));
        self.refresh_session_picker();
    }

    fn recent_sessions(&self) -> Vec<PickItem> {
        let now = now_ms();
        self.sessions
            .rows()
            .iter()
            .filter(|s| crate::folder::is_user_root(s))
            .take(200)
            .map(|s| {
                let glyph = match s.status.as_str() {
                    "working" => "◐",
                    "error" => "✖",
                    _ => "○",
                };
                let project = s
                    .metadata
                    .pointer("/fs_scope/root")
                    .and_then(Value::as_str)
                    .and_then(|p| p.rsplit('/').next())
                    .unwrap_or("");
                PickItem {
                    label: format!("{glyph} {}", s.display_title()),
                    detail: format!("{project} · {}", text::ago(s.updated_at, now)),
                    value: s.session_id.clone(),
                }
            })
            .collect()
    }

    fn sub_agents_picker(&self, back: Picker, root: &str) -> Picker {
        let nodes = self.sub_agents.descendants(root);
        let title = format!("Sub-agents · {}", self.session_title(root));
        let mut picker = Picker::new(&title, Purpose::SubAgents, self.node_items(nodes));
        picker.status = Self::sub_agent_hint(nodes.is_empty()).into();
        picker.back = Some(Box::new(back));
        picker
    }

    fn sub_agent_hint(empty: bool) -> &'static str {
        if empty {
            "No sub-agents · ← or Esc returns to sessions"
        } else {
            "↑↓ select · Enter opens sub-agent · ← or Esc returns to sessions"
        }
    }

    fn refresh_session_picker(&mut self) {
        let Some(Popup::Picker(p)) = &self.popup else {
            return;
        };
        if p.purpose == Purpose::Tree {
            if !self.tree_loaded {
                return;
            }
            let items = self.tree_items();
            if let Some(Popup::Picker(p)) = &mut self.popup {
                p.replace_items(items);
            }
            return;
        }
        if p.purpose == Purpose::SubAgents {
            if let Some(root) = p.back.as_ref().and_then(|b| b.chosen()) {
                let nodes = self.sub_agents.descendants(&root.value);
                let title = format!("Sub-agents · {}", self.session_title(&root.value));
                let items = self.node_items(nodes);
                if let Some(Popup::Picker(p)) = &mut self.popup {
                    p.title = title;
                    p.status = Self::sub_agent_hint(items.is_empty()).into();
                    p.replace_items(items);
                }
            }
            return;
        }
        if p.purpose != Purpose::Session {
            return;
        }
        let (items, status) = if !p.query.trim().is_empty() {
            let Some(hits) = self.browse.hits.as_ref() else {
                return;
            };
            let mut items = Vec::new();
            self.browse.search_entries.clear();
            for hit in hits {
                let Some(meta) = self
                    .sessions
                    .row(&hit.session_id)
                    .filter(|s| crate::folder::is_user_root(s))
                else {
                    continue;
                };
                let detail = hit.snippet.as_ref().map_or_else(
                    || "Title match".into(),
                    |snippet| {
                        self.browse
                            .search_entries
                            .insert(hit.session_id.clone(), snippet.entry_id.clone());
                        text::one_line(&snippet.text)
                    },
                );
                items.push(PickItem {
                    label: if hit.title.is_empty() {
                        meta.display_title().into()
                    } else {
                        hit.title.clone()
                    },
                    detail,
                    value: hit.session_id.clone(),
                });
            }
            let status = browse::search_status(self.sessions_loaded, items.len(), hits.len());
            (items, status)
        } else {
            (
                self.recent_sessions(),
                if self.sessions_loaded {
                    "Type to search · ↑↓ select · L/→ sub-agents · Enter opens · Esc closes"
                } else {
                    "Loading sessions…"
                },
            )
        };
        if let Some(Popup::Picker(p)) = &mut self.popup {
            p.replace_items(items);
            p.status = status.into();
        }
    }

    /// Read the pending approvals. Events that arrive meanwhile are logged
    /// and replayed over the snapshot, so a call created or resolved while
    /// the read runs is neither lost nor brought back.
    fn load_approvals(&mut self) {
        if !self.approval_gate() {
            return;
        }
        self.approvals_gen += 1;
        self.approval_log = Some(Vec::new());
        let generation = self.approvals_gen;
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("approval::list-pending", json!({ "limit": 500 }))
                .await
                .map(|v| list_of(&v, &["pending"]))
                .map_err(err);
            Reply::Approvals { generation, result }
        });
    }

    fn record_approval_event(&mut self, event: ApprovalEvent) {
        record_event(&mut self.approvals, self.approval_log.as_mut(), event);
    }

    fn fetch_entries(&mut self, ids: Vec<String>) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        let ids: Vec<String> = ids
            .into_iter()
            .filter(|id| self.fetching.insert(id.clone()))
            .collect();
        if ids.is_empty() {
            return;
        }
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::messages-range",
                    json!({ "session_id": session_id, "entry_ids": ids, "include_image_data": false }),
                )
                .await
                .map(|v| entries_from(&v))
                .map_err(err);
            Reply::Range {
                session_id,
                ids,
                result,
            }
        });
    }

    fn load_traces(&mut self) {
        self.traces.generation += 1;
        self.traces.loading = true;
        let generation = self.traces.generation;
        let request = self.traces.request();
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::traces::list", request)
                .await
                .map(|v| list_of::<TraceSummary>(&v, &["traces"]))
                .map_err(err);
            Reply::Traces { generation, result }
        });
    }

    fn load_trace_tree(&self, trace_id: String, generation: u64) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("engine::traces::tree", json!({ "trace_id": trace_id }))
                .await
                .map(|v| list_of::<SpanNode>(&v, &["roots"]))
                .map_err(err);
            Reply::TraceTree {
                trace_id,
                generation,
                result,
            }
        });
    }

    /// Fire an action whose answer is only a notice.
    fn act(
        &self,
        function_id: &'static str,
        payload: Value,
        done: &'static str,
        timeout_ms: Option<u64>,
    ) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = match timeout_ms {
                Some(ms) => engine.call_with_timeout(function_id, payload, ms).await,
                None => engine.call(function_id, payload).await,
            };
            Reply::Done(result.map(|_| done.to_string()).map_err(err))
        });
    }

    // ------------------------------------------------------------ sessions

    fn dispose_transcript_subs(&mut self) {
        let subs = std::mem::take(&mut self.transcript_subs);
        if !subs.is_empty() {
            tokio::spawn(async move {
                for sub in subs {
                    sub.dispose().await;
                }
            });
        }
    }

    fn reset_transcript(&mut self, session_id: Option<&str>) {
        // Leaving the conversation. A free-text answer on top belongs to its
        // question: it pops, its unfinished text kept in history. A queued
        // edit (on top, or under that answer) is cancelled: the message keeps
        // its text and the draft set aside comes back, ready to park with
        // its conversation. First, so a held message this lets go leaves no
        // trace in the conversation shown next.
        let (answer, edit) = self.field.leave(&mut self.composer);
        if let Some(answer) = answer.filter(|a| !a.trim().is_empty()) {
            self.remember(answer);
        }
        if let Some((entry_id, edit_session)) = edit {
            self.edit_ended(&entry_id, edit_session);
            self.notify(
                "Queued edit discarded; the message keeps its text",
                Tone::Info,
            );
        }
        self.switch_draft(session_id);
        self.sub_agent_return = None;
        self.navigation += 1;
        self.browse.tail_generation += 1;
        self.browse.jump = None;
        self.direct_meta = None;
        self.popup = None;
        self.dispose_transcript_subs();
        self.transcript = session_id.map(Transcript::new).unwrap_or_default();
        self.items.clear();
        self.running_calls.clear();
        self.summary_light = Highlight::Off;
        self.items_version = u64::MAX;
        self.sel_item = None;
        self.expanded.clear();
        self.scroll = 0;
        self.view_version += 1;
        self.pending_user = None;
        self.queued.clear();
        self.context = None;
        self.fetching.clear();
        self.ask_retry_at = None;
        self.ask_retry_attempts = 0;
        // The ask belongs to the conversation being left.
        self.ask = None;
        self.suggest = None;
        self.tree.clear();
        self.tree_loaded = false;
        self.observer_count = 0;
        self.permission_mode = None;
        self.approval_sel = 0;
        if let Some(id) = session_id {
            self.transcript_subs = vec![
                self.engine.subscribe(
                    Topic::MessageAdded,
                    "session::on-message-added",
                    Some(session_filter(id)),
                ),
                self.engine.subscribe(
                    Topic::MessageUpdated,
                    "session::on-message-updated",
                    Some(session_filter(id)),
                ),
                self.engine.subscribe(
                    Topic::ObserversChanged,
                    "harness::on-observers-changed",
                    Some(session_filter(id)),
                ),
            ];
        }
    }

    pub fn open_session(&mut self, session_id: String) {
        if self.current.as_deref() == Some(session_id.as_str()) {
            self.focus = Focus::Composer;
            return;
        }
        if let Some(parent) = self
            .sessions
            .row(&session_id)
            .and_then(SessionMeta::side_parent)
        {
            self.pane_request = Some(PaneRequest::Side {
                parent: parent.into(),
                id: session_id,
            });
        } else if self.aside_parent.is_some() {
            self.pane_request = Some(PaneRequest::Main {
                id: Some(session_id),
                entry: None,
            });
        } else {
            self.enter_session(session_id);
        }
    }

    fn enter_session(&mut self, session_id: String) {
        self.sessions.visit(&session_id);
        self.reset_transcript(Some(&session_id));
        self.current = Some(session_id.clone());
        self.read_session(&session_id);
        self.fresh = false;
        // A mode picked for a new conversation never applies to an existing
        // one: it keeps its own settings.
        self.pending_mode = None;
        self.await_first_choice(&session_id);
        self.view = View::Chat;
        self.focus = Focus::Composer;
        self.load_tail(false);
        self.load_status();
        self.load_tree();
        self.load_observers();
        self.load_settings();
    }

    /// A conversation was opened: if it may have no message yet, its first
    /// message waits for a permission mode chosen in this run (see
    /// `ModeWrites::await_pick`), until its read says it has messages.
    /// Conversations this run created keep their own rules, and a side
    /// chat's function policy belongs to the engine.
    fn await_first_choice(&mut self, session_id: &str) {
        let has_messages = self
            .sessions
            .row(session_id)
            .and_then(|meta| meta.message_count)
            .is_some_and(|count| count > 0);
        if !has_messages
            && self.aside_parent.is_none()
            && !self.sessions.created_here(session_id)
            && !self.outbox.is_unsent(session_id)
        {
            self.mode_writes.await_pick(session_id);
        }
    }

    pub fn new_chat(&mut self) {
        if self.aside_parent.is_some() {
            self.pane_request = Some(PaneRequest::Main {
                id: None,
                entry: None,
            });
            return;
        }
        self.reset_transcript(None);
        self.current = None;
        self.fresh = false;
        self.view = View::Chat;
        self.focus = Focus::Composer;
    }

    // ---------------------------------------------------------------- send

    /// Enter: what it does is the top owner's.
    fn submit(&mut self) {
        // A paste of this field is still being read: the send waits for its
        // placeholder (`attach_images` sends once it lands).
        if self.paste_pending() {
            self.submit_waiting = Some(self.field.generation());
            self.notify("Waiting for the pasted image…", Tone::Info);
            return;
        }
        let text = self.composer.text();
        match self.field.owner().clone() {
            ComposerOwner::Answer => {
                if text.trim().is_empty() {
                    return;
                }
                // The answer pops first: the owner it suspended comes back.
                self.field.end_answer(&mut self.composer);
                self.record_answer(text.trim().to_string());
            }
            ComposerOwner::QueuedEdit { id, .. } => {
                if !text.trim().is_empty() {
                    self.save_queued_edit(id, text);
                }
            }
            ComposerOwner::Draft => self.submit_draft(text),
        }
    }

    /// Enter on the queued edit on top: the message takes the new text.
    fn save_queued_edit(&mut self, entry_id: String, text: String) {
        if entry_id.starts_with(HELD_PREFIX) {
            // A held message is edited here: it never reached the engine.
            let session_id = self.outbox.session_of(&entry_id).map(str::to_string);
            let edited = self.outbox.edit(&entry_id, text.clone());
            if edited && let Some(session_id) = &session_id {
                self.outbox.resume(session_id);
            }
            // Ends the edit: the draft comes back and the queue moves on,
            // with the new text.
            self.end_queued_edit();
            if edited {
                self.notify("Held message updated", Tone::Info);
            } else {
                self.remember(text);
                self.notify(
                    "That held message already went out; your text is in history (Up)",
                    Tone::Warn,
                );
            }
            return;
        }
        let Some(session_id) = self.current.clone() else {
            return;
        };
        // The queue shown is the engine's: it is reloaded once the edit
        // answers, never rewritten here.
        self.end_queued_edit();
        // `harness::edit_queued` takes the structured message too: the
        // images the new text names go with it, as with a send.
        let message = images::user_message(&self.images_for(&text), Vec::new(), now_ms());
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "harness::edit_queued",
                    json!({ "session_id": session_id, "entry_id": entry_id, "message": message }),
                )
                .await
                .map(|_| ())
                .map_err(err);
            Reply::QueueEdited {
                session_id,
                entry_id,
                text,
                result,
            }
        });
    }

    /// `text` as it goes out, with the pasted images its placeholders name,
    /// resolved only now so that every path a message takes carries text.
    /// Images past the cap stay text, with a notice.
    fn images_for(&mut self, text: &str) -> images::Outgoing {
        let outgoing = images::attachable(text, &self.images);
        let left_out = outgoing.left_out;
        if left_out > 0 {
            self.notify(
                format!(
                    "Only {MAX_IMAGES_PER_MESSAGE} images go with one message: {left_out} more stay as text"
                ),
                Tone::Warn,
            );
        }
        outgoing
    }

    /// Enter on the draft: a command, or a message.
    fn submit_draft(&mut self, text: String) {
        if text.trim().is_empty() {
            // Enter on an empty field retries held messages that wait for
            // the person (the mode could not be set, or a send failed).
            if let Some(session_id) = self.current.clone()
                && !self.outbox.held(&session_id).is_empty()
            {
                self.outbox.resume(&session_id);
                self.drain(&session_id);
            }
            return;
        }
        if let Some(command) = text.trim().strip_prefix('/') {
            let (name, rest) = command
                .split_once(char::is_whitespace)
                .unwrap_or((command, ""));
            let typed = std::mem::take(&mut self.composer);
            if self.ex_command(name, rest.trim()) {
                return;
            }
            self.composer = typed;
        }
        if !self.ensure_model_ready() {
            return;
        }
        // A fresh field: undo must not bring the sent text back.
        self.composer = Composer::default();
        self.history.push(text.clone());
        self.field.history_pos = None;
        // The draft of a failed send to this conversation, sent again
        // unchanged, keeps its key: taken here, on the draft's own path.
        let key = draft_key(&mut self.field, self.current.as_deref(), &text);
        self.send_text(text, key);
    }

    /// Send `text` to the conversation shown (a new one when none is).
    /// `key`: the `msg-` id of a failed send this is a retry of; only the
    /// person's draft brings one, generated text never does.
    fn send_text(&mut self, text: String, key: Option<String>) {
        let session_id = match &self.current {
            Some(id) => id.clone(),
            None => {
                let id = format!("tui-{}", Uuid::new_v4());
                self.reset_transcript(Some(&id));
                self.transcript.loaded = true;
                self.current = Some(id.clone());
                self.fresh = true;
                self.title_for = Some((id.clone(), text::truncate(&text::one_line(&text), 60)));
                // A user root conversation of this TUI: its status events may
                // show it before a list read does.
                self.sessions.created(&id);
                self.outbox.created(&id);
                // The mode picked before it had an id is this
                // conversation's own from now on, kept apart from any other.
                if let Some(mode) = self.pending_mode.take() {
                    self.mode_writes.pick(&id, &mode);
                }
                id
            }
        };
        // No message reaches a new conversation before its chosen mode: while
        // that is pending it waits here, in order, behind the first one. A
        // recorded choice also holds it while approval-gate is not known to
        // run (discovery pending, or not installed).
        let gate = self.mode_writes.gate_for(&session_id, self.gate.gate());
        if matches!(gate, ModeGate::Hold | ModeGate::Pick)
            || self
                .outbox
                .must_hold(&session_id, self.mode_writes.busy(&session_id))
        {
            self.outbox.hold(&session_id, text, key);
            // Submitting is the person acting on a stalled queue: try again.
            self.outbox.resume(&session_id);
            self.drain(&session_id);
            let waiting = self.outbox.held(&session_id).len();
            if waiting > 0 {
                let notice = match (gate, self.gate.gate()) {
                    (ModeGate::Pick, Gate::Pending) => format!(
                        "Held until approval-gate is found: the first message needs a permission mode ({waiting} waiting)"
                    ),
                    (ModeGate::Pick, _) => PICK_NOTICE.to_string(),
                    (ModeGate::Hold, Gate::Pending) => format!(
                        "Held until approval-gate is found: the chosen mode needs it ({waiting} waiting)"
                    ),
                    (ModeGate::Hold, _) => format!(
                        "approval-gate is not installed; {} cannot be applied ({waiting} held · :perm off sends without it)",
                        self.mode_writes
                            .chosen(&session_id)
                            .unwrap_or("the chosen mode")
                    ),
                    _ => format!(
                        "Held until the permission mode is set ({waiting} waiting · ↑ edits)"
                    ),
                };
                self.notify(notice, Tone::Info);
            }
            return;
        }
        self.dispatch(session_id, text, false, key);
    }

    /// Quitting: what fails from now on is kept as its conversation's
    /// draft rather than given back to the field.
    pub(crate) fn begin_quit(&mut self) {
        self.submissions.quit();
    }

    /// A message is still on its way: skills resolving, a permission-mode
    /// write or `harness::send`.
    pub(crate) fn sending(&self) -> bool {
        self.submissions.in_flight()
    }

    /// The queued or held message being rewritten in the field, on top or
    /// suspended under an answer (its queue marker shows either way).
    pub fn editing_queued(&self) -> Option<&str> {
        self.field.editing()
    }

    /// Who owns the field now; keys act on this owner only.
    pub fn field_owner(&self) -> &ComposerOwner {
        self.field.owner()
    }

    /// Start rewriting queued or held message `entry_id` in the composer,
    /// over the draft only. The draft is set aside until the edit ends, and a
    /// held message does not go out meanwhile, nor anything behind it. The
    /// edit that already owns the field stays as it is: it is neither ended
    /// nor sent.
    pub(crate) fn begin_queued_edit(&mut self, entry_id: String, text: &str) {
        if self.field.editing() == Some(entry_id.as_str()) || !self.field.on_draft() {
            return;
        }
        let session_id = if entry_id.starts_with(HELD_PREFIX) {
            self.outbox.begin_edit(&entry_id);
            self.outbox.session_of(&entry_id).map(str::to_string)
        } else {
            self.current.clone()
        };
        self.field
            .begin_edit(&mut self.composer, entry_id, session_id, text);
    }

    /// The queued edit on top ended, saved or not: the draft set aside comes
    /// back, and a held message's queue moves on. Returns the edited id.
    fn end_queued_edit(&mut self) -> Option<String> {
        let (entry_id, session_id) = self.field.end_edit(&mut self.composer)?;
        self.edit_ended(&entry_id, session_id);
        Some(entry_id)
    }

    /// A queued edit left the field: a held message's marker goes and its
    /// queue moves on, through the usual stall and in-flight checks.
    fn edit_ended(&mut self, entry_id: &str, session_id: Option<String>) {
        if entry_id.starts_with(HELD_PREFIX) {
            self.outbox.end_edit();
            if let Some(session_id) = session_id {
                self.drain(&session_id);
            }
        }
    }

    /// Leave the queued edit on top without saving it (Ctrl-C): the message
    /// keeps its text and the unsaved edit is dropped.
    pub(crate) fn cancel_queued_edit(&mut self) {
        if self.end_queued_edit().is_some() {
            self.notify(
                "Queued edit discarded; the message keeps its text",
                Tone::Info,
            );
        }
    }

    /// Messages held for the current conversation, oldest first.
    pub fn held_messages(&self) -> &[Held] {
        self.current
            .as_deref()
            .map_or(&[], |id| self.outbox.held(id))
    }

    /// Send the session's next held message when nothing holds it back.
    fn drain(&mut self, session_id: &str) {
        // A recorded choice that cannot be applied yet keeps them all held.
        if matches!(
            self.mode_writes.gate_for(session_id, self.gate.gate()),
            ModeGate::Hold | ModeGate::Pick
        ) {
            return;
        }
        if let Some(held) = self
            .outbox
            .next(session_id, self.mode_writes.busy(session_id))
        {
            self.dispatch(session_id.to_string(), held.text, true, held.message_id);
        }
    }

    /// Approval-gate discovery answered: messages held for a recorded choice
    /// go out (through the mode write) when the gate runs, and stay held,
    /// with a notice, when it does not.
    fn gate_answered(&mut self) {
        for session_id in self.outbox.sessions() {
            match self.mode_writes.gate_for(&session_id, self.gate.gate()) {
                ModeGate::Pick => self.notify(PICK_NOTICE, Tone::Info),
                ModeGate::Hold => {
                    let mode = self
                        .mode_writes
                        .chosen(&session_id)
                        .unwrap_or("the chosen mode")
                        .to_string();
                    self.notify(
                        format!(
                            "approval-gate is not installed; {mode} cannot be applied (:perm off sends without it)"
                        ),
                        Tone::Warn,
                    );
                }
                ModeGate::Write | ModeGate::Send => self.drain(&session_id),
            }
        }
    }

    /// `:perm off`: drop the recorded choice of the conversation shown (or
    /// of the next one), so messages held for it go out without it.
    pub(crate) fn clear_permission_choice(&mut self) {
        self.pending_mode = None;
        let Some(session_id) = self.current.clone() else {
            self.permission_mode = None;
            self.notify("Permission choice cleared", Tone::Info);
            return;
        };
        if !self.mode_writes.needs_mode(&session_id) && !self.mode_writes.awaits_pick(&session_id) {
            self.notify("No permission choice to clear", Tone::Info);
            return;
        }
        self.mode_writes.clear_choice(&session_id);
        self.notify(
            "Permission choice cleared: held messages go out under the engine's mode",
            Tone::Info,
        );
        self.outbox.resume(&session_id);
        self.drain(&session_id);
    }

    /// Hand one message to `harness::send`; the first message of a new
    /// conversation sets its chosen mode first. With `gate`, or when it sets
    /// that mode, later messages of the session wait for its answer.
    fn dispatch(&mut self, session_id: String, text: String, gate: bool, key: Option<String>) {
        let mode = self.mode_writes.gate_for(&session_id, self.gate.gate());
        if matches!(mode, ModeGate::Hold | ModeGate::Pick) {
            // Never sent under another mode than the one chosen: back to
            // the head of the held messages.
            self.outbox.requeue_front(&session_id, text, key);
            return;
        }
        let is_current = self.current.as_deref() == Some(session_id.as_str());
        // The agent profile and default model still apply to a conversation
        // whose first message has not gone out.
        let fresh = self.outbox.is_unsent(&session_id) || (is_current && self.fresh);
        // A retry of a failed message keeps its key, so the engine can tell
        // it is the same message if the first try did reach it.
        let message_id = outgoing_message_id(key);
        self.submissions.submitted(&session_id, &message_id, &text);
        if is_current {
            self.pending_user = Some((format!("e_idem_{message_id}"), text.clone()));
            self.scroll = 0;
            self.sel_item = None;
            self.view_version += 1;
        }

        let mut options = json!({
            "functions": { "allow": ["*"], "deny": FUNCTION_DENY, "expose": "agent_call" },
            "metadata": {
                "session_id": session_id,
                "message_id": message_id,
            },
        });
        let mut request = json!({
            "session_id": session_id,
            "message": text,
            "idempotency_key": message_id,
        });
        if fresh {
            options["metadata"]["fs_scope"] = json!({ "root": self.cwd });
            request["session"] = session_init(&self.cwd);
        }
        // Cloned into the send: the store keeps them for later messages.
        let attached = self.images_for(&text);

        let explicit = self
            .model
            .as_deref()
            .and_then(|k| k.split_once("::"))
            .map(|(p, m)| (p.to_string(), m.to_string()));
        let agent_has_model = self.agent_info().is_some_and(|a| a.model.is_some());
        let model = match explicit {
            Some(pair) => Some(pair),
            None if fresh && !agent_has_model => self.default_model(),
            None => None,
        };
        if fresh {
            options["agent"] = json!(self.agent);
        }
        let provider = model.as_ref().map(|(p, _)| p.clone()).or_else(|| {
            self.sessions
                .row(&session_id)
                .and_then(SessionMeta::model_key)
                .and_then(|k| k.split_once("::"))
                .map(|(p, _)| p.to_string())
        });
        if let Some((provider, model)) = &model {
            request["provider"] = json!(provider);
            request["model"] = json!(model);
        }
        match self.effort.as_deref() {
            Some("default") => options["provider_options"] = json!({}),
            Some(level) => {
                options["thinking_level"] = json!(level);
                if let (Some(provider), false) = (&provider, level == "off") {
                    options["provider_options"] =
                        json!({ provider.as_str(): { "reasoning_effort": level } });
                }
            }
            None => {}
        }
        request["options"] = options;

        // Every `/skill:<id>` token is resolved by the directory itself:
        // the local catalog only feeds suggestions and may not be loaded.
        let mut skill_ids: Vec<String> = Vec::new();
        for id in text
            .split_whitespace()
            .filter_map(|word| word.strip_prefix("/skill:"))
            .map(|id| id.trim_end_matches(['.', ',', ')']))
        {
            if !id.is_empty() && !skill_ids.iter().any(|known| known == id) {
                skill_ids.push(id.to_string());
            }
        }
        // A mode chosen for this new conversation is confirmed on the engine
        // before its first message goes out, so no call of that turn runs
        // under another mode. The write is reserved now, so a choice made
        // meanwhile waits for it; it starts once the skills resolved, with
        // the newest choice by then (see `on_prepared`).
        let needs_mode = mode == ModeGate::Write;
        if needs_mode {
            let reserve = !self.mode_writes.busy(&session_id);
            self.mode_writes.need(&session_id, reserve);
        }
        if gate || needs_mode {
            self.outbox.sending(&session_id, &message_id);
        }

        let engine = self.engine.clone();
        let known_meta = self
            .sessions
            .row(&session_id)
            .or_else(|| {
                self.direct_meta
                    .as_ref()
                    .filter(|m| m.session_id == session_id)
            })
            .cloned();
        self.spawn(async move {
            // A skill the person named but that did not load would make it a
            // different message: nothing is written or sent then.
            if !fresh {
                let prepared = browse::prepare_existing(&engine, &session_id, known_meta, &mut request).await;
                if let Err(error) = prepared {
                    return Reply::Prepared { session_id, message_id, text, request, needs_mode, result: Err(err(error)) };
                }
            }
            let mut skill_blocks = Vec::new();
            for id in skill_ids {
                let skill = match engine.call("directory::skills::get", json!({ "id": id })).await {
                    Ok(skill) => skill,
                    Err(e) => {
                        return Reply::Prepared {
                            session_id,
                            message_id,
                            text,
                            request,
                            needs_mode,
                            result: Err(format!(
                                "/skill:{id} did not load, so nothing was sent: {}",
                                err(e)
                            )),
                        };
                    }
                };
                let body = skill.get("body").and_then(Value::as_str).unwrap_or("");
                skill_blocks.push(json!({
                    "type": "text",
                    "text": format!(
                        "<skill id=\"{id}\">\nThis skill is already loaded. Follow it directly; do not search for or reload it.\n\n{body}\n</skill>"
                    ),
                }));
            }
            // Images and skills go with the text in one structured message;
            // with neither it stays the plain string.
            request["message"] = images::user_message(&attached, skill_blocks, now_ms());
            Reply::Prepared {
                session_id,
                message_id,
                text,
                request,
                needs_mode,
                result: Ok(()),
            }
        });
    }

    /// A send's skills resolved. Without a chosen mode to set it goes out
    /// now. Otherwise the reserved write starts, with the newest choice for
    /// the session, and the message waits (parked) until no write of the
    /// session is pending and the last one succeeded.
    fn on_prepared(
        &mut self,
        session_id: String,
        message_id: String,
        text: String,
        request: Value,
        needs_mode: bool,
        result: Result<(), String>,
    ) {
        // The conversation was deleted meanwhile: no mode write and no send,
        // whichever branch this would take. Another conversation being
        // shown is no reason to drop it.
        if self.sessions.is_deleted(&session_id) {
            self.submissions.settled(&message_id);
            self.dropped_for_deleted(text);
            return;
        }
        if let Err(e) = result {
            // No write for this message; a choice made meanwhile still goes.
            if needs_mode
                && self.mode_writes.is_reserved(&session_id)
                && let Some((mode, seq)) = self.mode_writes.cancel(&session_id)
            {
                self.issue_mode_write(session_id.clone(), mode, seq);
            }
            self.outbox.sent(&session_id, &message_id, false);
            self.send_failed(&session_id, &message_id, text, false, e);
            return;
        }
        if !needs_mode {
            self.send_prepared(session_id, message_id, text, request);
            return;
        }
        // The write takes THIS session's newest choice. Without one it is not
        // made, and the message fails closed: never sent under another mode.
        let mut error = None;
        if self.mode_writes.is_reserved(&session_id) {
            match self.mode_writes.begin(&session_id) {
                Some((mode, seq)) => self.issue_mode_write(session_id.clone(), mode, seq),
                None => {
                    error = Some(
                        "no permission mode was found for this conversation; pick one (Shift-Tab) and send again",
                    );
                }
            }
        }
        self.parked.insert(
            session_id.clone(),
            Parked {
                message_id,
                text,
                request,
            },
        );
        self.release_parked(&session_id, error);
    }

    /// A message whose conversation was deleted before it could go out.
    fn dropped_for_deleted(&mut self, text: String) {
        self.remember(text);
        self.notify(
            "Message not sent: its conversation was deleted (the text is in history)",
            Tone::Warn,
        );
    }

    /// The parked first message of the session goes out once no mode write
    /// of it is pending and the last one succeeded. When the last one failed
    /// and no newer choice waits, it goes nowhere: never under another mode.
    fn release_parked(&mut self, session_id: &str, error: Option<&str>) {
        let Some(ready) = self.mode_writes.ready(session_id) else {
            return;
        };
        let Some(parked) = self.parked.remove(session_id) else {
            return;
        };
        if ready {
            self.mode_writes.released(session_id);
            self.send_prepared(
                session_id.to_string(),
                parked.message_id,
                parked.text,
                parked.request,
            );
            return;
        }
        self.outbox.sent(session_id, &parked.message_id, false);
        let why = error.unwrap_or("the last change failed");
        self.send_failed(
            session_id,
            &parked.message_id,
            parked.text,
            true,
            format!("could not set permissions: {why}; message not sent"),
        );
    }

    /// Phase two of a send: `harness::send`.
    fn send_prepared(&self, session_id: String, message_id: String, text: String, request: Value) {
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call("harness::send", request)
                .await
                .map(|_| ())
                .map_err(err);
            Reply::Sent {
                session_id,
                message_id,
                text,
                result,
            }
        });
    }

    fn stop(&mut self) {
        let Some(session_id) = self.current.clone() else {
            return;
        };
        self.act(
            "harness::stop",
            json!({ "session_id": session_id, "quiet_deadlines": true }),
            "Stopping the turn…",
            None,
        );
    }

    fn compact(&mut self, instructions: &str) {
        let Some(session_id) = self.current.clone() else {
            self.notify("No conversation to compact", Tone::Warn);
            return;
        };
        let mut payload = json!({ "session_id": session_id });
        if !instructions.is_empty() {
            payload["instructions"] = json!(instructions);
        }
        self.notify("Compacting the conversation…", Tone::Info);
        self.act(
            "harness::compact",
            payload,
            "Conversation compacted",
            Some(SLOW_CALL_TIMEOUT_MS),
        );
    }

    fn fork(&mut self) {
        let (Some(session_id), Some(entry)) = (
            self.current.clone(),
            self.transcript.entries().last().map(|e| e.entry_id.clone()),
        ) else {
            self.notify("No conversation to fork", Tone::Warn);
            return;
        };
        let title = format!("{} (fork)", self.session_title(&session_id));
        let navigation = self.navigation;
        let engine = self.engine.clone();
        self.spawn(async move {
            let result = engine
                .call(
                    "session::fork",
                    json!({ "session_id": session_id, "entry_id": entry, "title": title }),
                )
                .await
                .map_err(err)
                .and_then(|v| {
                    v.get("session_id")
                        .or_else(|| v.pointer("/session/session_id"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| "session::fork returned no session id".to_string())
                });
            Reply::Forked { navigation, result }
        });
    }

    // ------------------------------------------------------------- pickers

    pub fn open_palette(&mut self) {
        let mut actions = Vec::new();
        let mut title = "Commands";
        if self.view == View::Chat
            && self.focus == Focus::Transcript
            && let Some(item) = self.selected_item()
        {
            title = "Message actions";
            match item {
                Item::Call(_) | Item::Group { .. } => {
                    actions.push(("result", "Show function result", "Enter"))
                }
                Item::Thinking { .. } => actions.push(("result", "Show details", "Enter")),
                _ if self.transcript.has_image(item.entry_id()) => {
                    actions.push(("preview", "Preview message image", ""))
                }
                _ => {}
            }
            if self.aside_parent.is_none() {
                actions.push(("side", "Open side chat from this message", "s"));
            }
            actions.extend([
                ("changes", "Review changes in this turn", ":changes"),
                ("traces this", "Show conversation traces", "t"),
            ]);
        }
        let mut all = actions.clone();
        all.extend(
            COMMANDS
                .iter()
                .copied()
                .filter(|cmd| !actions.iter().any(|a| a.0 == cmd.0)),
        );
        let items = all
            .into_iter()
            .map(|(value, label, detail)| PickItem {
                label: label.into(),
                detail: detail.into(),
                value: value.into(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(title, Purpose::Command, items)));
    }

    fn open_models(&mut self) {
        if self.connection.status == connect::Status::Ready {
            self.pick_connected_model(None);
        } else {
            self.open_connect();
        }
    }

    fn open_efforts(&mut self) {
        let items = EFFORTS
            .iter()
            .map(|e| PickItem {
                label: (*e).to_string(),
                detail: if *e == "default" {
                    "the provider decides".to_string()
                } else {
                    String::new()
                },
                value: (*e).to_string(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(
            "Reasoning effort",
            Purpose::Effort,
            items,
        )));
    }

    fn open_agents(&mut self) {
        let items = self
            .agents
            .iter()
            .filter(|a| !a.hidden || a.id == self.agent)
            .map(|a| PickItem {
                label: format!("{} {}", a.logo.as_deref().unwrap_or("·"), a.label()),
                detail: a
                    .description
                    .as_deref()
                    .map(|d| text::truncate(&text::one_line(d), 70))
                    .unwrap_or_default(),
                value: a.id.clone(),
            })
            .collect();
        self.popup = Some(Popup::Picker(Picker::new(
            "Agent profile",
            Purpose::Agent,
            items,
        )));
    }

    fn open_tree(&mut self) {
        if self.current.is_none() {
            self.notify("Open a conversation to see its sub-agents", Tone::Warn);
            return;
        }
        self.load_tree();
        let items = self.tree_items();
        self.popup = Some(Popup::Picker(Picker::new(
            "Sub-agents",
            Purpose::Tree,
            items,
        )));
    }

    fn tree_items(&self) -> Vec<PickItem> {
        self.node_items(&self.tree)
    }

    fn node_items(&self, nodes: &[TreeNode]) -> Vec<PickItem> {
        nodes
            .iter()
            .map(|node| {
                let status = self.sessions.sub_agent_label(&node.session_id);
                let glyph = match status {
                    "working" => "◐",
                    "awaiting answer" => "?",
                    "finished · unread" | "done" => "✓",
                    "error" | "error · unread" => "✖",
                    _ => "○",
                };
                PickItem {
                    label: format!(
                        "{}{}{glyph} {}",
                        "  ".repeat(node.depth.saturating_sub(1)),
                        if node.depth > 0 { "↳ " } else { "" },
                        self.session_title(&node.session_id)
                    ),
                    detail: status.to_string(),
                    value: node.session_id.clone(),
                }
            })
            .collect()
    }

    fn open_queue(&mut self) {
        let mut items: Vec<PickItem> = self
            .queued
            .iter()
            .filter(|q| q.is_direct())
            .map(|q| PickItem {
                label: text::truncate(&text::one_line(&q.text()), 70),
                detail: String::new(),
                value: q.entry_id.clone(),
            })
            .collect();
        items.extend(self.held_messages().iter().map(|h| PickItem {
            label: text::truncate(&text::one_line(&h.text), 70),
            detail: "held".to_string(),
            value: h.id.clone(),
        }));
        if items.is_empty() {
            self.notify("The queue is empty", Tone::Info);
            return;
        }
        self.popup = Some(Popup::Picker(Picker::new(
            "Remove from the queue",
            Purpose::Queue,
            items,
        )));
    }

    fn open_rename(&mut self) {
        let Some(session_id) = self.current.clone() else {
            self.notify("No conversation to rename", Tone::Warn);
            return;
        };
        let mut input = Composer::default();
        input.set(&self.session_title(&session_id));
        self.popup = Some(Popup::Rename { input, session_id });
    }

    pub fn open_traces(&mut self, session: Option<String>) {
        self.view = View::Traces;
        if session.is_some() || self.traces.session.is_some() {
            self.traces.session = session;
        }
        self.load_traces();
    }

    fn run_command(&mut self, command: &str) {
        match command {
            "result" => {
                self.toggle_selected(Some(true));
                self.view_version += 1;
            }
            "preview" => {
                if let Some(entry) = self.selected_item().map(|item| item.entry_id().to_owned()) {
                    self.open_message_images(entry);
                }
            }
            "artifacts" => self.open_panel(Purpose::Artifacts),
            "changes" => self.open_panel(Purpose::Changes),
            "side" | "summarize" | "bring-back" | "side-keep" | "side-close" => {
                self.side_command(command)
            }
            "new" => self.new_chat(),
            "sessions" => self.open_sessions(),
            "edit" | "permissions" => {
                let mut input = Composer::default();
                input.set(&format!("{command} "));
                self.command_line = Some(input);
            }
            "commands" => self.open_palette(),
            "model" => self.open_models(),
            "connect" => self.open_connect(),
            "effort" => self.open_efforts(),
            "agent" => self.open_agents(),
            "compact" => self.compact(""),
            "tree" => self.open_tree(),
            "parent" => {
                match self
                    .current_meta()
                    .and_then(|m| m.side_parent().or_else(|| m.parent_id()))
                    .map(str::to_string)
                {
                    Some(parent) => self.open_session(parent),
                    None => self.notify("This conversation has no parent session", Tone::Info),
                }
            }
            "traces" => self.open_traces(None),
            "traces this" => match self.current.clone() {
                Some(id) => self.open_traces(Some(id)),
                None => self.notify("Open a conversation first", Tone::Warn),
            },
            "approvals" => self.open_approvals(),
            "queue" => self.open_queue(),
            "rename" => self.open_rename(),
            "fork" => self.fork(),
            "delete" => {
                if let Some(id) = self.current.clone() {
                    self.confirm_delete(id);
                }
            }
            "stop" => self.stop(),
            "reload" => {
                self.load_sessions();
                self.load_catalogs();
                if let Some(id) = self.current.clone() {
                    self.enter_session(id);
                }
            }
            "sidebar" => self.show_sidebar = !self.show_sidebar,
            "help" => self.popup = Some(Popup::Help),
            "quit" => self.should_quit = true,
            _ => {}
        }
    }

    fn open_approvals(&mut self) {
        if self.approvals.is_empty() {
            self.notify("No pending approvals", Tone::Info);
        } else {
            self.approval_detail_scroll = 0;
            self.popup = Some(Popup::Approvals {
                key: self.approvals.first().map(approval_key),
            });
        }
    }

    fn confirm_delete(&mut self, session_id: String) {
        let title = self.session_title(&session_id);
        self.popup = Some(Popup::Confirm {
            message: format!("Delete “{title}” and its sub-agents?"),
            action: ConfirmAction::Delete(session_id),
        });
    }

    fn choose(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::Command => self.run_command(&value),
            Purpose::Provider => self.choose_provider(&value),
            Purpose::Model | Purpose::Effort
                if self
                    .current_meta()
                    .and_then(SessionMeta::side_parent)
                    .is_some() =>
            {
                self.notify(
                    "A side chat inherits its parent's model and effort",
                    Tone::Info,
                );
            }
            Purpose::Model => {
                self.notify(format!("Model: {}", short_model(&value)), Tone::Info);
                self.model = Some(value);
            }
            Purpose::Effort => {
                self.notify(format!("Reasoning effort: {value}"), Tone::Info);
                self.effort = Some(value);
            }
            Purpose::Agent => {
                let applies_now = self.current.is_none() || self.fresh;
                self.agent = value;
                if applies_now {
                    self.notify(format!("Agent profile: {}", self.agent), Tone::Info);
                } else {
                    self.notify(
                        format!(
                            "Agent profile {} applies from the next conversation (Ctrl-N)",
                            self.agent
                        ),
                        Tone::Info,
                    );
                }
            }
            Purpose::Tree | Purpose::SubAgents => self.open_session(value),
            Purpose::Session => self.choose_session(value),
            Purpose::Artifacts | Purpose::Changes => {}
            Purpose::Queue if value.starts_with(HELD_PREFIX) => {
                if let Some(session_id) = remove_held(
                    &mut self.outbox,
                    &mut self.field,
                    &mut self.composer,
                    &value,
                ) {
                    self.notify("Held message removed", Tone::Info);
                    // The rest of its queue goes on, through the usual
                    // stall and in-flight checks.
                    self.drain(&session_id);
                }
            }
            Purpose::Queue => {
                if let Some(session_id) = self.current.clone() {
                    // The queue is reloaded from the engine once it answers,
                    // whatever the answer: never guessed locally.
                    let engine = self.engine.clone();
                    self.spawn(async move {
                        let result = engine
                            .call(
                                "harness::unqueue",
                                json!({ "session_id": session_id, "entry_id": value }),
                            )
                            .await
                            .map(|_| ())
                            .map_err(err);
                        Reply::Unqueued {
                            session_id,
                            entry_id: value,
                            result,
                        }
                    });
                }
            }
        }
    }

    // ---------------------------------------------------------------- ask

    /// Keep `text` in the sent history, where Up recalls it.
    fn remember(&mut self, text: String) {
        if self.history.last() != Some(&text) {
            self.history.push(text);
        }
        self.field.history_pos = None;
    }

    /// The question goes away (answered elsewhere, dismissed, the turn
    /// moved on): an answer being typed pops, and the owner it suspended
    /// comes back as it was.
    fn drop_ask(&mut self) {
        self.ask = None;
        self.abandon_answer();
    }

    /// An answer being typed loses its question: it pops, and its
    /// unfinished text is kept in history instead of vanishing.
    fn abandon_answer(&mut self) {
        if let Some(text) = self.field.abandon_answer(&mut self.composer)
            && !text.trim().is_empty()
        {
            self.remember(text);
            self.notify(
                "The question went away; your unfinished answer is in history (Up)",
                Tone::Info,
            );
        }
    }

    fn refresh_ask(&mut self) {
        if self.is_working() {
            self.drop_ask();
            return;
        }
        match pending_ask(&self.items) {
            Some(AskLookup::Ready { call_id, questions }) => {
                if self.dismissed_asks.contains(&call_id) {
                    return;
                }
                if self.ask.as_ref().is_none_or(|a| a.call_id != call_id) {
                    // A new question: an answer typed for the old one ends,
                    // its text kept in history.
                    self.abandon_answer();
                    self.ask = Some(AskState::new(call_id, questions));
                    self.focus = Focus::Composer;
                }
            }
            Some(AskLookup::NeedsFetch(ids)) => self.fetch_entries(ids),
            None => self.drop_ask(),
        }
    }

    fn record_answer(&mut self, answer: String) {
        let Some(ask) = self.ask.as_mut() else {
            return;
        };
        ask.answers.push(answer);
        ask.index += 1;
        ask.sel = 0;
        ask.typing_other = false;
        ask.checked = vec![false; ask.question().map_or(0, |q| q.options.len())];
        if ask.index < ask.questions.len() {
            return;
        }
        let Some(ask) = self.ask.take() else {
            return;
        };
        self.dismissed_asks.insert(ask.call_id.clone());
        let message = answers_message(&ask);
        // Generated text: it never reuses a failed draft's key.
        self.send_text(message, None);
    }

    fn ask_key(&mut self, key: &KeyEvent) -> bool {
        let Some(ask) = self.ask.as_mut() else {
            return false;
        };
        if ask.typing_other {
            if key.code == KeyCode::Esc {
                // The answer is cancelled: the owner it suspended (the
                // draft, or a queued edit) comes back as it was.
                ask.typing_other = false;
                self.field.end_answer(&mut self.composer);
                return true;
            }
            return false;
        }
        let Some(question) = ask.question().cloned() else {
            return false;
        };
        let count = question.options.len();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') if !ctrl(key) => ask.sel = ask.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if !ctrl(key) => ask.sel = (ask.sel + 1).min(count),
            KeyCode::Char(' ') if question.multi_select && ask.sel < count => {
                ask.checked[ask.sel] = !ask.checked[ask.sel];
            }
            KeyCode::Char(c @ '1'..='9') if !question.multi_select => {
                let i = c as usize - '1' as usize;
                if i < count {
                    let label = question.options[i].label.clone();
                    self.record_answer(label);
                }
            }
            KeyCode::Enter => {
                if ask.sel >= count {
                    ask.typing_other = true;
                    self.mode = start_answer(&mut self.field, &mut self.composer, "");
                    self.pending.clear();
                } else if question.multi_select {
                    let mut picked: Vec<String> = question
                        .options
                        .iter()
                        .zip(&ask.checked)
                        .filter(|(_, c)| **c)
                        .map(|(o, _)| o.label.clone())
                        .collect();
                    if picked.is_empty() {
                        picked.push(question.options[ask.sel].label.clone());
                    }
                    self.record_answer(picked.join(", "));
                } else {
                    let label = question.options[ask.sel].label.clone();
                    self.record_answer(label);
                }
            }
            KeyCode::Esc => {
                self.dismissed_asks.insert(ask.call_id.clone());
                self.drop_ask();
                self.notify(
                    "Question dismissed: answer in a message if you want",
                    Tone::Info,
                );
            }
            KeyCode::Char(c) if !ctrl(key) && !alt(key) => {
                ask.typing_other = true;
                ask.sel = count;
                self.mode = start_answer(&mut self.field, &mut self.composer, &c.to_string());
                self.pending.clear();
            }
            _ => return false,
        }
        true
    }

    // ----------------------------------------------------------- suggest

    fn update_suggest(&mut self) {
        if let Some((start, query)) = self.composer.token('/') {
            if query.contains('/') && !query.starts_with("skill:") {
                self.suggest = None;
                return;
            }
            let q = query.to_lowercase();
            let mut items: Vec<PickItem> = SLASH_COMMANDS
                .iter()
                .filter(|(c, d)| c[1..].contains(q.as_str()) || d.contains(q.as_str()))
                .map(|(c, d)| PickItem {
                    label: (*c).to_string(),
                    detail: (*d).to_string(),
                    value: format!("{c} "),
                })
                .collect();
            items.extend(
                self.skills
                    .iter()
                    .filter(|s| format!("skill:{}", s.id).contains(q.as_str()))
                    .take(30)
                    .map(|s| PickItem {
                        label: format!("/skill:{}", s.id),
                        detail: s.title.clone().unwrap_or_default(),
                        value: format!("/skill:{} ", s.id),
                    }),
            );
            self.suggest = (!items.is_empty()).then_some(Suggest {
                kind: SuggestKind::Slash,
                start,
                query,
                items,
                sel: 0,
            });
            return;
        }
        if let Some((start, query)) = self.composer.token('@') {
            let changed = self
                .suggest
                .as_ref()
                .is_none_or(|s| s.kind != SuggestKind::File || s.query != query);
            if changed {
                // Matches of the previous query would be accepted as if
                // they answered this one: start empty until they arrive.
                self.suggest = Some(Suggest {
                    kind: SuggestKind::File,
                    start,
                    query: query.clone(),
                    items: Vec::new(),
                    sel: 0,
                });
                self.search_files(query);
            }
            return;
        }
        self.suggest = None;
    }

    fn search_files(&mut self, query: String) {
        let engine = self.engine.clone();
        let Some(cwd) = self.conversation_root().map(str::to_owned) else {
            if self.direct_meta.is_some() {
                self.suggest = None;
                self.notify(
                    "This conversation has no recorded working folder",
                    Tone::Info,
                );
            }
            return;
        };
        let generation = self.navigation;
        self.spawn(async move {
            let result = engine
                .call(
                    "coder::search",
                    json!({
                        "path": cwd,
                        "query": query,
                        "search_content": false,
                        "search_paths": true,
                        "fuzzy_paths": true,
                        "respect_gitignore": true,
                        "include_hidden": false,
                        "max_matches": 30,
                    }),
                )
                .await
                .map(|v| {
                    v.get("path_matches")
                        .and_then(Value::as_array)
                        .map(|list| {
                            list.iter()
                                .filter(|m| m.get("kind").and_then(Value::as_str) != Some("dir"))
                                .filter_map(|m| {
                                    m.as_str()
                                        .or_else(|| m.get("path").and_then(Value::as_str))
                                        .map(|p| {
                                            p.strip_prefix(&cwd)
                                                .map_or(p, |r| r.trim_start_matches('/'))
                                                .to_string()
                                        })
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .map_err(err);
            Reply::Files {
                query,
                generation,
                result,
            }
        });
    }

    fn accept_suggest(&mut self) {
        let Some(suggest) = self.suggest.take() else {
            return;
        };
        let Some(item) = suggest.items.get(suggest.sel) else {
            return;
        };
        let replacement = match suggest.kind {
            SuggestKind::Slash => item.value.clone(),
            SuggestKind::File => format!("#file({}) ", item.value),
        };
        self.composer.replace_token(suggest.start, &replacement);
    }

    // ------------------------------------------------------------- events

    pub fn handle(&mut self, event: AppEvent) {
        match event {
            AppEvent::Input(Event::Key(key)) => self.on_key(key),
            AppEvent::Input(Event::Paste(text)) => self.on_paste(&text),
            AppEvent::Input(Event::Mouse(mouse)) => self.on_mouse(mouse),
            AppEvent::Input(_) => {}
            AppEvent::KittyGraphics => self.kitty_graphics_confirmed(),
            AppEvent::Tick => self.on_tick(),
            AppEvent::Engine(topic, value) => self.on_engine(topic, &value),
            AppEvent::Reply(reply) => self.on_reply(reply),
            // The main loop stops on it before it reaches the app.
            AppEvent::InputError(_) => {}
        }
        // Whatever changed the field's owner (a push, a pop, an answer
        // cancelled or abandoned, a draft given back), a suggestion opened
        // for the text that left is stale.
        self.observe_draft();
        if self.field.take_owner_changed() {
            self.suggest = None;
        }
    }

    fn on_tick(&mut self) {
        self.tick_connection();
        self.tick_search();
        self.save_due_draft();
        self.spinner = self.spinner.wrapping_add(1);
        if self
            .notice
            .as_ref()
            .is_some_and(|n| n.at.elapsed() > Duration::from_secs(6))
        {
            self.notice = None;
        }
        if self
            .sessions_refresh_due
            .is_some_and(|due| Instant::now() >= due)
        {
            self.sessions_refresh_due = None;
            self.load_sessions();
        }
        if self.browse.jump.is_none()
            && self.cache.at_top
            && self.transcript.has_more
            && !self.transcript.loading_older
        {
            self.load_tail(true);
        }
        if self.ask_retry_at.is_some_and(|due| Instant::now() >= due) {
            self.ask_retry_at = None;
            self.refresh_ask();
        }
    }

    fn refresh_sessions_soon(&mut self) {
        if !self._global_subs.is_empty() && self.sessions_refresh_due.is_none() {
            self.sessions_refresh_due = Some(Instant::now() + Duration::from_millis(300));
        }
    }

    fn on_engine(&mut self, topic: Topic, event: &Value) {
        let session_id = event
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let is_current = self.current.as_deref() == Some(session_id.as_str());
        match topic {
            Topic::ModelCatalogChanged => {
                self.connection.refresh_due = Some(Instant::now() + Duration::from_millis(300))
            }
            Topic::SessionCreated => self.refresh_sessions_soon(),
            Topic::SessionMeta => {
                let title = event
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let metadata = event.get("metadata").filter(|m| m.is_object()).cloned();
                // Recorded with an epoch, so a list read that started before
                // it cannot undo it; a session without a row gets none.
                if let Some(meta) = self
                    .direct_meta
                    .as_mut()
                    .filter(|m| m.session_id == session_id)
                {
                    if let Some(title) = &title {
                        meta.title.clone_from(title);
                    }
                    if let Some(value) = &metadata {
                        meta.metadata.clone_from(value);
                    }
                }
                if self.sessions.meta_event(&session_id, title, metadata) {
                    self.refresh_sessions_soon();
                }
                self.sub_agents = sessions::SubAgents::from_rows(self.sessions.rows());
                self.refresh_session_picker();
            }
            Topic::SessionStatus => {
                let status = event.get("status").and_then(Value::as_str).unwrap_or("");
                let reason = event
                    .get("status_reason")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                // A session without a row (a sub-agent, an automation, a
                // conversation another client started) gets none from this:
                // the list read decides whether it is one to show.
                if self
                    .sessions
                    .status_event(&session_id, status, reason, now_ms())
                {
                    self.refresh_sessions_soon();
                }
                if is_current {
                    self.sessions.visit(&session_id);
                }
                self.refresh_session_picker();
                if is_current {
                    if status != "working" {
                        self.fresh = false;
                        self.load_status();
                    }
                    self.refresh_ask();
                }
            }
            Topic::SessionDeleted => {
                let parent = self.aside_parent.clone().or_else(|| {
                    self.current_meta()
                        .and_then(SessionMeta::side_parent)
                        .map(str::to_owned)
                });
                self.sessions.remove(&session_id);
                self.sub_agents = sessions::SubAgents::from_rows(self.sessions.rows());
                self.refresh_session_picker();
                self.outbox.forget(&session_id);
                self.mode_writes.forget(&session_id);
                self.parked.remove(&session_id);
                self.submissions.forget(&session_id);
                if is_current {
                    if let Some(parent) = parent {
                        self.open_session(parent);
                    } else {
                        self.new_chat();
                    }
                    self.notify("The conversation was deleted", Tone::Warn);
                }
            }
            Topic::MessageAdded | Topic::MessageUpdated => {
                if self.transcript.session_id != session_id {
                    return;
                }
                if let Some(entry) = Entry::from_event(event) {
                    if self
                        .pending_user
                        .as_ref()
                        .is_some_and(|(id, _)| *id == entry.entry_id)
                    {
                        self.pending_user = None;
                    }
                    self.transcript.upsert(entry);
                }
            }
            Topic::ObserversChanged => {
                if is_current {
                    self.load_observers();
                }
            }
            Topic::MessageQueued => {
                if is_current {
                    self.load_status();
                }
            }
            Topic::ApprovalCreated => {
                if let Ok(approval) = serde_json::from_value::<Approval>(event.clone())
                    // A late creation event must not bring back a call
                    // decided here whose answer is still in flight.
                    && !in_flight(&self.deciding, &approval)
                {
                    let key = approval_key(&approval);
                    let known = self.approval_index(&key).is_some();
                    self.record_approval_event(ApprovalEvent::Created(approval));
                    if !known && self.popup.is_none() {
                        self.approval_detail_scroll = 0;
                        self.popup = Some(Popup::Approvals { key: Some(key) });
                    }
                }
            }
            Topic::ApprovalResolved => {
                let function_call_id = event
                    .get("function_call_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let pending_at = event.get("pending_at").and_then(Value::as_i64);
                let resolved_at = event.get("resolved_at").and_then(Value::as_i64);
                // Decided here and over: its card does not come back.
                self.deciding.retain(|(session, call, since)| {
                    !(*session == session_id
                        && *call == function_call_id
                        && hold_ended(*since, pending_at, resolved_at))
                });
                self.record_approval_event(ApprovalEvent::Resolved {
                    session_id,
                    function_call_id,
                    pending_at,
                    resolved_at,
                });
            }
        }
    }

    /// A numbered mode write for `session_id` was confirmed as `mode`. True
    /// when it is now the mode on the status line.
    fn mode_confirmed(&mut self, session_id: &str, seq: u64, mode: &str) -> bool {
        // The session's chosen mode is dropped by `ModeWrites` itself, once
        // its latest write is confirmed.
        if self.current.as_deref() != Some(session_id) {
            return false;
        }
        // A settings read of this session issued before the write is stale.
        self.settings_gen += 1;
        // Writes can answer out of order: an older one never overrides.
        let latest = self.mode_writes.is_latest(session_id, seq);
        if latest {
            self.permission_mode = Some(mode.to_string());
        }
        latest
    }

    /// Only this send's "sending…" echo goes; a later send keeps its own.
    fn drop_echo(&mut self, message_id: &str) {
        let entry_id = format!("e_idem_{message_id}");
        if self
            .pending_user
            .as_ref()
            .is_some_and(|(id, _)| *id == entry_id)
        {
            self.pending_user = None;
        }
    }

    /// A send to the session failed. With messages held behind it, or a
    /// newer mode choice now on the wire, it goes back to the head of the
    /// held ones so the order holds; nothing more goes out on its own
    /// unless that newer mode gets set. Otherwise the text comes back as a
    /// draft.
    fn send_failed(
        &mut self,
        session_id: &str,
        message_id: &str,
        text: String,
        mode_failed: bool,
        error: String,
    ) {
        // While quitting it is kept as its conversation's draft instead.
        if self.submissions.failed(message_id) {
            return;
        }
        let newer_mode = mode_failed && self.mode_writes.busy(session_id);
        if self.outbox.held(session_id).is_empty() && !newer_mode {
            self.on_sent(session_id.to_string(), message_id, text, Err(error));
            return;
        }
        self.drop_echo(message_id);
        self.outbox
            .requeue_front(session_id, text, Some(message_id.to_string()));
        let held = self.outbox.held(session_id).len();
        if newer_mode {
            self.notify(
                format!("Held until the newer permission mode is set: {error}"),
                Tone::Warn,
            );
            return;
        }
        self.outbox.stall(session_id);
        let what = if mode_failed {
            "The permission mode could not be set"
        } else {
            "Send failed"
        };
        self.notify(
            format!(
                "{what}; nothing was sent, {held} message(s) held (↑ edits, Enter on an empty field sends them): {error}"
            ),
            Tone::Error,
        );
    }

    /// `harness::send` answered for `text`.
    fn on_sent(
        &mut self,
        session_id: String,
        message_id: &str,
        text: String,
        result: Result<(), String>,
    ) {
        match result {
            Ok(()) => {
                self.draft_created(&session_id);
                if let Some((id, title)) = self.title_for.take() {
                    if id == session_id {
                        self.act(
                            "session::set-meta",
                            json!({ "session_id": id, "title": title }),
                            "",
                            None,
                        );
                    } else {
                        self.title_for = Some((id, title));
                    }
                }
                if self.current.as_deref() == Some(session_id.as_str()) {
                    self.load_status();
                    // Started here with no mode picked: the gate's default.
                    if self.permission_mode.is_none() {
                        self.load_settings();
                    }
                }
                self.refresh_sessions_soon();
            }
            Err(e) => {
                self.drop_echo(message_id);
                // The text comes back to the field it was typed in when that
                // is an empty, ordinary draft: never over a new draft, into
                // another conversation's field, or into a field that holds a
                // free-text answer or a queued message being edited, where
                // Enter would send it as something else.
                let same_session = self.current.as_deref() == Some(session_id.as_str());
                if self.field.accepts(&self.composer, same_session) {
                    // Sent again unchanged, it reuses this key.
                    self.field
                        .restore_failed(&mut self.composer, &session_id, &text, message_id);
                    self.notify(format!("Send failed: {e}"), Tone::Error);
                } else {
                    self.remember(text);
                    self.notify(
                        format!("Send failed; the message is in history (Up): {e}"),
                        Tone::Error,
                    );
                }
            }
        }
    }

    fn on_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Browser(reply) => self.browser_reply(reply),
            Reply::Draft(reply) => self.draft_reply(reply),
            Reply::Sessions { epoch, result } => {
                self.sessions_in_flight = false;
                match result {
                    Ok(sessions) => {
                        self.sessions.list_reply(sessions, epoch);
                        self.sessions_loaded = true;
                        self.sub_agents = sessions::SubAgents::from_rows(self.sessions.rows());
                        self.refresh_session_picker();
                        let count = self.sidebar_sessions().len();
                        self.sidebar_sel = self.sidebar_sel.min(count.saturating_sub(1));
                    }
                    Err(e) => self.notify(e, Tone::Error),
                }
                if std::mem::take(&mut self.sessions_again) {
                    self.load_sessions();
                }
            }
            Reply::Tail {
                session_id,
                older,
                generation,
                result,
            } => {
                if generation != self.browse.tail_generation
                    || self.current.as_deref() != Some(session_id.as_str())
                {
                    return;
                }
                match result {
                    Ok(page) => {
                        self.transcript.load_page(page, older);
                        if let Some(entry) = self.browse.jump.take() {
                            self.sync();
                            self.reveal_entry(&entry);
                        }
                        // Tail pages collapse activity runs; fetch them whole so
                        // calls show their files, commands and diffs.
                        let elided: Vec<String> = self
                            .transcript
                            .entries()
                            .iter()
                            .filter(|e| e.elided)
                            .map(|e| e.entry_id.clone())
                            .collect();
                        for chunk in elided.chunks(50) {
                            self.fetch_entries(chunk.to_vec());
                        }
                        if older {
                            self.cache.at_top = false;
                        }
                    }
                    Err(e) => {
                        self.browse.jump = None;
                        self.transcript.loaded = true;
                        self.transcript.loading_older = false;
                        self.notify(e, Tone::Error);
                    }
                }
            }
            Reply::Range {
                session_id,
                ids,
                result,
            } => {
                if self.current.as_deref() != Some(session_id.as_str()) {
                    return;
                }
                // Only these were answered; other ranges are still in flight.
                for id in &ids {
                    self.fetching.remove(id);
                }
                match result {
                    Ok(entries) => {
                        self.transcript.replace_entries(entries);
                        self.ask_retry_attempts = 0;
                    }
                    Err(e) => {
                        self.notify(e, Tone::Error);
                        // A question card waiting for these entries would
                        // otherwise never show: try again, backing off.
                        let needed = matches!(
                            pending_ask(&self.items),
                            Some(AskLookup::NeedsFetch(wanted))
                                if wanted.iter().any(|id| ids.contains(id))
                        );
                        if needed {
                            let delay = ask_retry_delay(self.ask_retry_attempts);
                            self.ask_retry_attempts = self.ask_retry_attempts.saturating_add(1);
                            self.ask_retry_at = Some(Instant::now() + delay);
                        }
                    }
                }
            }
            Reply::Prepared {
                session_id,
                message_id,
                text,
                request,
                needs_mode,
                result,
            } => self.on_prepared(session_id, message_id, text, request, needs_mode, result),
            // Its conversation was deleted meanwhile: nothing more to do,
            // only a failed message's text is kept.
            Reply::Sent {
                session_id,
                message_id,
                text,
                result,
            } if self.sessions.is_deleted(&session_id) => {
                self.submissions.settled(&message_id);
                if result.is_err() {
                    self.dropped_for_deleted(text);
                }
            }
            Reply::Sent {
                session_id,
                message_id,
                text,
                result,
            } => {
                self.outbox.sent(&session_id, &message_id, result.is_ok());
                match result {
                    Ok(()) => {
                        self.submissions.settled(&message_id);
                        self.on_sent(session_id.clone(), &message_id, text, Ok(()));
                        // The first message went out under the chosen mode:
                        // the held ones follow, one at a time, in order.
                        self.drain(&session_id);
                    }
                    Err(e) => self.send_failed(&session_id, &message_id, text, false, e),
                }
            }
            Reply::ModeSet { session_id, .. } if self.sessions.is_deleted(&session_id) => {}
            Reply::ModeSet { session_id, write } => {
                let ok = write.result.is_ok();
                let failed = match write.result {
                    Ok(mode) => {
                        if self.mode_confirmed(&session_id, write.seq, &mode) {
                            self.notify(format!("Permissions: {mode}"), Tone::Info);
                        }
                        None
                    }
                    Err(e) => {
                        if self.current.as_deref() == Some(session_id.as_str()) {
                            self.load_settings();
                        }
                        Some(e)
                    }
                };
                self.mode_write_settled(&session_id, ok);
                if self.parked.contains_key(&session_id) {
                    // The parked first message goes out, or fails, once no
                    // write of its session is pending.
                    self.release_parked(&session_id, failed.as_deref());
                    if let Some(e) = failed
                        && self.parked.contains_key(&session_id)
                    {
                        self.notify(format!("Permissions unchanged: {e}"), Tone::Error);
                    }
                } else {
                    let held = self.outbox.held(&session_id).len();
                    match self
                        .mode_writes
                        .after_write(&session_id, failed.is_none(), held > 0)
                    {
                        // The chosen mode is set, or a choice cleared with
                        // `:perm off` failed (it no longer applies): held
                        // messages may go out, under the engine's mode.
                        AfterWrite::Release => {
                            self.outbox.resume(&session_id);
                            self.drain(&session_id);
                        }
                        // No newer choice waits: send nothing under the
                        // default mode; the messages stay, editable.
                        AfterWrite::Stall => {
                            self.outbox.stall(&session_id);
                            self.notify(
                                format!(
                                    "The permission mode could not be set; {held} held message(s) not sent (↑ edits, Enter on an empty field sends them): {}",
                                    failed.unwrap_or_default()
                                ),
                                Tone::Error,
                            );
                        }
                        AfterWrite::Report => self.notify(
                            format!("Permissions unchanged: {}", failed.unwrap_or_default()),
                            Tone::Error,
                        ),
                    }
                }
            }
            Reply::QueueEdited {
                session_id,
                entry_id,
                text,
                result,
            } => {
                let is_current = self.current.as_deref() == Some(session_id.as_str());
                if is_current {
                    self.load_status();
                }
                let removed = rejected_edit(
                    &self.unqueued,
                    &session_id,
                    &entry_id,
                    self.field.accepts(&self.composer, is_current),
                );
                match (result, removed) {
                    (Ok(()), _) => self.notify("Queued message updated", Tone::Info),
                    // Back into the field only when it holds an empty draft
                    // of this conversation; never over another edit, an
                    // answer, or another conversation's draft.
                    (Err(e), RejectedEdit::Reopen) => {
                        self.begin_queued_edit(entry_id, &text);
                        self.notify(
                            format!("The queued message was not updated: {e}"),
                            Tone::Error,
                        );
                    }
                    (Err(_), RejectedEdit::Removed) => {
                        self.remember(text);
                        self.notify(
                            "The queued message was removed, so your edit was not saved; it is in history (Up)",
                            Tone::Warn,
                        );
                    }
                    (Err(e), RejectedEdit::ToHistory) => {
                        self.remember(text);
                        self.notify(
                            format!(
                                "The queued message was not updated; your text is in history (Up): {e}"
                            ),
                            Tone::Error,
                        );
                    }
                }
            }
            Reply::Unqueued {
                session_id,
                entry_id,
                result,
            } => {
                let is_current = self.current.as_deref() == Some(session_id.as_str());
                if is_current {
                    // The status refresh still runs; until it answers, the
                    // cached queue is corrected below.
                    self.load_status();
                }
                match result {
                    Ok(()) => {
                        // A later answer to an edit of it must not reopen it.
                        self.unqueued.insert((session_id.clone(), entry_id.clone()));
                        // The cached queue is the current session's only.
                        let mut other = Vec::new();
                        let queued = if is_current {
                            &mut self.queued
                        } else {
                            &mut other
                        };
                        if forget_unqueued(queued, &mut self.field, &mut self.composer, &entry_id) {
                            self.notify(
                                "Message removed from the queue, and its edit with it",
                                Tone::Info,
                            );
                        } else {
                            self.notify("Message removed from the queue", Tone::Info);
                        }
                    }
                    // The row stays: the message is still queued.
                    Err(e) => self.notify(e, Tone::Error),
                }
            }
            Reply::Status {
                session_id,
                generation,
                result,
            } => {
                if generation == self.status_gen
                    && self.current.as_deref() == Some(session_id.as_str())
                    && let Ok(report) = result
                {
                    self.queued = report.queued;
                    if report.context.is_some_and(|c| c.usable > 0) {
                        self.context = report.context;
                    }
                }
            }
            Reply::Catalog {
                ticket,
                result,
                logins,
            } => self.catalog_reply(ticket, result, logins),
            Reply::Connected {
                ticket,
                provider,
                result,
            } => self.connected_reply(ticket, &provider, result),
            Reply::Agents(Ok(agents)) => self.agents = agents,
            Reply::Skills(Ok(skills)) => self.skills = skills,
            Reply::Functions { generation, result } => {
                let present = result
                    .as_ref()
                    .map(|functions| functions.iter().any(|f| f == "approval::list-pending"))
                    .map_err(|_| ());
                match self.gate.answer(generation, present) {
                    Discovery::Applied => {
                        self.load_approvals();
                        self.load_settings();
                        self.gate_answered();
                    }
                    // The latest request failed and the gate is still
                    // unknown: a recorded choice keeps holding.
                    Discovery::StillPending => self.notify(
                        "Could not check for approval-gate; a chosen permission mode holds its messages until it is found (:reload retries, :perm off sends without it)",
                        Tone::Warn,
                    ),
                    // A superseded request: no notice, no change.
                    Discovery::Ignored => {}
                }
            }
            Reply::Approvals { generation, result } => {
                if generation != self.approvals_gen {
                    return;
                }
                let log = self.approval_log.take().unwrap_or_default();
                match result {
                    Ok(list) => self.approvals = settle_snapshot(list, &log, &self.deciding),
                    // The live list already holds the logged events.
                    Err(e) => self.notify(e, Tone::Error),
                }
            }
            Reply::Decided { approval, result } => {
                let key = approval_key(&approval);
                let deciding = self.deciding.remove(&key);
                match result {
                    Ok(message) => {
                        // Settled: a read still in flight may predate the
                        // engine's answer, so its reply replays the removal.
                        self.record_approval_event(ApprovalEvent::Decided(key));
                        self.notify(message, Tone::Info);
                        // What waits now, as the gate has it.
                        self.load_approvals();
                    }
                    // The card comes back at once: the gate that did not
                    // answer cannot be asked for the list. Not when its end was
                    // heard meanwhile, nor over a newer hold of the call.
                    Err(undone) if undone.unanswered => {
                        self.notify(undone.said, Tone::Error);
                        let held_again = self.approvals.iter().any(|a| {
                            is_approval(a, &approval.session_id, &approval.function_call_id)
                        });
                        if deciding && !held_again {
                            self.record_approval_event(ApprovalEvent::Created(*approval));
                        }
                    }
                    // The card comes back if the engine still holds it.
                    Err(undone) => {
                        self.notify(undone.said, Tone::Error);
                        self.load_approvals();
                    }
                }
            }
            Reply::Tree { root, result } => {
                if self.current.as_deref() != Some(root.as_str()) {
                    return;
                }
                if let Ok(tree) = result {
                    self.tree = tree;
                    self.tree_loaded = true;
                    let items = self.tree_items();
                    if let Some(Popup::Picker(picker)) = self.popup.as_mut()
                        && picker.purpose == Purpose::Tree
                    {
                        picker.replace_items(items);
                    }
                }
            }
            Reply::Files {
                query,
                generation,
                result,
            } => {
                if generation != self.navigation {
                    return;
                }
                if let Some(suggest) = self.suggest.as_mut()
                    && suggest.kind == SuggestKind::File
                    && suggest.query == query
                {
                    suggest.items = result
                        .unwrap_or_default()
                        .into_iter()
                        .map(|path| PickItem {
                            label: path.clone(),
                            detail: String::new(),
                            value: path,
                        })
                        .collect();
                    suggest.sel = suggest.sel.min(suggest.items.len().saturating_sub(1));
                }
            }
            Reply::Traces { generation, result } => {
                if generation != self.traces.generation {
                    return;
                }
                match result {
                    Ok(list) => self.traces.set_list(list),
                    Err(e) => {
                        self.traces.loading = false;
                        self.traces.error = Some(e);
                    }
                }
            }
            Reply::TraceTree {
                trace_id,
                generation,
                result,
            } => {
                if generation != self.traces.tree_generation {
                    return;
                }
                match result {
                    Ok(roots) => self.traces.set_tree(trace_id, roots),
                    Err(e) => {
                        self.traces.tree_loading = false;
                        self.traces.tree_error = Some(e);
                    }
                }
            }
            Reply::Observers { session_id, result } => {
                if let (true, Ok(count)) =
                    (self.current.as_deref() == Some(session_id.as_str()), result)
                {
                    self.observer_count = count;
                }
            }
            Reply::Settings {
                session_id,
                generation,
                result,
            } => {
                let latest = generation == self.settings_gen;
                if let (true, Ok(mode)) = (
                    latest && self.current.as_deref() == Some(session_id.as_str()),
                    result,
                ) {
                    self.permission_mode = Some(mode);
                }
            }
            Reply::Forked { navigation, result } => match result {
                Ok(id) => {
                    self.refresh_sessions_soon();
                    if navigation == self.navigation {
                        self.open_session(id);
                        self.notify("Conversation forked", Tone::Info);
                    } else {
                        self.notify(format!("Fork ready · :e {id}"), Tone::Info);
                    }
                }
                Err(e) => self.notify(e, Tone::Error),
            },
            Reply::Images {
                generation,
                images,
                problem,
            } => self.attach_images(generation, images, problem),
            Reply::Done(Ok(message)) => {
                if !message.is_empty() {
                    self.notify(message, Tone::Info);
                }
            }
            Reply::Done(Err(e)) => self.notify(e, Tone::Error),
            Reply::Agents(Err(e)) => self.notify(e, Tone::Error),
            Reply::Skills(Err(_)) => {}
        }
    }

    /// Rebuild display items after the transcript changed, or after the
    /// turn started or ended (a status event or a sessions list reply can
    /// flip it): a call left without a result reads differently then.
    /// Called before every draw.
    pub fn sync(&mut self) {
        // The card the coming frame draws, which a decision key refers to.
        self.approval_card = self.current_approvals().first().map(|a| approval_key(a));
        let turn_active = self.is_working();
        if self.items_version == self.transcript.version && self.items_turn_active == turn_active {
            return;
        }
        // Only a flip changes what the same entries draw; the line cache
        // keys on the transcript version, so it must hear about it.
        if self.items_turn_active != turn_active {
            self.view_version += 1;
        }
        self.items_version = self.transcript.version;
        self.items_turn_active = turn_active;
        self.items = build_items(self.transcript.entries(), turn_active);
        let previous = std::mem::take(&mut self.running_calls);
        let now = Instant::now();
        self.running_calls = self
            .items
            .iter()
            .flat_map(Item::calls)
            .filter(|c| c.result.is_none())
            .map(|c| (c.key.clone(), previous.get(&c.key).copied().unwrap_or(now)))
            .collect();
        self.waiting_for_reply =
            turn_active && self.running_calls.is_empty() && !self.transcript.has_reply_text();
        if let Some(sel) = self.sel_item {
            self.sel_item = (!self.items.is_empty()).then(|| sel.min(self.items.len() - 1));
        }
        self.refresh_ask();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approval(session_id: &str, function_call_id: &str) -> Approval {
        Approval {
            session_id: session_id.to_string(),
            function_call_id: function_call_id.to_string(),
            function_id: "shell::exec".to_string(),
            arguments: Value::Null,
            namespace: Some("default".to_string()),
            implicit_namespace: Some("default".to_string()),
            pending_at: Some(1),
            ..Approval::default()
        }
    }

    /// A call held for `folder`.
    fn folder_approval(folder: &str) -> Approval {
        Approval {
            kind: Some("filesystem_access".to_string()),
            access_request: Some(crate::model::AccessRequest {
                requested_root: folder.to_string(),
            }),
            pending_at: Some(2),
            ..approval("s", "c")
        }
    }

    /// Draws a frame and gives its text.
    fn frame(app: &mut App, width: u16, height: u16) -> String {
        let backend = ratatui::backend::TestBackend::new(width, height);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        app.sync();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        buffer.content.iter().map(|cell| cell.symbol()).collect()
    }

    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[tokio::test]
    async fn a_folder_is_allowed_only_from_a_card_that_shows_it() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.approvals = vec![folder_approval("/srv/customer-data")];
        // Too low for the card's lines.
        frame(&mut app, 100, 8);
        press(&mut app, KeyCode::Char('y'));
        assert!(app.deciding.is_empty());
        assert!(notice_text(&app).unwrap().starts_with("Not allowed yet"));

        let shown = frame(&mut app, 100, 40);
        assert!(shown.contains("opens the folder /srv/customer-data"));
        // No rule for the session, which would be for the function.
        assert!(!shown.contains("in this session"));
        press(&mut app, KeyCode::Char('a'));
        assert!(app.deciding.is_empty());
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(app.deciding.len(), 1);
    }

    #[tokio::test]
    async fn a_card_that_changed_is_shown_before_it_can_be_allowed() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.approvals = vec![approval("s", "c")];
        frame(&mut app, 100, 40);
        // The card changes before the next frame.
        app.record_approval_event(ApprovalEvent::Created(folder_approval("/srv/data")));
        assert_eq!(app.approvals.len(), 1);
        press(&mut app, KeyCode::Char('y'));
        assert!(app.deciding.is_empty());
        // An older record does not replace it.
        app.record_approval_event(ApprovalEvent::Created(approval("s", "c")));
        assert_eq!(app.approvals[0].folder(), Some("/srv/data"));
    }

    #[tokio::test]
    async fn the_list_allows_a_folder_only_while_it_shows_it() {
        let (mut app, _rx) = reopened_empty(Some(true));
        let mut held = folder_approval("/srv/data");
        held.arguments = json!((0..60).collect::<Vec<_>>());
        app.approvals = vec![held];
        app.popup = Some(Popup::Approvals {
            key: app.approvals.first().map(approval_key),
        });
        assert!(frame(&mut app, 100, 30).contains("opens the folder /srv/data"));
        press(&mut app, KeyCode::PageDown);
        assert!(!frame(&mut app, 100, 30).contains("opens the folder"));
        press(&mut app, KeyCode::Char('y'));
        assert!(app.deciding.is_empty());
        press(&mut app, KeyCode::PageUp);
        frame(&mut app, 100, 30);
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(app.deciding.len(), 1);
    }

    #[tokio::test]
    async fn access_this_client_cannot_show_can_only_be_denied() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.approvals = vec![folder_approval("")];
        frame(&mut app, 100, 40);
        press(&mut app, KeyCode::Char('y'));
        assert!(app.deciding.is_empty());
        assert!(
            notice_text(&app)
                .unwrap()
                .ends_with("decide in the console")
        );
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.deciding.len(), 1);
    }

    #[tokio::test]
    async fn an_allow_for_a_folder_says_which_one_and_for_how_long() {
        let call = |_: &'static str, _: Value| async { Ok(json!({ "resolved": true })) };
        let folder = folder_approval("/srv/data");
        let said = settle(call, Decision::Allow, &folder, Value::Null, Value::Null).await;
        assert_eq!(
            said.unwrap(),
            "Allowed shell::exec to open /srv/data for this call"
        );
    }

    #[test]
    fn a_folder_opens_for_one_call() {
        let folder = folder_approval("/srv/data");
        let (_, resolve) = decision_payloads(&folder, Decision::Allow);
        assert_eq!(resolve["access_duration"], "once");
        let (_, resolve) = decision_payloads(&folder, Decision::Deny);
        assert!(resolve.get("access_duration").is_none());
    }

    #[test]
    fn a_decision_names_the_namespace_of_a_call_held_for_another() {
        let mut held = approval("s", "c");
        let (always, resolve) = decision_payloads(&held, Decision::AllowForSession);
        assert_eq!(
            resolve,
            json!({ "session_id": "s", "function_call_id": "c", "decision": "allow", "pending_at": 1 })
        );
        assert_eq!(
            always,
            Some(json!({ "session_id": "s", "function_id": "shell::exec" }))
        );

        held.namespace = Some("laptop".to_string());
        let (always, resolve) = decision_payloads(&held, Decision::AllowForSession);
        assert_eq!(resolve["namespace"], "laptop");
        assert_eq!(always.unwrap()["namespace"], "laptop");
        let (always, resolve) = decision_payloads(&held, Decision::Deny);
        assert_eq!((always, &resolve["decision"]), (None, &json!("deny")));
    }

    #[test]
    fn a_call_held_again_is_another_card_and_the_decision_on_the_first_leaves_it() {
        let first = approval("s", "c1");
        let mut second = approval("s", "c1");
        second.pending_at = Some(2);
        // It arrives while the answer to the first is still in flight.
        let deciding = HashSet::from([approval_key(&first)]);
        assert!(in_flight(&deciding, &first) && !in_flight(&deciding, &second));
        let mut list = vec![first.clone()];
        ApprovalEvent::Created(second.clone()).apply(&mut list);
        ApprovalEvent::Decided(approval_key(&first)).apply(&mut list);
        let keys: Vec<ApprovalKey> = list.iter().map(approval_key).collect();
        assert_eq!(keys, [approval_key(&second)]);
        // A key pressed on the card that was drawn decides nothing of the new one.
        assert!(!card_allows(
            &mut Some(approval_key(&first)),
            &approval_key(&second)
        ));
        ApprovalEvent::Resolved {
            session_id: "s".to_string(),
            function_call_id: "c1".to_string(),
            pending_at: Some(2),
            resolved_at: Some(3),
        }
        .apply(&mut list);
        assert!(list.is_empty(), "the gate settled the call");
    }

    /// Allow `shell::exec` for the session on a gate that answers `resolve`,
    /// then `rule`: what the person reads, and the functions called.
    async fn allow_for_session(
        resolve: Result<Value, &str>,
        rule: Result<Value, &str>,
    ) -> (Result<String, Undone>, Vec<&'static str>) {
        let called = std::cell::RefCell::new(vec![]);
        let call = |function_id: &'static str, _: Value| {
            called.borrow_mut().push(function_id);
            let answer = if function_id == "approval::resolve" {
                resolve.clone()
            } else {
                rule.clone()
            };
            async move { answer.map_err(|e| anyhow::anyhow!("{e}")) }
        };
        let session = Decision::AllowForSession;
        let said = settle(call, session, &approval("s", "c"), Value::Null, Value::Null).await;
        (said, called.into_inner())
    }

    #[tokio::test]
    async fn only_a_decision_that_counted_becomes_a_rule() {
        let (resolve, rule) = ("approval::resolve", "approval::approve-always");
        let ok = || Ok(json!({}));

        let (said, called) = allow_for_session(Ok(json!({ "resolved": true })), ok()).await;
        assert_eq!(said.unwrap(), "Allowed shell::exec for this session");
        assert_eq!(called, [resolve, rule]);

        let (said, called) = allow_for_session(Ok(json!({ "resolved": false })), ok()).await;
        assert!(said.unwrap_err().said.starts_with("Nothing was decided"));
        assert_eq!(called, [resolve]);

        let (said, called) = allow_for_session(Err("gate down"), ok()).await;
        assert!(said.unwrap_err().unanswered);
        assert_eq!(called, [resolve]);

        let (said, _) = allow_for_session(ok(), Err("state down")).await;
        assert_eq!(
            said.unwrap_err().said,
            "Allowed shell::exec once: the rule for this session was not saved"
        );
    }

    #[test]
    fn the_permission_mode_is_read_where_the_gate_keeps_it() {
        // `approval::get-settings`; `approval::set-mode` answers no `source`.
        let answer = json!({
            "settings": { "mode": "full", "always_allow": [], "approved_always": [], "mode_set_at": 1 },
            "source": "stored",
        });
        assert_eq!(answered_mode(&answer).as_deref(), Some("full"));
        assert_eq!(answered_mode(&json!({ "mode": "full" })), None);
        assert_eq!(answered_mode(&Value::Null), None);
    }

    #[test]
    fn a_new_session_records_the_folder_it_was_started_in() {
        let init = session_init("/home/me/project");
        assert_eq!(
            init,
            json!({ "metadata": { "surface": "tui", "fs_scope": { "root": "/home/me/project" } } })
        );
    }

    #[test]
    fn a_late_creation_event_skips_only_a_decision_in_flight() {
        let deciding = HashSet::from([approval_key(&approval("s", "c1"))]);
        let skipped = (
            in_flight(&deciding, &approval("s", "c1")),
            in_flight(&deciding, &approval("s", "c2")),
        );
        assert_eq!(skipped, (true, false));
    }

    #[test]
    fn a_decision_in_flight_stays_hidden_from_reads_started_after_it() {
        let deciding = HashSet::from([approval_key(&approval("s", "c1"))]);
        // The read started after the decision, so its log is empty, and the
        // engine had not settled c1 yet: the snapshot still lists it.
        let shown = settle_snapshot(
            vec![approval("s", "c1"), approval("s", "c2")],
            &[],
            &deciding,
        );
        let ids: Vec<&str> = shown.iter().map(|a| a.function_call_id.as_str()).collect();
        assert_eq!(ids, ["c2"]);
    }

    #[test]
    fn a_failed_decision_lets_its_card_come_back() {
        // The decision failed, so nothing is in flight: the reload shows it.
        let shown = settle_snapshot(vec![approval("s", "c1")], &[], &HashSet::new());
        assert_eq!(shown.len(), 1);
    }

    #[test]
    fn a_local_decision_is_replayed_over_a_pending_list_read() {
        // A read of the pending list started while A was still pending.
        let mut live = vec![approval("s", "c1")];
        let mut log = Some(Vec::new());
        let mut snapshot = live.clone();
        // The person decides A before the read answers.
        record_event(
            &mut live,
            log.as_mut(),
            ApprovalEvent::Decided(approval_key(&approval("s", "c1"))),
        );
        // The reply replays the log over its snapshot: A stays gone.
        for event in log.iter().flatten() {
            event.apply(&mut snapshot);
        }
        assert!(live.is_empty() && snapshot.is_empty());
    }

    #[test]
    fn a_send_with_no_conversation_open_drops_the_retry_key() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        field.restore_failed(&mut composer, "x", "hi", "msg-1");
        // Sent while no conversation is open: the key is dropped, not kept.
        let none_open = draft_key(&mut field, None, "hi");
        // The same text sent to x later is a new message.
        let later = draft_key(&mut field, Some("x"), "hi");
        assert_eq!((none_open, later), (None, None));
    }

    #[test]
    fn decision_keys_after_the_card_changed_resolve_nothing() {
        let drawn = approval_key(&approval("s", "a"));
        let replacement = approval_key(&approval("s", "b"));
        let mut card = Some(drawn);
        // Two keys of one batch, both after `a` gave way to `b`.
        let first = card_allows(&mut card, &replacement);
        let second = card_allows(&mut card, &replacement);
        assert_eq!((first, second, card), (false, false, None));
    }

    #[test]
    fn removing_the_held_message_being_edited_ends_the_edit_and_frees_its_queue() {
        let mut outbox = Outbox::default();
        let mut field = Field::default();
        let mut composer = Composer::default();
        composer.set("my draft");
        outbox.hold("s", "one".to_string(), None);
        outbox.hold("s", "two".to_string(), None);
        let first = outbox.held("s")[0].id.clone();
        outbox.begin_edit(&first);
        field.begin_edit(&mut composer, first.clone(), Some("s".to_string()), "one");
        let session = remove_held(&mut outbox, &mut field, &mut composer, &first);
        let next = outbox.next("s", false).map(|h| h.text);
        assert_eq!(
            (
                session.as_deref(),
                composer.text(),
                field.editing(),
                next.as_deref()
            ),
            (Some("s"), "my draft".to_string(), None, Some("two"))
        );
    }

    #[test]
    fn a_generated_answer_gets_its_own_id_and_the_draft_keeps_msg_1() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        // "Stack: Rust" failed to send and came back as the draft.
        field.restore_failed(&mut composer, "s", "Stack: Rust", "msg-1");
        // The question "Stack" is answered "Rust": the outgoing path
        // builds the message, and as record_answer passes no key, the
        // message id is minted.
        let mut ask = AskState::new(
            "c1".to_string(),
            vec![AskQuestion {
                header: "Stack".to_string(),
                question: "Which stack?".to_string(),
                multi_select: false,
                options: Vec::new(),
            }],
        );
        ask.answers.push("Rust".to_string());
        let message = answers_message(&ask);
        let generated = outgoing_message_id(None);
        // The restored draft, submitted unchanged, still goes out as msg-1.
        let draft = outgoing_message_id(draft_key(&mut field, Some("s"), &composer.text()));
        assert_eq!(
            (
                message.as_str(),
                generated != "msg-1" && generated.starts_with("msg-"),
                draft.as_str()
            ),
            ("Stack: Rust", true, "msg-1")
        );
    }

    #[test]
    fn starting_a_free_text_answer_enters_insert_mode() {
        let mut field = Field::default();
        let mut composer = Composer::default();
        // From NORMAL, `x` on the option list starts an answer with "x".
        let mode = start_answer(&mut field, &mut composer, "x");
        assert_eq!(
            (mode, field.answering(), composer.text()),
            (Mode::Insert, true, "x".to_string())
        );
    }

    #[test]
    fn a_rejected_edit_of_a_removed_message_is_not_reopened() {
        // The edit of e1 was saved, then e1 was removed; the edit fails.
        let removed = HashSet::from([("s".to_string(), "e1".to_string())]);
        assert_eq!(
            (
                rejected_edit(&removed, "s", "e1", true),
                rejected_edit(&removed, "s", "e2", true),
                rejected_edit(&removed, "other", "e1", true),
                rejected_edit(&removed, "s", "e2", false),
            ),
            (
                RejectedEdit::Removed,
                RejectedEdit::Reopen,
                RejectedEdit::Reopen,
                RejectedEdit::ToHistory
            )
        );
    }

    #[test]
    fn an_unqueued_row_leaves_the_cache_before_the_draft_comes_back() {
        let row = |id: &str, text: &str| QueuedMessage {
            entry_id: id.to_string(),
            message: Value::String(text.to_string()),
            channel: None,
        };
        let mut queued = vec![row("e1", "one"), row("e2", "two")];
        let mut field = Field::default();
        let mut composer = Composer::default();
        composer.set("");
        field.begin_edit(
            &mut composer,
            "e2".to_string(),
            Some("s".to_string()),
            "two",
        );
        let dropped = forget_unqueued(&mut queued, &mut field, &mut composer, "e2");
        // What Up on the empty draft would open next: never the removed row.
        let next = queued
            .iter()
            .rev()
            .find(|q| q.is_direct())
            .map(|q| q.entry_id.clone());
        assert_eq!(
            (dropped, composer.text(), next.as_deref()),
            (true, String::new(), Some("e1"))
        );
    }

    #[test]
    fn ask_retries_back_off_up_to_thirty_seconds() {
        let delays: Vec<u64> = (0..6).map(|n| ask_retry_delay(n).as_secs()).collect();
        assert_eq!(delays, vec![2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn events_logged_during_a_read_are_replayed_over_its_snapshot() {
        // The snapshot was taken before `a` was resolved and `b` created.
        let mut snapshot = vec![approval("s", "a")];
        let log = [
            ApprovalEvent::Created(approval("s", "b")),
            ApprovalEvent::Resolved {
                session_id: "s".to_string(),
                function_call_id: "a".to_string(),
                pending_at: Some(1),
                resolved_at: Some(2),
            },
            ApprovalEvent::Created(approval("s", "b")),
        ];
        for event in &log {
            event.apply(&mut snapshot);
        }
        let keys: Vec<ApprovalKey> = snapshot.iter().map(approval_key).collect();
        assert_eq!(keys, vec![approval_key(&approval("s", "b"))]);
    }

    /// The tree read of conversation "r": its first id is the root, the
    /// others its sub-agents.
    fn tree_of_r(ids: &[&str]) -> Reply {
        let nodes = ids
            .iter()
            .enumerate()
            .map(|(at, id)| TreeNode {
                session_id: (*id).to_string(),
                depth: usize::from(at > 0),
            })
            .collect();
        Reply::Tree {
            root: "r".to_string(),
            result: Ok(nodes),
        }
    }

    /// The rows of the open picker and the id of its selected row.
    fn picker_rows(app: &App) -> (usize, Option<String>) {
        match &app.popup {
            Some(Popup::Picker(p)) => (p.items.len(), p.chosen().map(|row| row.value.clone())),
            _ => (0, None),
        }
    }

    #[tokio::test]
    async fn going_back_up_the_tree_keeps_the_child_selected_while_the_tree_is_read() {
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let config = Config {
            cwd: "/work".into(),
            session: None,
            model: None,
            agent: "default".into(),
            vim: true,
        };
        let engine = Engine::offline(tx.clone());
        let writer = drafts::Writer::spawn(engine.clone());
        let mut app = App::new(engine, tx, &config, &writer);
        app.enter_session("r".to_string());
        app.on_reply(tree_of_r(&["r", "d", "e"]));
        app.open_tree();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        for code in [KeyCode::Down, KeyCode::Enter, KeyCode::Left] {
            app.on_key(key(code));
        }
        // Back in "r", whose tree is being read again.
        let while_reading = picker_rows(&app);
        app.on_reply(tree_of_r(&["r", "e", "d"]));
        assert_eq!(
            (while_reading, picker_rows(&app)),
            ((3, Some("d".to_string())), (3, Some("d".to_string())))
        );
    }

    /// An app on conversation "s", opened from an earlier run with nothing
    /// in it, once approval-gate discovery answered `gate` (`None`: not yet).
    fn reopened_empty(gate: Option<bool>) -> (App, tokio::sync::mpsc::UnboundedReceiver<AppEvent>) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let config = Config {
            cwd: "/work".into(),
            session: None,
            model: None,
            agent: "default".into(),
            vim: true,
        };
        let engine = Engine::offline(tx.clone());
        let writer = drafts::Writer::spawn(engine.clone());
        let mut app = App::new(engine, tx, &config, &writer);
        if let Some(present) = gate {
            let generation = app.gate.request();
            app.gate.answer(generation, Ok(present));
        }
        app.enter_session("s".to_string());
        (app, rx)
    }

    fn notice_text(app: &App) -> Option<&str> {
        app.notice.as_ref().map(|notice| notice.text.as_str())
    }

    #[tokio::test]
    async fn a_reopened_empty_conversation_holds_its_first_message_until_a_mode_is_chosen() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.send_text("hello".into(), None);
        let held = app.outbox.held("s").len();
        let notice = notice_text(&app).map(str::to_owned);
        // Shift-Tab writes the choice; once confirmed the message goes out.
        app.set_permission("manual");
        app.on_reply(Reply::ModeSet {
            session_id: "s".into(),
            write: ModeWrite {
                seq: 1,
                result: Ok("manual".into()),
            },
        });
        assert_eq!(
            (
                held,
                notice.as_deref(),
                app.outbox.held("s").len(),
                app.submissions.in_flight()
            ),
            (1, Some(PICK_NOTICE), 0, true)
        );
    }

    #[tokio::test]
    async fn an_approval_card_is_not_covered_by_the_suggestion_list() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.on_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE));
        assert!(app.suggest.is_some());
        // A call is held while the list is open.
        app.approvals = vec![Approval {
            arguments: json!({ "command": "rm -rf /srv/customer-data" }),
            ..approval("s", "c")
        }];
        let backend = ratatui::backend::TestBackend::new(100, 40);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        app.sync();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let shown: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(shown.contains("rm -rf /srv/customer-data"), "{shown}");
    }

    #[tokio::test]
    async fn a_reopened_empty_conversation_does_not_hold_without_approval_gate() {
        let (mut app, _rx) = reopened_empty(Some(false));
        app.send_text("hello".into(), None);
        assert_eq!(
            (app.outbox.held("s").len(), app.submissions.in_flight()),
            (0, true)
        );
    }

    #[tokio::test]
    async fn a_reopened_empty_conversation_holds_until_discovery_answers() {
        let (mut app, _rx) = reopened_empty(None);
        app.send_text("hello".into(), None);
        let held = app.outbox.held("s").len();
        // Discovery finds no gate: the held message goes out.
        let generation = app.gate.request();
        app.gate.answer(generation, Ok(false));
        app.gate_answered();
        assert_eq!(
            (
                held,
                app.outbox.held("s").len(),
                app.submissions.in_flight()
            ),
            (1, 0, true)
        );
    }

    /// The events come in any order: the end of a hold can be heard after the
    /// call was held again, for something else.
    #[tokio::test]
    async fn the_end_of_a_hold_leaves_the_next_one_of_the_call_on_the_list() {
        let (mut app, _rx) = reopened_empty(Some(true));
        let held = |app: &mut App, at: i64| {
            let event = json!({ "session_id": "s", "function_call_id": "c1",
                "function_id": "shell::exec", "pending_at": at });
            app.on_engine(Topic::ApprovalCreated, &event);
        };
        let left = |app: &mut App, mut event: Value| {
            event["session_id"] = json!("s");
            event["function_call_id"] = json!("c1");
            app.on_engine(Topic::ApprovalResolved, &event);
            app.current_approvals().len()
        };
        held(&mut app, 1_700);
        held(&mut app, 1_800);
        // The first hold's: named by the gate, and by an older one, which
        // gives the time of the end alone.
        let named = json!({ "pending_at": 1_700, "resolved_at": 1_790 });
        assert_eq!(left(&mut app, named), 1);
        assert_eq!(left(&mut app, json!({ "resolved_at": 1_790 })), 1);
        // Its own takes it off, whichever gate tells it.
        let own = json!({ "pending_at": 1_800, "resolved_at": 1_850 });
        assert_eq!(left(&mut app, own), 0);
        held(&mut app, 1_900);
        assert_eq!(left(&mut app, json!({ "resolved_at": 1_950 })), 0);
    }

    /// What the gate, or the engine for it, says of a call that failed.
    fn engine_error(code: &str, message: &str) -> anyhow::Error {
        anyhow::Error::from(iii_sdk::Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        })
        .context("approval::resolve failed")
    }

    /// An answer the gate did not take is not said to be one, no rule is saved
    /// for it, and the person reads what happened in plain words.
    #[tokio::test]
    async fn an_answer_the_gate_did_not_take_says_what_happened_and_never_the_error() {
        let late = "handler error: approval/harness_unavailable: harness::function::resolve failed: invocation timed out";
        let down = || engine_error("function_not_found", "no such function");
        let maybe = "may or may not have counted";
        for (failing, error, said) in [
            ("approval::resolve", down(), "Nothing was decided on"),
            ("approval::resolve", iii_sdk::Error::Timeout.into(), maybe),
            (
                "approval::resolve",
                engine_error("invocation_failed", late),
                maybe,
            ),
            ("approval::approve-always", down(), "was not saved"),
            (
                "approval::approve-always",
                iii_sdk::Error::Timeout.into(),
                "may not have been saved",
            ),
        ] {
            let error = std::cell::RefCell::new(Some(error));
            let rules = std::cell::Cell::new(0);
            let gate = |id: &'static str, _| {
                rules.set(rules.get() + usize::from(id == "approval::approve-always"));
                let error = (id == failing).then(|| error.take()).flatten();
                async move { error.map_or(Ok(json!({ "resolved": true })), Err) }
            };
            let decision = Decision::AllowForSession;
            let undone = settle(
                gate,
                decision,
                &approval("s", "c"),
                Value::Null,
                Value::Null,
            )
            .await
            .unwrap_err();
            let answered = failing != "approval::resolve";
            assert_eq!(
                (undone.unanswered, rules.get()),
                (!answered, usize::from(answered))
            );
            assert!(undone.said.contains(said), "{}", undone.said);
            for raw in ["error", "approval", "function_not_found", "invocation"] {
                assert!(!undone.said.contains(raw), "{}", undone.said);
            }
        }
    }

    /// The card of an answer nobody took comes back without asking the gate for
    /// the list, which it would not give either.
    #[tokio::test]
    async fn the_card_of_an_answer_the_gate_did_not_take_comes_back() {
        let event = |at: i64| {
            json!({ "session_id": "s", "function_call_id": "c1",
                "function_id": "shell::exec", "pending_at": at })
        };
        let read: Approval = serde_json::from_value(event(1_700)).unwrap();
        let unanswered = || Reply::Decided {
            approval: Box::new(read.clone()),
            result: Err(Undone {
                said: "Nothing was decided".into(),
                unanswered: true,
            }),
        };
        let since = |app: &App| -> Vec<_> {
            app.approvals
                .iter()
                .map(|a| a.pending_at.unwrap())
                .collect()
        };
        for (meanwhile, left) in [
            (None, vec![1_700]),
            // Its end was heard: the answer had counted after all.
            (
                Some((Topic::ApprovalResolved, json!({ "pending_at": 1_700 }))),
                vec![],
            ),
            // The end of an earlier hold is not its own.
            (
                Some((Topic::ApprovalResolved, json!({ "pending_at": 1_600 }))),
                vec![1_700],
            ),
            // Held again for something else: the newer one asks.
            (Some((Topic::ApprovalCreated, event(1_800))), vec![1_800]),
        ] {
            let (mut app, _rx) = reopened_empty(Some(true));
            app.on_engine(Topic::ApprovalCreated, &event(1_700));
            app.decide(read.clone(), Decision::Allow);
            assert!(app.approvals.is_empty());
            if let Some((topic, mut heard)) = meanwhile {
                heard["session_id"] = json!("s");
                heard["function_call_id"] = json!("c1");
                app.on_engine(topic, &heard);
            }
            app.on_reply(unanswered());
            assert_eq!(since(&app), left);
            assert_eq!(notice_text(&app), Some("Nothing was decided"));
        }
    }

    /// An answer that decided nothing allows the function for later calls no
    /// more than it allowed this one.
    #[tokio::test]
    async fn allow_for_the_session_on_a_hold_that_is_over_saves_no_rule() {
        // The gate holds the call since 1800: the card since 1700 is an old one.
        for (read, said, called) in [
            (1_700, "Nothing was decided", vec!["approval::resolve"]),
            (
                1_800,
                "Allowed shell::exec for this session",
                vec!["approval::resolve", "approval::approve-always"],
            ),
        ] {
            let calls = std::cell::RefCell::new(Vec::new());
            let gate = |id: &'static str, payload: Value| {
                calls.borrow_mut().push(id);
                async move { Ok(json!({ "resolved": payload["pending_at"] == 1_800 })) }
            };
            let resolve = json!({ "pending_at": read });
            let decision = Decision::AllowForSession;
            let result = settle(gate, decision, &approval("s", "c"), resolve, Value::Null).await;
            assert_eq!(result.is_ok(), read == 1_800);
            let text = result.unwrap_or_else(|undone| undone.said);
            assert!(text.starts_with(said), "{text}");
            assert_eq!(calls.into_inner(), called);
        }
    }

    /// Another answer came first: the person reads which, and allows nothing.
    #[tokio::test]
    async fn an_answer_that_came_second_is_told_the_one_that_stands() {
        for (standing, said) in [
            ("approved", "shell::exec was already approved"),
            ("ran", "shell::exec was already approved, and it ran"),
            ("denied", "shell::exec was already denied"),
        ] {
            let gate = |id: &'static str, _| async move {
                assert_eq!(id, "approval::resolve");
                Ok(json!({ "resolved": false, "standing": standing }))
            };
            let decision = Decision::AllowForSession;
            let undone = settle(
                gate,
                decision,
                &approval("s", "c"),
                Value::Null,
                Value::Null,
            )
            .await
            .expect_err("nothing was decided");
            assert_eq!((undone.said.as_str(), undone.unanswered), (said, false));
        }
    }

    #[tokio::test]
    async fn a_new_conversation_does_not_wait_for_a_choice() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.new_chat();
        app.send_text("hello".into(), None);
        let id = app.current.clone().unwrap_or_default();
        assert_eq!(
            (app.outbox.held(&id).len(), app.submissions.in_flight()),
            (0, true)
        );
    }

    #[tokio::test]
    async fn perm_off_releases_a_reopened_conversations_first_message() {
        let (mut app, _rx) = reopened_empty(Some(true));
        app.send_text("hello".into(), None);
        let held = app.outbox.held("s").len();
        app.clear_permission_choice();
        assert_eq!(
            (
                held,
                app.outbox.held("s").len(),
                app.submissions.in_flight()
            ),
            (1, 0, true)
        );
    }

    #[tokio::test]
    async fn a_conversation_known_to_have_messages_does_not_wait_for_a_choice() {
        let (mut app, _rx) = reopened_empty(Some(true));
        let known = SessionMeta {
            session_id: "t".into(),
            message_count: Some(3),
            ..SessionMeta::default()
        };
        let epoch = app.sessions.epoch();
        app.sessions.list_reply(vec![known], epoch);
        app.enter_session("t".to_string());
        assert_eq!(
            (
                app.mode_writes.awaits_pick("s"),
                app.mode_writes.awaits_pick("t")
            ),
            (true, false)
        );
    }
}

//! Sidechats (chat-projects phase 2, D14–D16): a side conversation forked
//! from a point of a conversation. It runs on the conversation's model,
//! effort and account (D2), so its first request reads the conversation's
//! prompt cache, and it writes nothing into the conversation.
//!
//! - `harness::side-chat::open` forks the conversation (`session::fork`),
//!   tags the fork, copies the conversation's turn record onto it as a
//!   finished turn — the record its first send continues from, so the
//!   system prompt, tools, skills and working folder are the conversation's —
//!   and writes the lock, `harness_side_chat/<sid>`.
//! - `harness::send` on a side chat enforces the lock ([`prepare_send`]),
//!   builds one for a side chat the ADE forked before this phase, and names
//!   the side chat after its first message.
//! - `close`, `keep` and `summarize`; a summary reply's entry id joins
//!   `side_chat_summaries` when its turn completes ([`record_summary_reply`]).
//! - Its agent is told that it is in a side chat, and when it no longer is:
//!   [`place`].
//! - A side chat may be spoken: [`voice`]. Its summary may name, for each
//!   conclusion, the message it was said in: [`summary`].
//! - The side chat of a conversation another harness runs is no fork when that
//!   harness says what its conversations may do (`capabilities.side_chats`):
//!   it is an iii session that consults it ([`consult`]). A harness that only
//!   takes a copy of a chat (`capabilities.fork`) runs the side chat itself:
//!   its worker gives the copy what it keeps for the conversation, and the
//!   agent reads the messages up to the fork as text. The lock holds the
//!   model, effort, folder and account of the conversation's last turn there.
//! - `harness::delete-session-tree` deletes a conversation's side chats with
//!   it, and `harness::context-items` lists them ([`side_chats_of`]).

pub mod consult;
pub mod place;
pub mod summary;
pub mod voice;

use std::collections::BTreeMap;
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::accounts::AccountSource;
use crate::clients::session::{
    LoadedEntry, MetaPatch, SessionClient, SessionSummary, StoredSession,
};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::delete_session_tree;
use crate::functions::ext_turn::{self, ExtTurnRecord};
use crate::functions::harnesses::{FORK_SUFFIX, ForeignTarget, III, Route, resolve_route};
use crate::functions::send::{MessageInput, SendOptions, SendRequest, ensure_writable};
use crate::locks::LockGuard;
use crate::types::message::AgentMessage;
use crate::types::model::ThinkingLevel;
use crate::types::turn::{
    FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, FunctionPolicy, TurnOptions, TurnRecord, TurnStatus,
};

pub const OPEN_ID: &str = "harness::side-chat::open";
pub const OPEN_DESC: &str = "Internal control-plane: open a side chat of a conversation, forked at one of its entries \
     (default: its last user or assistant message). The side chat runs on the conversation's \
     model, effort and account, and writes nothing into it. Refused for a side chat \
     (`nested_side_chat`) and for a conversation with no turn yet (`nothing_to_fork`). A \
     conversation another harness runs, when that harness declares `side_chats`, gets a side chat \
     that consults it instead: an iii session with nothing copied, which looks things up in it \
     with a model of its own (`harness::side-chat::consult`) and may do what the conversation \
     may; when it declares only `fork`, the side chat is a fork that runs in that harness; any \
     other harness answers `side_chat_unsupported`.";

pub const CLOSE_ID: &str = "harness::side-chat::close";
pub const CLOSE_DESC: &str = "Internal control-plane: close a side chat. One in which nothing was sent is deleted \
     (`deleted: true`); one with messages or an unsent draft is kept (`deleted: false`).";

pub const KEEP_ID: &str = "harness::side-chat::keep";
pub const KEEP_DESC: &str = "Internal control-plane: make a side chat an ordinary conversation, in its conversation's \
     project: its link to the conversation and its lock go.";

pub const SUMMARIZE_ID: &str = "harness::side-chat::summarize";
pub const SUMMARIZE_DESC: &str = "Internal control-plane: ask a side chat for a summary for its conversation (a turn with a \
     fixed prompt). When the reply completes, its entry id is appended to the side chat's \
     `side_chat_summaries`. With `items` it waits for the reply, up to a minute, and returns \
     each conclusion with the message of the side chat it was said in.";

/// Harness state scope of the full lock, keyed by the side chat's id.
pub const LOCK_SCOPE: &str = "harness_side_chat";
/// A side chat's title until its first message names it.
pub const TITLE: &str = "Side chat";
/// A derived title's length, as the clients cut theirs.
pub const TITLE_MAX_CHARS: usize = 60;
/// What `summarize` sends (spec §2.2, exactly).
pub const SUMMARY_PROMPT: &str = "Summarize what we concluded in this side conversation for the main \
     conversation, in at most five short lines. Plain text, no preamble.";
/// Summary replies kept in `side_chat_summaries`, newest last.
pub const SUMMARIES_KEPT: usize = 20;

/// Session metadata: the conversation a side chat belongs to.
pub const SIDE_CHAT_OF: &str = "side_chat_of";
/// Session metadata: the side chat's own copy of the entry it was forked at
/// (its last copied message), as the ADE writes it.
pub const SIDE_CHAT_FROM: &str = "side_chat_from";
/// Session metadata: the passages of the conversation the side chat asked
/// about, `[{message_id, text, agent?}]`, newest last.
pub const SIDE_CHAT_QUOTES: &str = "side_chat_quotes";
/// Session metadata: the lock for display, `{model, provider?,
/// thinking_level?, account?}`; the full lock is in [`LOCK_SCOPE`].
pub const SIDE_CHAT_LOCK: &str = "side_chat_lock";
/// Session metadata: entry ids of summary replies, newest last.
pub const SIDE_CHAT_SUMMARIES: &str = "side_chat_summaries";
/// Session metadata: where the side chat was forked, `{entry_id,
/// message_count}` — the conversation's entry (for the mark under it in the
/// conversation) and how many messages the fork copied (so a pane counts
/// only the side chat's own).
pub const SIDE_CHAT_FORK_POINT: &str = "side_chat_fork_point";
/// Session metadata of a chat that its opener says only reads (sentinel's
/// investigations): the chat's own id. A fork copies it, and says so of itself
/// from its first turn on. Clients show it beside the composer.
pub(crate) const HELD_TO_READS: &str = "held_to_reads";
/// Turn metadata (`options.metadata`) of a `summarize` turn.
pub const SUMMARY_TURN_KEY: &str = "side_chat_summary";

/// Keys the harness writes on a spawned session. A fork copies them and a
/// side chat must not keep them: deleting it would then notify the parent,
/// and its approvals would route to the parent (the ADE's `SPAWN_LINK_KEYS`).
pub(crate) const SPAWN_LINK_KEYS: [&str; 7] = [
    "parent_session_id",
    "parent_turn_id",
    "function_call_id",
    "parent_function_call_id",
    "depth",
    "spawned_by",
    "root_session_id",
];

/// Keys that name or describe the conversation itself. A side chat has its
/// own title and description, so it does not inherit who wrote them.
pub(crate) const OWN_NAME_KEYS: [&str; 7] = [
    "title_manual",
    "title_by",
    "description_by",
    "description_at_ms",
    "description_manual",
    "description_history",
    crate::titles::HARNESS_DESCRIPTION_AT_MS,
];

const LOCKED_MESSAGE: &str =
    "A side chat keeps its conversation's model and effort, to reuse its cache.";

// ── wire shapes ──

/// A passage of the conversation the side chat asks about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SideChatQuote {
    /// The conversation's message the passage came from (its entry id).
    pub message_id: String,
    pub text: String,
    /// Who wrote the message, for the quote card's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SideChatOpenRequest {
    /// The conversation to open a side chat of.
    pub session_id: String,
    /// The conversation's entry to fork at. Default: its last user or
    /// assistant message (a reply still streaming is skipped).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// A passage the side chat asks about, recorded in `side_chat_quotes`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<SideChatQuote>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SideChatOpenResponse {
    /// The side chat's session id.
    pub session_id: String,
    /// The side chat's session record after it was tagged (as `session::get`
    /// answers it in `meta`).
    pub meta: Value,
}

/// `close`, `keep` and `summarize` name the side chat.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SideChatRequest {
    /// The side chat's session id.
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SideChatCloseResponse {
    /// True when the side chat was empty and its deletion was accepted.
    pub deleted: bool,
    /// The `harness::delete-session-tree` operation that deletes it, when
    /// `deleted` (read it with `harness::delete-session-tree-status`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SideChatKeepResponse {
    /// The conversation's session record after the write.
    pub meta: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SideChatSummarizeRequest {
    /// The side chat.
    pub session_id: String,
    /// Wait for the reply and return it line by line, each conclusion with
    /// the message it was said in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub items: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SideChatSummarizeResponse {
    /// The summary turn. Absent only with `items`, when the person sent
    /// nothing in the side chat: no model is asked, and `items` is `[]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// With `items`: the reply in the side chat. Absent when it took longer
    /// than a minute; `side_chat_summary_items` in the side chat's metadata
    /// has the rest once it completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<String>,
    /// With `items`: the text for the conversation, a line a conclusion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// With `items`: the conclusions, `[]` when nothing was concluded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Vec<summary::SideChatSummaryItem>>,
}

/// The full lock (`harness_side_chat/<sid>`): the conversation's turn options
/// a side chat runs on, which `harness::send` enforces.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SideChatLock {
    pub session_id: String,
    pub parent_session_id: String,
    /// The conversation's entry the side chat was forked at; absent for a
    /// side chat forked before phase 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_entry_id: Option<String>,
    /// Empty for a conversation in another harness that names no model: its
    /// agent's own default, there and here.
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    /// Provider-native options, the account among them (phase 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>,
    /// The Claude Code account the side chat runs on and why, as the
    /// conversation resolved it (phase 4, D139): the side chat skips
    /// resolution. Absent on a lock made before phase 4 until its next turn
    /// stores the conversation's, and for a conversation on another provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::accounts::TurnAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub functions: Option<FunctionPolicy>,
    /// The skills filter (`None`: every skill).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skills: Option<Vec<String>>,
    /// `{root}`, the working folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_scope: Option<Value>,
    pub created_at_ms: i64,
    /// `open`, or `lazy` for a side chat forked before phase 2, locked at
    /// its next send to the conversation's options then.
    pub source: String,
}

impl SideChatLock {
    fn from_options(
        session_id: &str,
        parent_session_id: &str,
        parent_entry_id: Option<String>,
        options: &TurnOptions,
        source: &str,
    ) -> Self {
        Self {
            session_id: session_id.to_string(),
            parent_session_id: parent_session_id.to_string(),
            parent_entry_id,
            model: options.model.clone(),
            provider: options.provider.clone(),
            thinking_level: options.thinking_level,
            provider_options: normalized_provider_options(options.provider_options.as_ref()),
            account: None,
            functions: options.functions.clone(),
            skills: normalized_skills(
                options
                    .skill_context
                    .as_ref()
                    .and_then(|context| context.filter.as_ref()),
            ),
            fs_scope: options
                .filesystem_root()
                .map(|root| json!({ FS_SCOPE_ROOT_KEY: root })),
            created_at_ms: AgentMessage::now_ms(),
            source: source.to_string(),
        }
    }

    /// The lock of a side chat in another harness: what the conversation's
    /// last turn there ran on. What that turn's message didn't name, or with no
    /// turn yet (a chat continued from elsewhere), is what the session names.
    fn from_foreign(
        session_id: &str,
        parent: &SessionSummary,
        parent_entry_id: Option<String>,
        last: Option<&ExtTurnRecord>,
    ) -> Self {
        let named = parent
            .meta_str("model")
            .map(|key| match key.split_once("::") {
                Some((provider, model)) => (Some(provider.to_string()), model.to_string()),
                None => (None, key.to_string()),
            });
        let ran_on = last.and_then(|last| Some((last.provider.clone(), last.model.clone()?)));
        // The session's effort is its own model's: another may not have it.
        let same = ran_on.as_ref().is_none_or(|(_, ran)| {
            let named = named.as_ref();
            named.is_some_and(|(_, named)| named == ran)
        });
        let named_level = parent.meta_str("thinking_level").filter(|_| same);
        let thinking_level = last
            .and_then(|last| last.thinking_level)
            .or_else(|| serde_json::from_value(json!(named_level?)).ok());
        let (provider, model) = ran_on.or(named).unwrap_or_default();
        let root = last.and_then(|last| last.cwd.clone()).or_else(|| {
            let scope = parent.metadata.as_ref()?.get(FS_SCOPE_KEY)?;
            Some(scope.get(FS_SCOPE_ROOT_KEY)?.as_str()?.to_string())
        });
        Self {
            session_id: session_id.to_string(),
            parent_session_id: parent.session_id.clone(),
            parent_entry_id,
            model,
            provider,
            thinking_level,
            provider_options: None,
            // `Fallback`: only what was left while no worker held the accounts.
            account: last
                .and_then(|last| last.account.clone())
                .filter(|account| account.source != AccountSource::Fallback),
            // Of a function policy, only one that asks the person applies there.
            functions: last.and_then(|last| last.limits.clone()),
            skills: None,
            fs_scope: root.map(|root| json!({ FS_SCOPE_ROOT_KEY: root })),
            created_at_ms: AgentMessage::now_ms(),
            source: "open".to_string(),
        }
    }

    /// The working folder the side chat is locked to.
    pub fn root(&self) -> Option<&str> {
        self.fs_scope
            .as_ref()
            .and_then(|scope| scope.get(FS_SCOPE_ROOT_KEY))
            .and_then(Value::as_str)
    }

    /// The account the turn runs on: the stored one, else the one its
    /// provider options name (`provider_options[<provider>].account`).
    pub(crate) fn account_id(&self) -> Option<&str> {
        if let Some(account) = &self.account {
            return Some(&account.id);
        }
        let options = self.provider_options.as_ref()?;
        self.provider
            .as_deref()
            .and_then(|provider| options.get(provider))
            .and_then(|o| o.get("account"))
            .or_else(|| options.values().find_map(|o| o.get("account")))
            .and_then(Value::as_str)
    }

    /// `side_chat_lock`, the session metadata clients display.
    pub fn summary(&self) -> Value {
        let mut summary = json!({});
        if !self.model.is_empty() {
            summary["model"] = json!(self.model);
        }
        if let Some(provider) = &self.provider {
            summary["provider"] = json!(provider);
        }
        if let Some(level) = self.thinking_level {
            summary["thinking_level"] = json!(level);
        }
        if let Some(account) = self.account_id() {
            summary["account"] = json!(account);
        }
        summary
    }
}

// ── small rules ──

pub(crate) fn not_found(what: &str) -> HarnessError {
    HarnessError::rejected("not_found", format!("{what} does not exist"), json!({}))
}

fn not_side_chat(session_id: &str) -> HarnessError {
    HarnessError::rejected(
        "not_side_chat",
        format!("session {session_id} is not a side chat"),
        json!({}),
    )
}

fn nothing_to_fork(session_id: &str) -> HarnessError {
    HarnessError::rejected(
        "nothing_to_fork",
        "A side chat sees the conversation up to a reply, and this one has no turn yet.",
        json!({ "session_id": session_id }),
    )
}

/// Session metadata of a decision side chat: the console's isolated copy of
/// a pending decision (`<session>/<question>`). It also names `side_chat_of`,
/// but it is not a side chat of this module: it runs under the harness's
/// `side_chat_functions` ceiling and the console ends it with its decision.
pub const DECISION_KEY: &str = "side_chat_question";

/// The conversation a side chat belongs to, from its metadata. `None` for a
/// session that is no side chat, and for a decision side chat
/// ([`DECISION_KEY`]), which this module neither locks, lists, deletes with
/// its conversation, closes, keeps nor summarizes.
pub fn side_chat_parent(metadata: &Map<String, Value>) -> Option<&str> {
    if metadata.contains_key(DECISION_KEY) {
        return None;
    }
    metadata
        .get(SIDE_CHAT_OF)
        .and_then(Value::as_str)
        .filter(|parent| !parent.is_empty())
}

/// `{}` is no options (the router reads both the same).
fn normalized_provider_options(
    options: Option<&BTreeMap<String, Value>>,
) -> Option<BTreeMap<String, Value>> {
    options.filter(|map| !map.is_empty()).cloned()
}

/// An empty skills list is every skill, like none.
fn normalized_skills(skills: Option<&Vec<String>>) -> Option<Vec<String>> {
    skills.filter(|list| !list.is_empty()).cloned()
}

/// The working folder a send names: `Some(root)` when its metadata names
/// `fs_scope` (`Some(None)` for an explicit clear), `None` when it does not.
fn requested_root(options: &SendOptions) -> Option<Option<&str>> {
    let scope = options.metadata.as_ref()?.as_object()?.get(FS_SCOPE_KEY)?;
    Some(scope.get(FS_SCOPE_ROOT_KEY).and_then(Value::as_str))
}

/// The derived title of a first message: whitespace collapsed, cut at
/// [`TITLE_MAX_CHARS`] with an ellipsis (the clients' `deriveTitle`).
pub fn derive_title(text: &str) -> Option<String> {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() {
        return None;
    }
    if clean.chars().count() <= TITLE_MAX_CHARS {
        return Some(clean);
    }
    let cut: String = clean.chars().take(TITLE_MAX_CHARS).collect();
    Some(format!("{}…", cut.trim_end()))
}

fn message_text(message: &MessageInput) -> Option<String> {
    match message {
        MessageInput::Text(text) => Some(text.clone()),
        MessageInput::Message(message) => match message.as_ref() {
            AgentMessage::User(user) => Some(crate::types::attachment_names::words(&user.content)),
            _ => None,
        },
    }
}

/// The turn record a side chat starts from: the conversation's, finished,
/// under the side chat's id and a turn id of its own. Its first send
/// continues from it as from any previous turn — the same system prompt,
/// skills, policy, working folder and language — so the request it sends
/// is the conversation's. Nothing that belongs to the conversation's
/// running work travels: no calls, no parent, no observers, no budget.
pub fn seeded_record(parent: &TurnRecord, session_id: &str) -> TurnRecord {
    let mut record = parent.clone();
    let now = AgentMessage::now_ms();
    record.session_id = session_id.to_string();
    record.turn_id = crate::ids::new_turn_id();
    record.status = TurnStatus::Completed;
    record.step = 0;
    record.turn_count = 0;
    record.recall_context = None;
    record.recall_sent = false;
    record.message_preview = None;
    record.abort = false;
    record.stopped_by = None;
    record.exchange_finished = false;
    record.continues = false;
    record.owes_completion = false;
    record.fired_observers.clear();
    // What it answered was sent to the conversation.
    record.sends.clear();
    record.watermark_entry_id = None;
    record.stream_request_id = None;
    record.calls.clear();
    record.parent = None;
    record.display_parent_session_id = None;
    record.failed_calls.clear();
    record.context_snapshot = None;
    record.result = None;
    record.result_error = None;
    record.stop_reason = None;
    record.failure = None;
    // A conversation compacting at its end (D158) can be forked: the
    // compaction, and a Stop of it, stay the conversation's.
    record.compacting = None;
    record.compaction_stopped = false;
    // The account was the conversation's turn's: the side chat's first turn
    // takes its lock's (D80).
    record.account = None;
    record.side_chat = None;
    record.told_side_chat = false;
    record.validation_retries = 0;
    record.transient_resumes = 0;
    record.transient_resumes_total = 0;
    record.length_cuts = 0;
    record.ask_step = None;
    record.ask_seen_step = None;
    record.created_at = now;
    record.updated_at = now;
    // A side chat is a root of its own: unmetered unless it says otherwise.
    record.options.budget_root_session_id = None;
    record.options.budget_ledger = None;
    record.options.max_total_tokens = None;
    record.options.max_cost_usd = None;
    // Only the working folder survives from the turn's own metadata, and
    // that the conversation is held to it.
    record.options.metadata = record
        .options
        .filesystem_root()
        .map(|root| json!({ FS_SCOPE_KEY: { FS_SCOPE_ROOT_KEY: root } }));
    record.options.keep_to_folder_as(&parent.options);
    record
}

// ── the lock in state ──

pub async fn load_lock(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<SideChatLock>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, LOCK_SCOPE, session_id, timeout).await?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|e| HarnessError::State(format!("side chat lock {session_id}: {e}")))
}

async fn save_lock(deps: &Deps, lock: &SideChatLock) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = serde_json::to_value(lock)
        .map_err(|e| HarnessError::State(format!("side chat lock serialize: {e}")))?;
    crate::state::state_set(&deps.iii, LOCK_SCOPE, &lock.session_id, value, timeout).await
}

/// Store a lock that gained a value (a lock made before phase 4 that
/// gained its account), and show it (best effort).
pub(crate) async fn relock(deps: &Deps, lock: &SideChatLock) -> Result<(), HarnessError> {
    save_lock(deps, lock).await?;
    let display = MetaPatch::set(SIDE_CHAT_LOCK, lock.summary()).quiet();
    if let Err(error) = deps
        .session()
        .await
        .patch_meta(&lock.session_id, &display)
        .await
    {
        tracing::warn!(session_id = %lock.session_id, %error, "could not show the side chat's lock");
    }
    Ok(())
}

/// Forget a side chat's lock (`keep`, and deletion).
pub async fn delete_lock(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_delete(&deps.iii, LOCK_SCOPE, session_id, timeout).await
}

// ── reads ──

/// The side chats of `session_id`: the sessions whose `side_chat_of` names
/// it (`session::list` filtered on that key), in the store's order, without
/// its decision side chats ([`DECISION_KEY`]).
pub async fn side_chats_of(
    session: &SessionClient,
    session_id: &str,
) -> Result<Vec<SessionSummary>, HarnessError> {
    Ok(session
        .list_summaries(Some(json!({ SIDE_CHAT_OF: session_id })))
        .await?
        .into_iter()
        .filter(|chat| chat.metadata.as_ref().and_then(side_chat_parent) == Some(session_id))
        .collect())
}

/// How many messages the fork copied, when the side chat records it.
pub fn forked_message_count(summary: &SessionSummary) -> Option<u64> {
    summary
        .metadata
        .as_ref()?
        .get(SIDE_CHAT_FORK_POINT)?
        .get("message_count")?
        .as_u64()
}

/// The conversation's entry a side chat was forked at, when recorded.
pub fn fork_entry_id(summary: &SessionSummary) -> Option<String> {
    summary
        .metadata
        .as_ref()?
        .get(SIDE_CHAT_FORK_POINT)?
        .get("entry_id")?
        .as_str()
        .map(str::to_string)
}

/// The messages added in the side chat after the fork (all of them when the
/// fork point is not recorded: a side chat forked before phase 2).
pub fn own_message_count(summary: &SessionSummary) -> u64 {
    summary
        .message_count
        .saturating_sub(forked_message_count(summary).unwrap_or(0))
}

/// Whether anything was sent in the side chat since the fork. A side chat
/// forked before phase 2 has no recorded count: its transcript is read for
/// a message after `side_chat_from`, and without that anchor it counts as
/// sent (it is never discarded on a guess).
async fn sent_in(session: &SessionClient, summary: &SessionSummary) -> Result<bool, HarnessError> {
    if let Some(base) = forked_message_count(summary) {
        return Ok(summary.message_count > base);
    }
    let Some(from) = summary.meta_str(SIDE_CHAT_FROM) else {
        return Ok(true);
    };
    let entries = session.messages_strict(&summary.session_id).await?;
    Ok(
        match entries.iter().position(|entry| entry.entry_id == from) {
            Some(at) => entries[at + 1..]
                .iter()
                .any(|entry| entry.message.is_some()),
            None => true,
        },
    )
}

/// The entry `open` forks at by default: the last user or assistant message
/// (the ADE's `lastSpokenEntry`), skipping the reply a running turn is still
/// streaming.
async fn last_spoken_entry(
    session: &SessionClient,
    session_id: &str,
    is_streaming: impl Fn(&str) -> bool,
) -> Result<Option<String>, HarnessError> {
    let tail = session
        .call_raw(
            "session::messages-tail",
            json!({ "session_id": session_id, "limit": 50, "include_custom": false,
                    "include_image_data": false }),
        )
        .await?;
    Ok(tail
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .rev()
        .filter(|item| !crate::clients::session::is_person_only(item))
        .filter(|item| !item["entry_id"].as_str().is_some_and(&is_streaming))
        .find(|item| matches!(item["message"]["role"].as_str(), Some("user" | "assistant")))
        .and_then(|item| item["entry_id"].as_str())
        .map(str::to_string))
}

// ── open ──

/// What a side chat or a fork starts from: the conversation's last turn, in
/// the harness that runs it.
pub(crate) enum Base {
    Iii(Box<TurnRecord>),
    Foreign {
        target: ForeignTarget,
        /// None for a chat continued from elsewhere that ran no turn here.
        last: Option<Box<ExtTurnRecord>>,
    },
}

impl Base {
    /// `None`: a conversation in iii that ran no turn yet.
    pub(crate) async fn of(
        deps: &Deps,
        parent_id: &str,
        route: Route,
        stored: Option<StoredSession>,
    ) -> Result<Option<Self>, HarnessError> {
        let timeout = deps.cfg().await.session_timeout_ms;
        match route {
            Route::Iii => {
                let record = crate::state::get_turn(&deps.iii, parent_id, timeout).await?;
                Ok(record.map(|record| Self::Iii(Box::new(record))))
            }
            Route::Foreign(target) => {
                // A sub-agent's transcript: its copy would take no message.
                if let Some(stored) = &stored {
                    ensure_writable(&stored.metadata, parent_id)?;
                }
                let last = ext_turn::get_record(deps, parent_id).await?.map(Box::new);
                Ok(Some(Self::Foreign { target, last }))
            }
        }
    }

    /// The harness that runs the conversation.
    pub(crate) fn harness(&self) -> &str {
        match self {
            Self::Iii(_) => III,
            Self::Foreign { target, .. } => &target.harness,
        }
    }

    /// The message another harness's running turn answers. Where a side chat
    /// starts then: what that turn wrote, and a message sent into it, come
    /// after it and aren't final.
    fn answering(&self) -> Option<String> {
        match self {
            Self::Foreign {
                last: Some(last), ..
            } if last.status == TurnStatus::Running => last.user_entry_id.clone(),
            _ => None,
        }
    }

    /// The conversation's last turn, running or not.
    pub(crate) fn last_turn(&self) -> Option<&str> {
        match self {
            Self::Iii(last) => Some(&last.turn_id),
            Self::Foreign { last, .. } => last.as_ref().map(|last| last.turn_id.as_str()),
        }
    }

    /// The turn running now, in either harness, unless its reply is final.
    pub(crate) fn running(&self) -> Option<&str> {
        match self {
            Self::Iii(last) => (!last.status.is_terminal() && last.compacting.is_none())
                .then_some(last.turn_id.as_str()),
            Self::Foreign { last, .. } => last
                .as_ref()
                .filter(|last| last.status == TurnStatus::Running)
                .map(|last| last.turn_id.as_str()),
        }
    }

    /// Whether the entry is a reply the running turn may still change.
    fn is_streaming(&self, entry_id: &str) -> bool {
        match self {
            // A turn compacting at its end (chat-projects D158) has replied:
            // its reply is final, so the fork takes it.
            Self::Iii(record) => {
                !record.status.is_terminal()
                    && record.compacting.is_none()
                    && entry_id == crate::ids::assistant_entry_id(&record.turn_id, record.step)
            }
            // Another harness's turn writes several, and says only at its end
            // that they are final.
            Self::Foreign { .. } => crate::fork::wrote(self.running(), entry_id),
        }
    }
}

const FORK_TIMEOUT_MS: u64 = 15_000;

/// The worker gives the copy what it keeps for the conversation. `known`: where in
/// the agent's own session the copy ends (`last_turn_id`, `entry_id`), for a copy
/// that may go on in a copy of it.
pub(crate) async fn fork_in_worker(
    deps: &Deps,
    target: &ForeignTarget,
    parent_id: &str,
    side_chat_id: &str,
    known: Value,
) -> Result<(), HarnessError> {
    let mut payload = known;
    payload["session_id"] = json!(side_chat_id);
    payload["from_session_id"] = json!(parent_id);
    let answer = deps
        .iii
        .call(CallRequest {
            function_id: format!("{}{FORK_SUFFIX}", target.namespace),
            payload,
            action: None,
            timeout_ms: Some(FORK_TIMEOUT_MS),
        })
        .await;
    let why = match answer {
        Ok(answer) if answer["status"] == "forked" => return Ok(()),
        Ok(answer) => format!("it answered {answer}"),
        Err(error) => error.to_string(),
    };
    Err(HarnessError::Dependency(format!(
        "{} could not copy the chat: {why}",
        target.name
    )))
}

/// A chat of many megabytes takes a while to copy.
const COPY_TIMEOUT_MS: u64 = 60_000;

/// A copy that is not ready yet. What is sent into it waits until this is
/// dropped.
pub(crate) struct Unready {
    _sends: LockGuard,
    /// For a send that was on its way before: a session-manager that names its
    /// copies itself announces them first.
    _turn: LockGuard,
}

fn unready_key(session_id: &str) -> String {
    format!("copy:{session_id}")
}

impl Unready {
    async fn hold(deps: &Deps, session_id: &str) -> Self {
        Self {
            _sends: deps.locks.guard(&unready_key(session_id)).await,
            _turn: deps.locks.guard(session_id).await,
        }
    }
}

/// Whether `session_id` is a copy that is being made ready now.
pub(crate) fn is_unready(deps: &Deps, session_id: &str) -> bool {
    deps.locks.is_held(&unready_key(session_id))
}

/// Wait while `session_id` is a copy that is being made ready: before that a
/// send, or a copy of it, would find none of the original's settings. An error
/// when nothing came of it.
pub(crate) async fn until_ready(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    if !is_unready(deps, session_id) {
        return Ok(());
    }
    drop(deps.locks.guard(&unready_key(session_id)).await);
    match deps.session().await.exists(session_id).await? {
        true => Ok(()),
        false => Err(not_found(&format!("session {session_id}"))),
    }
}

/// `session::fork`: the new session's id, how many messages it got, and the
/// hold on it, taken before it is announced. The caller ends with
/// [`release`](delete_session_tree::release) or [`discard_untagged`]; without
/// either the copy takes no message and goes at the next start.
///
/// `harness` is the one that is to make it ready. `draft` waits in its composer
/// from the start: who opens the copy while it is being made ready finds it, and
/// nothing written there is replaced.
pub(crate) async fn copy_session(
    deps: &Deps,
    from: &str,
    harness: &str,
    entry_id: &str,
    title: &str,
    draft: Option<&str>,
) -> Result<(String, u64, Unready), HarnessError> {
    let id = crate::ids::new_session_id();
    let mut unready = Unready::hold(deps, &id).await;
    delete_session_tree::reserve(deps, &id).await?;
    let timeout = deps.cfg().await.session_timeout_ms.max(COPY_TIMEOUT_MS);
    let mut request = json!({ "session_id": from, "entry_id": entry_id, "title": title,
        "new_session_id": id });
    if let Some(draft) = draft {
        request["draft"] = json!(draft);
    }
    let forked = deps
        .iii
        .call(CallRequest {
            function_id: "session::fork".into(),
            payload: request,
            action: None,
            timeout_ms: Some(timeout),
        })
        .await;
    let forked = match forked {
        Ok(forked) => forked,
        Err(error) => {
            // The worker's own code is in the text.
            let error = error.to_string();
            let gone = ["session/entry_not_found", "session/not_found"];
            let gone = gone.iter().any(|code| error.contains(code));
            // After any other error the copy may still come.
            let noted = match gone || error.contains("session/invalid_request") {
                true => delete_session_tree::release(deps, &id).await,
                false => delete_session_tree::give_up(deps, &id).await,
            };
            if let Err(error) = noted {
                tracing::warn!(session_id = id, %error, "could not note that no copy was made");
            }
            return Err(match gone {
                true => not_found(&format!("entry {entry_id} of session {from}")),
                false => HarnessError::Dependency(format!("session::fork: {error}")),
            });
        }
    };
    let made = forked["session_id"]
        .as_str()
        .ok_or_else(|| HarnessError::Dependency("session::fork returned no session_id".into()))?;
    if made != id {
        // A session-manager that names its copies itself. `harness::fork` refuses
        // one; side chats were made with it before.
        unready = Unready::hold(deps, made).await;
        let reserved = delete_session_tree::reserve(deps, made).await;
        if let Err(error) = reserved.and(delete_session_tree::release(deps, &id).await) {
            discard_untagged(deps, &deps.session().await, made).await;
            return Err(error);
        }
    }
    // Whoever makes the copy ready has to be who runs it.
    if forked["meta"]["harness"].as_str().unwrap_or(III) != harness {
        discard_untagged(deps, &deps.session().await, made).await;
        return Err(HarnessError::rejected(
            "cannot_fork",
            "The chat moved to another agent in this moment. Try again.",
            json!({ "session_id": from }),
        ));
    }
    let copied = forked["meta"]["message_count"].as_u64().unwrap_or(0);
    Ok((made.to_string(), copied, unready))
}

pub async fn open(
    deps: &Deps,
    req: SideChatOpenRequest,
) -> Result<SideChatOpenResponse, HarnessError> {
    let parent_id = req.session_id.trim();
    if parent_id.is_empty() {
        return Err(HarnessError::InvalidRequest(
            "session_id must not be empty".into(),
        ));
    }
    until_ready(deps, parent_id).await?;
    let session = deps.session().await;
    let parent = session
        .summary(parent_id)
        .await?
        .ok_or_else(|| not_found(&format!("session {parent_id}")))?;
    if parent
        .metadata
        .as_ref()
        // Any side chat, a decision's included: a side chat of a side chat
        // is never wanted.
        .is_some_and(|metadata| metadata.contains_key(SIDE_CHAT_OF))
    {
        return Err(HarnessError::rejected(
            "nested_side_chat",
            "This is already a side chat. Ask in it directly.",
            json!({ "session_id": parent_id }),
        ));
    }
    delete_session_tree::ensure_live(deps, parent_id).await?;
    let (route, stored) = resolve_route(deps, None, Some(parent_id)).await?;
    if let Route::Foreign(target) = &route
        && (target.side_chats || !target.fork)
    {
        return consult::open(deps, target, &parent, req).await;
    }
    let base = Base::of(deps, parent_id, route, stored)
        .await?
        .ok_or_else(|| nothing_to_fork(parent_id))?;
    let entry_id = match req
        .entry_id
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        Some(entry_id) => entry_id.to_string(),
        None => match base.answering() {
            Some(entry_id) => entry_id,
            None => last_spoken_entry(&session, parent_id, |id| base.is_streaming(id))
                .await?
                .ok_or_else(|| nothing_to_fork(parent_id))?,
        },
    };
    let (side_chat_id, copied, _unready) =
        copy_session(deps, parent_id, base.harness(), &entry_id, TITLE, None).await?;
    let tagged = async {
        let quote = req.quote;
        let (id, base) = (&side_chat_id, &base);
        let meta = tag(deps, &session, &parent, base, id, &entry_id, copied, quote).await?;
        delete_session_tree::release(deps, id).await?;
        Ok::<_, HarnessError>(meta)
    };
    match tagged.await {
        Ok(meta) => Ok(SideChatOpenResponse {
            session_id: side_chat_id,
            meta,
        }),
        Err(error) => {
            // Untagged, the fork would show up as an ordinary conversation.
            discard_untagged(deps, &session, &side_chat_id).await;
            Err(error)
        }
    }
}

/// Lock and tag a fresh fork; returns its session record.
#[allow(clippy::too_many_arguments)]
async fn tag(
    deps: &Deps,
    session: &SessionClient,
    parent: &SessionSummary,
    base: &Base,
    side_chat_id: &str,
    entry_id: &str,
    copied: u64,
    quote: Option<SideChatQuote>,
) -> Result<Value, HarnessError> {
    // The fork's copy of the entry it was cut at: its last copied message.
    let from = session
        .call_raw(
            "session::messages-tail",
            json!({ "session_id": side_chat_id, "limit": 1, "include_custom": false,
                    "include_image_data": false }),
        )
        .await?
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|messages| messages.last())
        .and_then(|item| item["entry_id"].as_str())
        .map(str::to_string);
    let forked_at = Some(entry_id.to_string());
    let (lock, keeps_to_folder) = match base {
        Base::Iii(last) => {
            let mut lock = SideChatLock::from_options(
                side_chat_id,
                &parent.session_id,
                forked_at,
                &last.options,
                "open",
            );
            lock.account = last.account.clone();
            seed_turn(deps, last, side_chat_id, entry_id).await?;
            (lock, last.options.keeps_to_folder())
        }
        Base::Foreign { target, last } => {
            fork_in_worker(deps, target, &parent.session_id, side_chat_id, json!({})).await?;
            let last = last.as_deref();
            if let Some(last) = last {
                ext_turn::seed_copy(deps, last, side_chat_id).await?;
            }
            let lock = SideChatLock::from_foreign(side_chat_id, parent, forked_at, last);
            (lock, false)
        }
    };
    save_lock(deps, &lock).await?;
    let mut patch = MetaPatch {
        description: Some(String::new()),
        ..MetaPatch::default()
    };
    patch
        .set
        .insert(SIDE_CHAT_OF.into(), json!(parent.session_id));
    if let Some(from) = from {
        patch.set.insert(SIDE_CHAT_FROM.into(), json!(from));
    }
    patch.set.insert(SIDE_CHAT_LOCK.into(), lock.summary());
    patch.set.insert(
        SIDE_CHAT_FORK_POINT.into(),
        json!({ "entry_id": entry_id, "message_count": copied }),
    );
    patch.unset = SPAWN_LINK_KEYS
        .iter()
        .chain(OWN_NAME_KEYS.iter())
        .chain([SIDE_CHAT_SUMMARIES, crate::accounts::IN_USE_KEY].iter())
        .map(|key| key.to_string())
        .collect();
    // A kept side chat that is now a conversation still carries its own
    // quotes and summaries; a side chat of it starts without them.
    match quote {
        Some(quote) => {
            patch.set.insert(SIDE_CHAT_QUOTES.into(), json!([quote]));
        }
        None => patch.unset.push(SIDE_CHAT_QUOTES.into()),
    }
    if keeps_to_folder && parent.meta_str(HELD_TO_READS) == Some(&parent.session_id) {
        patch.set.insert(HELD_TO_READS.into(), json!(side_chat_id));
    }
    session.patch_meta(side_chat_id, &patch).await
}

/// The side chat starts from the conversation's own turn, finished.
pub(crate) async fn seed_turn(
    deps: &Deps,
    last: &TurnRecord,
    side_chat_id: &str,
    entry_id: &str,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut seeded = seeded_record(last, side_chat_id);
    // The side chat's context meter starts at its conversation's (W1.5):
    // the newer of the turn's snapshot and the stored one, as
    // `harness::status` reads it. None yet: no snapshot, as before.
    let stored = match crate::context_snapshot::get(&deps.iii, &last.session_id, timeout).await {
        Ok(stored) => stored,
        Err(error) => {
            tracing::warn!(session_id = %last.session_id, %error, "conversation's context snapshot unreadable; the side chat starts without one");
            None
        }
    };
    let inherited =
        crate::context_snapshot::newest(last.context_snapshot.clone(), stored).map(|snapshot| {
            crate::context_snapshot::inherited(
                &snapshot,
                side_chat_id,
                &seeded.turn_id,
                entry_id,
                seeded.created_at,
            )
        });
    seeded.context_snapshot = inherited.clone();
    crate::state::put_turn(&deps.iii, &seeded, timeout).await?;
    if let Some(snapshot) = &inherited {
        crate::context_snapshot::put(&deps.iii, snapshot, timeout).await?;
    }
    Ok(())
}

/// A fork that could not be made ready goes, with what it wrote. Where that
/// fails too, it takes no message until it is gone.
pub(crate) async fn discard_untagged(deps: &Deps, session: &SessionClient, side_chat_id: &str) {
    let timeout = deps.cfg().await.session_timeout_ms;
    let deleted = session
        .call_raw("session::delete", json!({ "session_id": side_chat_id }))
        .await;
    let noted = match deleted {
        Ok(_) => delete_session_tree::release(deps, side_chat_id).await,
        Err(error) => {
            tracing::warn!(session_id = side_chat_id, %error, "could not delete a copy that is not ready; trying again later");
            delete_session_tree::give_up(deps, side_chat_id).await
        }
    };
    if let Err(error) = noted {
        tracing::warn!(session_id = side_chat_id, %error, "could not note what becomes of a copy that is not ready");
    }
    let _ = crate::state::delete_turn(&deps.iii, side_chat_id, timeout).await;
    let _ = delete_lock(deps, side_chat_id).await;
    let _ = consult::delete(deps, side_chat_id).await;
}

// ── the lock on send ──

/// What `harness::send` does after delivering a side chat's message.
#[derive(Debug, Default)]
pub(crate) struct SideChatSend {
    /// The title its first message gives it.
    pub retitle: Option<String>,
}

/// Enforce a side chat's lock on a send: a request naming another value
/// than the lock's fails `side_chat_locked`; the fields it leaves out run on
/// the lock's values, written into the request when the session's last turn
/// ran on others (a side chat locked after the fact). A side chat forked
/// before phase 2 is locked here, to its conversation's options now.
/// `None` for a session that is not a side chat.
pub(crate) async fn prepare_send(
    deps: &Deps,
    session_id: &str,
    metadata: &Map<String, Value>,
    req: &mut SendRequest,
    caller_holds_session_lock: bool,
) -> Result<Option<SideChatSend>, HarnessError> {
    let says_it_consults = metadata.contains_key(consult::SIDE_CHAT_CONSULTS);
    let Some(parent) = side_chat_parent(metadata) else {
        return match says_it_consults {
            true => Err(consult::no_record(session_id)),
            false => Ok(None),
        };
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let consults = consult::record(deps, session_id).await?;
    if consults.is_none() && says_it_consults {
        // Never an ordinary side chat, which nothing would judge.
        return Err(consult::no_record(session_id));
    }
    let is_consult = consults.is_some();
    if let Some(record) = consults {
        // No fork and no lock: its model is a setting.
        consult::prepare_send(deps, record, req).await?;
    }
    let lock = match load_lock(deps, session_id).await? {
        Some(lock) => Some(lock),
        None if is_consult => None,
        None => {
            let _guard = if caller_holds_session_lock {
                None
            } else {
                Some(deps.locks.guard(session_id).await)
            };
            lazy_lock(deps, session_id, parent).await?
        }
    };
    if let Some(lock) = &lock {
        check_lock(lock, req)?;
        let prev = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
        fill_from_lock(lock, prev.as_ref(), req);
    }
    named_after(deps, session_id, metadata, req).await.map(Some)
}

/// The same for a side chat another harness runs. One without a lock (the
/// ADE's own fork, or one whose lock is gone) runs as the conversation it is
/// there.
pub(crate) async fn prepare_foreign_send(
    deps: &Deps,
    session_id: &str,
    metadata: &Map<String, Value>,
    req: &mut SendRequest,
) -> Result<Option<SideChatSend>, HarnessError> {
    if side_chat_parent(metadata).is_none() {
        return Ok(None);
    }
    if let Some(lock) = load_lock(deps, session_id).await? {
        check_lock(&lock, req)?;
        fill_foreign(&lock, req);
    }
    named_after(deps, session_id, metadata, req).await.map(Some)
}

/// What another harness's turn takes from the lock where the send leaves it
/// out: its record names no earlier turn's options to go on with.
fn fill_foreign(lock: &SideChatLock, req: &mut SendRequest) {
    if req.model.is_none() && !lock.model.is_empty() {
        req.model = Some(lock.model.clone());
        req.provider = req.provider.take().or_else(|| lock.provider.clone());
    }
    let options = req.options.get_or_insert_with(SendOptions::default);
    options.thinking_level = options.thinking_level.or(lock.thinking_level);
    if requested_root(options).is_none()
        && let Some(root) = lock.root()
    {
        let metadata = options
            .metadata
            .get_or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = metadata.as_object_mut() {
            map.insert(FS_SCOPE_KEY.into(), json!({ FS_SCOPE_ROOT_KEY: root }));
        }
    }
}

/// Whether a send's options say that its turn sums the side chat up.
pub(crate) fn is_summary(options_metadata: Option<&Value>) -> bool {
    options_metadata.and_then(|m| m.get(SUMMARY_TURN_KEY)) == Some(&json!(true))
}

/// The side chat's first message names it, unless the person did.
async fn named_after(
    deps: &Deps,
    session_id: &str,
    metadata: &Map<String, Value>,
    req: &SendRequest,
) -> Result<SideChatSend, HarnessError> {
    let summary_turn = is_summary(req.options.as_ref().and_then(|o| o.metadata.as_ref()));
    let mut out = SideChatSend::default();
    if !summary_turn && metadata.get("title_manual") != Some(&json!(true)) {
        let title = deps
            .session()
            .await
            .summary(session_id)
            .await?
            .map(|summary| summary.title);
        if title.as_deref() == Some(TITLE) {
            out.retitle = message_text(&req.message).as_deref().and_then(derive_title);
        }
    }
    Ok(out)
}

/// Lock a side chat forked before phase 2 to its conversation's options now,
/// and give it the conversation's turn record to start from when it has no
/// turn of its own. `None` when the conversation has no turn record (the
/// side chat then runs unlocked, as before).
async fn lazy_lock(
    deps: &Deps,
    session_id: &str,
    parent: &str,
) -> Result<Option<SideChatLock>, HarnessError> {
    if let Some(lock) = load_lock(deps, session_id).await? {
        return Ok(Some(lock));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some(record) = crate::state::get_turn(&deps.iii, parent, timeout).await? else {
        tracing::warn!(
            session_id,
            parent,
            "side chat's conversation has no turn record; not locked"
        );
        return Ok(None);
    };
    let mut lock = SideChatLock::from_options(session_id, parent, None, &record.options, "lazy");
    lock.account = record.account.clone();
    if crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout)
        .await?
        .is_none()
    {
        crate::state::put_turn(&deps.iii, &seeded_record(&record, session_id), timeout).await?;
    }
    save_lock(deps, &lock).await?;
    let session = deps.session().await;
    let mut display = MetaPatch::set(SIDE_CHAT_LOCK, lock.summary()).quiet();
    // It is held from here on as its conversation is, so it says so as well.
    if record.options.keeps_to_folder()
        && let Ok(Some((_, conversation))) = session.origin(parent).await
        && conversation.get(HELD_TO_READS) == Some(&json!(parent))
    {
        display.set.insert(HELD_TO_READS.into(), json!(session_id));
    }
    if let Err(error) = session.patch_meta(session_id, &display).await {
        tracing::warn!(session_id, %error, "could not show the side chat's lock");
    }
    Ok(Some(lock))
}

fn locked(field: &str, sent: Value, lock: Value) -> HarnessError {
    HarnessError::rejected(
        "side_chat_locked",
        LOCKED_MESSAGE,
        json!({ "field": field, "sent": sent, "locked": lock }),
    )
}

/// A send that names a different value than the lock's for the model, the
/// provider, the effort (`thinking_level`, `provider_options`, `reasoning`),
/// the functions, the skills or the working folder fails. The account in
/// `provider_options` is not compared: the harness drops a client's and runs
/// the side chat on the lock's. So does one that
/// names a prompt field or an agent: the side chat keeps the conversation's
/// system prompt. Naming the lock's own value is accepted.
pub fn check_lock(lock: &SideChatLock, req: &SendRequest) -> Result<(), HarnessError> {
    if let Some(model) = req.model.as_deref()
        && !lock.model.is_empty()
        && model != lock.model
    {
        return Err(locked("model", json!(model), json!(lock.model)));
    }
    if let Some(provider) = req.provider.as_deref()
        && !lock.model.is_empty()
        && Some(provider) != lock.provider.as_deref()
    {
        return Err(locked("provider", json!(provider), json!(lock.provider)));
    }
    let Some(options) = req.options.as_ref() else {
        return Ok(());
    };
    if let Some(level) = options.thinking_level
        && Some(level) != lock.thinking_level
    {
        return Err(locked(
            "thinking_level",
            json!(level),
            json!(lock.thinking_level),
        ));
    }
    if let Some(sent) = options.provider_options.as_ref()
        && crate::accounts::without_account(Some(sent))
            != crate::accounts::without_account(lock.provider_options.as_ref())
    {
        return Err(locked(
            "provider_options",
            json!(sent),
            json!(lock.provider_options),
        ));
    }
    if let Some(reasoning) = options.reasoning {
        return Err(locked(
            "reasoning",
            json!(reasoning),
            json!(lock.thinking_level),
        ));
    }
    if let Some(functions) = options.functions.as_ref()
        && Some(functions) != lock.functions.as_ref()
    {
        return Err(locked("functions", json!(functions), json!(lock.functions)));
    }
    if let Some(skills) = options.skills.as_ref()
        && normalized_skills(Some(skills)) != lock.skills
    {
        return Err(locked("skills", json!(skills), json!(lock.skills)));
    }
    if let Some(root) = requested_root(options)
        && root != lock.root()
    {
        return Err(locked("fs_scope", json!(root), json!(lock.root())));
    }
    for (field, named) in [
        ("agent", options.agent.is_some()),
        ("system_prompt", options.system_prompt.is_some()),
        (
            "system_prompt_strategy",
            options.system_prompt_strategy.is_some(),
        ),
    ] {
        if named {
            return Err(locked(field, json!(true), Value::Null));
        }
    }
    Ok(())
}

/// Write the lock's values into the fields a send leaves out, where the
/// session's last turn ran on others. A side chat `open` made starts from
/// the conversation's own record, so this writes nothing there; it matters
/// for a side chat locked after the fact.
pub fn fill_from_lock(lock: &SideChatLock, prev: Option<&TurnRecord>, req: &mut SendRequest) {
    let prev = prev.map(|record| (&record.options, record.status.is_terminal()));
    if req.model.is_none()
        && prev.is_none_or(|(o, _)| o.model != lock.model || o.provider != lock.provider)
    {
        req.model = Some(lock.model.clone());
        if req.provider.is_none() {
            req.provider = lock.provider.clone();
        }
    }
    let options = req.options.get_or_insert_with(SendOptions::default);
    if options.thinking_level.is_none()
        && options.provider_options.is_none()
        && options.reasoning.is_none()
        && prev.is_none_or(|(o, _)| {
            o.thinking_level != lock.thinking_level
                || crate::accounts::without_account(o.provider_options.as_ref())
                    != crate::accounts::without_account(lock.provider_options.as_ref())
        })
    {
        options.thinking_level = lock.thinking_level;
        // `{}` is the explicit "no provider options", never the provider default.
        options.provider_options = Some(lock.provider_options.clone().unwrap_or_default());
    }
    if options.functions.is_none() && prev.is_none_or(|(o, _)| o.functions != lock.functions) {
        options.functions = Some(lock.functions.clone().unwrap_or_default());
    }
    if requested_root(options).is_none()
        && let Some(root) = lock.root()
        && prev.is_none_or(|(o, _)| o.filesystem_root() != Some(root))
    {
        let metadata = options
            .metadata
            .get_or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = metadata.as_object_mut() {
            map.insert(FS_SCOPE_KEY.into(), json!({ FS_SCOPE_ROOT_KEY: root }));
        }
    }
    // The skills filter changes only between turns, on a session that has a
    // skills index (`harness::send`'s own rule).
    if options.skills.is_none()
        && let Some((o, terminal)) = prev
        && terminal
        && let Some(context) = o.skill_context.as_ref()
        && normalized_skills(context.filter.as_ref()) != lock.skills
    {
        options.skills = Some(lock.skills.clone().unwrap_or_default());
    }
}

/// After the side chat's first message landed: name it after the message
/// (best effort; the send already succeeded).
pub(crate) async fn after_send(deps: &Deps, session_id: &str, prepared: SideChatSend) {
    let Some(title) = prepared.retitle else {
        return;
    };
    let patch = MetaPatch {
        title: Some(title),
        ..MetaPatch::default()
    };
    if let Err(error) = deps.session().await.patch_meta(session_id, &patch).await {
        tracing::warn!(session_id, %error, "could not name the side chat after its first message");
    }
}

// ── close, keep, summarize ──

async fn side_chat(
    session: &SessionClient,
    session_id: &str,
) -> Result<(SessionSummary, String), HarnessError> {
    let summary = session
        .summary(session_id)
        .await?
        .ok_or_else(|| not_found(&format!("session {session_id}")))?;
    let parent = summary
        .metadata
        .as_ref()
        .and_then(side_chat_parent)
        .map(str::to_string)
        .ok_or_else(|| not_side_chat(session_id))?;
    Ok((summary, parent))
}

pub async fn close(
    deps: &Deps,
    req: SideChatRequest,
) -> Result<SideChatCloseResponse, HarnessError> {
    let session = deps.session().await;
    let (summary, _) = side_chat(&session, &req.session_id).await?;
    // Written and not sent is not empty either, wherever it was written: who asks may
    // not have seen it.
    if sent_in(&session, &summary).await? || session.holds_draft(&req.session_id).await? {
        return Ok(SideChatCloseResponse {
            deleted: false,
            operation_id: None,
        });
    }
    // The durable deletion: a tombstone first, so a late send cannot
    // recreate it, then the session and everything the harness kept for it.
    let snapshot = crate::functions::delete_session_tree::handle(
        deps,
        crate::functions::delete_session_tree::DeleteRequest {
            session_id: req.session_id.clone(),
        },
    )
    .await?;
    if snapshot.status == crate::functions::delete_session_tree::DeletionStatus::Failed {
        return Err(HarnessError::Dependency(format!(
            "side chat {} not deleted: {}",
            req.session_id,
            snapshot.error.unwrap_or_default()
        )));
    }
    Ok(SideChatCloseResponse {
        deleted: true,
        operation_id: Some(snapshot.operation_id),
    })
}

pub async fn keep(deps: &Deps, req: SideChatRequest) -> Result<SideChatKeepResponse, HarnessError> {
    let session = deps.session().await;
    let (_, parent) = side_chat(&session, &req.session_id).await?;
    if let Some(consults) = consult::record(deps, &req.session_id).await? {
        // On its own it would be judged by nothing.
        return Err(HarnessError::rejected(
            "side_chat_unsupported",
            format!(
                "A side chat of a {} conversation stays with it: it may do what that conversation \
                 may.",
                consults.name
            ),
            json!({ "harness": consults.harness }),
        ));
    }
    let parent = session.summary(&parent).await?;
    // Membership writes keep `updated_at` (D50): the kept conversation sorts
    // by its own last activity.
    let mut patch = MetaPatch::default().quiet();
    patch.unset = [
        SIDE_CHAT_OF,
        SIDE_CHAT_FROM,
        SIDE_CHAT_LOCK,
        SIDE_CHAT_FORK_POINT,
    ]
    .iter()
    .map(|key| key.to_string())
    .collect();
    if let Some(parent) = parent {
        match parent.meta_str(crate::projects::METADATA_KEY) {
            Some(project) => {
                patch
                    .set
                    .insert(crate::projects::METADATA_KEY.into(), json!(project));
            }
            None => patch.unset.push(crate::projects::METADATA_KEY.into()),
        }
    }
    let meta = session.patch_meta(&req.session_id, &patch).await?;
    delete_lock(deps, &req.session_id).await?;
    Ok(SideChatKeepResponse { meta })
}

/// `side_chat_busy` while the side chat's turn compacts at its end (D158).
pub const SIDE_CHAT_COMPACTING: &str = "Wait for the side chat to finish compacting.";
const SIDE_CHAT_ANSWERING: &str = "Wait for the side chat's reply, then ask for a summary.";

/// Longest `summarize` waits for its reply when asked for `items`.
const SUMMARY_WAIT: Duration = Duration::from_secs(60);
const SUMMARY_POLL: Duration = Duration::from_millis(300);

pub async fn summarize(
    deps: &Deps,
    req: SideChatSummarizeRequest,
) -> Result<SideChatSummarizeResponse, HarnessError> {
    let session = deps.session().await;
    let (chat, _) = side_chat(&session, &req.session_id).await?;
    let foreign = session
        .stored(&req.session_id)
        .await?
        .and_then(|stored| stored.harness)
        .filter(|harness| !harness.is_empty() && harness != III);
    let last = match &foreign {
        Some(_) => ext_turn::get_record(deps, &req.session_id).await?,
        None => None,
    };
    if last
        .as_ref()
        .is_some_and(|last| last.status == TurnStatus::Running)
    {
        return Err(HarnessError::rejected(
            "side_chat_busy",
            SIDE_CHAT_ANSWERING,
            json!({ "session_id": req.session_id }),
        ));
    }
    if let (Some(harness), true) = (&foreign, req.items) {
        // The numbers of its messages reach iii's own model only.
        let name = last.as_ref().map_or(harness, |last| &last.name);
        return Err(HarnessError::rejected(
            "unsupported_by_harness",
            format!("{name} can't name the message of each conclusion."),
            json!({ "harness": harness, "what": "summary_items" }),
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Some(record) = crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, timeout)
        .await?
        .filter(|record| !record.status.is_terminal())
    {
        // Merged into the running turn, the prompt would not be a turn of
        // its own and its reply would never be marked as the summary.
        let message = if record.compacting.is_some() {
            SIDE_CHAT_COMPACTING
        } else {
            SIDE_CHAT_ANSWERING
        };
        return Err(HarnessError::rejected(
            "side_chat_busy",
            message,
            json!({ "session_id": req.session_id }),
        ));
    }
    let mut metadata = json!({ SUMMARY_TURN_KEY: true });
    if req.items {
        let entries = session.messages_strict(&req.session_id).await?;
        let own = summary::own(&entries, chat.meta_str(SIDE_CHAT_FROM));
        if !own.iter().any(summary::is_from_the_person) {
            // The model would sum up the conversation before the fork.
            return Ok(SideChatSummarizeResponse {
                items: Some(Vec::new()),
                ..SideChatSummarizeResponse::default()
            });
        }
        let summaries = summaries_of(&chat);
        let summaries: Vec<&str> = summaries.iter().map(String::as_str).collect();
        metadata[summary::SOURCES_KEY] = json!(summary::sources(own, &summaries));
    }
    let sent = crate::functions::send::handle(
        deps,
        SendRequest {
            session_id: Some(req.session_id.clone()),
            message: MessageInput::Text(SUMMARY_PROMPT.to_string()),
            model: None,
            provider: None,
            idempotency_key: None,
            session: None,
            options: Some(SendOptions {
                metadata: Some(metadata),
                ..SendOptions::default()
            }),
            harness: None,
        },
    )
    .await?;
    let reply = if req.items {
        summary_reply(deps, &session, &req.session_id, &sent.turn_id).await?
    } else {
        None
    };
    let (entry_id, outcome) = reply.unzip();
    let (summary, items) = outcome.map(|o| (o.summary, o.items)).unzip();
    Ok(SideChatSummarizeResponse {
        turn_id: Some(sent.turn_id),
        entry_id,
        summary,
        items,
    })
}

/// The reply of a `summarize` turn with `items`, once it completes. `None`
/// when that takes longer than [`SUMMARY_WAIT`].
async fn summary_reply(
    deps: &Deps,
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<(String, summary::Outcome)>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let until = tokio::time::Instant::now() + SUMMARY_WAIT;
    while tokio::time::Instant::now() < until {
        tokio::time::sleep(SUMMARY_POLL).await;
        let Some(record) = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout)
            .await?
            .filter(|record| record.turn_id == turn_id)
        else {
            // Another turn already: the reply is in the side chat's metadata.
            return Ok(None);
        };
        match record.status {
            TurnStatus::Running | TurnStatus::AwaitingFunctions => {}
            TurnStatus::Completed => {
                let entries = session.messages_strict(session_id).await?;
                return Ok(reply_of(&entries, turn_id).and_then(|reply| {
                    Some((reply.entry_id.clone(), summary::outcome(&record, reply)?))
                }));
            }
            TurnStatus::Cancelled | TurnStatus::Failed => {
                return Err(HarnessError::rejected(
                    "side_chat_summary_failed",
                    record
                        .result_error
                        .as_deref()
                        .unwrap_or("The summary was stopped."),
                    json!({ "session_id": session_id, "turn_id": turn_id }),
                ));
            }
        }
    }
    Ok(None)
}

/// The last assistant message a turn wrote.
fn reply_of<'a>(entries: &'a [LoadedEntry], turn_id: &str) -> Option<&'a LoadedEntry> {
    let prefix = format!("e_{turn_id}_");
    entries.iter().rev().find(|entry| {
        entry.entry_id.starts_with(&prefix)
            && matches!(entry.message, Some(AgentMessage::Assistant(_)))
    })
}

/// The replies in `side_chat_summaries`.
fn summaries_of(summary: &SessionSummary) -> Vec<String> {
    summary
        .metadata
        .as_ref()
        .and_then(|m| m.get(SIDE_CHAT_SUMMARIES))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// At the end of a `summarize` turn: append its reply's entry id (the last
/// assistant message the turn wrote) to `side_chat_summaries`, keeping the
/// newest [`SUMMARIES_KEPT`], and its conclusions, when they were asked for,
/// to `side_chat_summary_items`. Best effort and idempotent on a redelivered
/// step; any other turn is left alone.
pub async fn record_summary_reply(session: &SessionClient, record: &TurnRecord) {
    if !is_summary(record.options.metadata.as_ref()) {
        return;
    }
    let (session_id, turn_id) = (&record.session_id, &record.turn_id);
    let outcome = |reply: &LoadedEntry| summary::outcome(record, reply);
    if let Err(error) = append_summary(session, session_id, turn_id, outcome).await {
        tracing::warn!(session_id = %record.session_id, %error, "could not record the side chat's summary reply");
    }
}

/// The same at the end of a `summarize` turn in another harness.
pub(crate) async fn record_foreign_summary(
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
) {
    if let Err(error) = append_summary(session, session_id, turn_id, |_| None).await {
        tracing::warn!(session_id, %error, "could not record the side chat's summary reply");
    }
}

async fn append_summary(
    session: &SessionClient,
    session_id: &str,
    turn_id: &str,
    outcome: impl Fn(&LoadedEntry) -> Option<summary::Outcome>,
) -> Result<(), HarnessError> {
    let entries = session.messages_strict(session_id).await?;
    let Some(reply) = reply_of(&entries, turn_id) else {
        return Ok(());
    };
    let Some(summary) = session.summary(session_id).await? else {
        return Ok(());
    };
    let mut ids = summaries_of(&summary);
    if ids.contains(&reply.entry_id) {
        return Ok(());
    }
    ids.push(reply.entry_id.clone());
    let skip = ids.len().saturating_sub(SUMMARIES_KEPT);
    let ids: Vec<String> = ids.into_iter().skip(skip).collect();
    let mut patch = MetaPatch::default();
    if let Some(outcome) = outcome(reply) {
        let known = summary
            .metadata
            .as_ref()
            .and_then(|m| m.get(summary::SIDE_CHAT_SUMMARY_ITEMS));
        patch.set.insert(
            summary::SIDE_CHAT_SUMMARY_ITEMS.into(),
            summary::stored(known, &ids, &reply.entry_id, &outcome),
        );
    }
    patch.set.insert(SIDE_CHAT_SUMMARIES.into(), json!(ids));
    session.patch_meta(session_id, &patch).await.map(drop)
}

#[cfg(test)]
pub(crate) mod tests;

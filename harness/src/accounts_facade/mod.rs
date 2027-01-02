//! `harness::accounts::*` (harness-hub W1, contract §2): one place for the
//! accounts every agent harness runs on, grouped in account families
//! (D101). The facade holds no accounts: each family has an owner. The
//! `claude-code` family's is the tmux worker, read and driven through its
//! `tmux::accounts::*` with an adapter ([`tmux`]); tmux and its wire do not
//! change, and released clients keep calling it. Every other family's is the
//! worker that describes it ([`owners`]), which speaks this same contract.
//! Until one does, Codex shows the usage tmux reads. The decisions (Dnnn),
//! problems (Pnn) and sections (§) cited in this module are harness-hub's
//! (iii-hq/app, `projects/harness-hub`).
//!
//! - **Reads** (`list`, `usage::read`, `pins`) are agents' (D105): no
//!   link, code or key ever reaches them.
//! - **Sign-ins** (`sign_in::*`) run one state machine (§5); a new account
//!   is made when its sign-in starts and removed when it ends without
//!   `done`, unless it holds a sign-in all the same (D108, D154). Which of
//!   Claude Code's accounts are provisional is kept here, in memory; the
//!   other owners run their own sign-ins.
//! - **Writes** (`set_default`, `pin`, `update`, `remove`, `rules`,
//!   `dismiss`) and sign-ins are internal; an agent's call to one waits
//!   for the person (`iii-permissions.yaml`).
//! - **`resolve`** answers tmux which account a window opened in a folder
//!   takes (§4.3).
//! - **`harness::accounts::on-changed`** is a hint to read `list` again,
//!   coalesced per family; tmux's feed and the owners' events are observed
//!   only while it is (P48).

mod calls;
pub mod conversations;
mod feed;
mod handlers;
mod owners;
mod pins;
mod sign_in;
mod switch_now;
pub mod tmux;
pub mod wire;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::functions::harnesses;

#[cfg(test)]
pub(crate) use feed::deliver;
pub use feed::projects_changed;

pub const LIST_ID: &str = "harness::accounts::list";
pub const USAGE_READ_ID: &str = "harness::accounts::usage::read";
pub const PINS_ID: &str = "harness::accounts::pins";
pub const SIGN_IN_START_ID: &str = "harness::accounts::sign_in::start";
pub const SIGN_IN_STATUS_ID: &str = "harness::accounts::sign_in::status";
pub const SIGN_IN_INPUT_ID: &str = "harness::accounts::sign_in::input";
pub const SIGN_IN_CANCEL_ID: &str = "harness::accounts::sign_in::cancel";
pub const SET_DEFAULT_ID: &str = "harness::accounts::set_default";
pub const SWITCH_NOW_ID: &str = "harness::accounts::switch_now";
pub const PIN_ID: &str = "harness::accounts::pin";
pub const UPDATE_ID: &str = "harness::accounts::update";
pub const REMOVE_ID: &str = "harness::accounts::remove";
pub const RULES_ID: &str = "harness::accounts::rules";
pub const DISMISS_ID: &str = "harness::accounts::dismiss";
pub const RESOLVE_ID: &str = "harness::accounts::resolve";
pub const ON_CHANGED_ID: &str = "harness::accounts::on-changed";
/// The facade's target for tmux's feed: internal, denied to agents.
pub const ON_TMUX_CHANGED_ID: &str = "harness::accounts::on-tmux-changed";
/// Its target for the owners' events: internal, denied to agents.
pub const ON_OWNER_CHANGED_ID: &str = "harness::accounts::on-owner-changed";

pub const LIST_DESC: &str = "The accounts the Chat's agent harnesses run on, by account family \
     (claude-code, codex, antigravity, ...): { contract: 1, harnesses: [{ id, name, owner, state, runs, multi, \
     sign_in, can, default, revision, accounts: [{ id, name, color, builtin, email?, plan?, state: \
     ok | signed_out | needs_sign_in | at_limit, usage, used_by: { conversations, windows } }], \
     sign_ins, switch?, rules?, suggestion?, error? }] }. Takes { harness? } for one family. \
     `default` is the default account's id. Never a sign-in link, code or key.";
pub const USAGE_READ_DESC: &str = "How much of each account's usage windows is used: { harnesses: \
     [{ id, accounts: [{ id, usage: { as_of_ms, windows: [{ kind: five_hour | week, model?, \
     used_percent, resets_at_ms }], extra?, credits?, error? } | null }] }] }. Takes { harness?, \
     account?, refresh? }. as_of_ms says when a number was read. refresh asks for a reading now, \
     which each family allows so often: once a minute per account, more where it is read more \
     often anyway (Codex, every 30 s).";
pub const PINS_DESC: &str = "The projects and tmux windows pinned to an account of any family: { pins: [{ \
     harness, target: { kind: project | window, id, name, folder?, session? }, account }] }. Takes \
     { harness? }. Pinned conversations are counted in list's used_by, not listed here.";
pub const SIGN_IN_START_DESC: &str = "Internal (the person approves): start signing an account in \
     and answer the sign-in with its page's link. { harness, account? } signs that account in \
     again; without account a new account is made now (name?, color?; client_ref required) and \
     removed if the sign-in ends without done and left it signed out. shape is one of the family's \
     sign_in, its first by default. client_ref is new for each sign-in asked for: a start with the \
     client_ref of a sign-in still told answers that one. browser: host opens the engine computer's \
     browser; make_default makes the account the default once signed in.";
pub const SIGN_IN_STATUS_DESC: &str = "Internal (the person approves): a sign-in, as soon as its \
     version is above the one given or wait_ms (at most 25000) runs out. gone a minute after it \
     ended.";
pub const SIGN_IN_INPUT_DESC: &str = "Internal (the person approves): give a sign-in what its page \
     showed (or what it takes), as secret_value, and answer once it is checked. Errors invalid_code (it \
     still waits), rejected (get a new link), expired, gone. The value is never logged or kept, and \
     iii's traces mask it.";
pub const SIGN_IN_CANCEL_DESC: &str = "Internal (the person approves): stop a sign-in; answers how \
     it ended ({ state }): cancelled, or done when it finished first. checking: its code was \
     still being checked and it may be saved all the same; sign_in::status and the event \
     say, within about 20 seconds, whether it ended done or cancelled.";
pub const SET_DEFAULT_DESC: &str = "Internal (the person approves): make an account its family's \
     default. { state: switched | waiting | unchanged, default, following, restarted, after_turn, \
     waiting_for, waiting_for_sessions }: waiting means the switch waits for the agents on the new \
     account's folder; each of the Chat's conversations among waiting_for_sessions has \
     conversation, answering, sub_agents and commands. now: true (claude-code), when all the \
     switch waits for is the Chat's conversations, also stops what holds it (an answer under way, \
     sub-agents) in those conversations only; anything else that holds it (a terminal, a window, \
     a conversation that went to work after that) stops nothing, and the answer is waiting with \
     it. Errors not_signed_in, blocked, owner_check_on, signing_in, busy, replaced (now: a newer \
     choice of the default came while the switch waited; nothing more stops).";
pub const SWITCH_NOW_DESC: &str = "Internal (the person approves): move a Chat conversation to \
     the account it is to run on now (claude-code): its agent stops its answer, its sub-agents and \
     then itself with its background commands, and starts again, idle, on the account. { harness, \
     conversation } answers { state: moved | unchanged, account?, stopped: { answer, sub_agents, \
     commands } }. Errors not_supported, unknown_target (no such conversation), unknown_account, \
     not_signed_in, busy (a sign-in or a switch under way, or its agent still at work where it \
     was), failed. An error before its agent stops leaves the conversation where it was, though \
     one while stopping may have stopped its answer or some sub-agents already (its message says \
     what); failed after its agent stopped (it did not start on the account) leaves the \
     conversation on the account, its agent stopped, for its next message to start.";
pub const PIN_DESC: &str = "Internal (the person approves): pin a conversation, a project or a \
     tmux window to an account. { harness, target: { conversation } | { project } | { window }, \
     account: id | \"global\" | null }: global follows the default account even in a pinned \
     project, null removes the pin. Answers the pin and the account the target runs on now.";
pub const UPDATE_DESC: &str = "Internal (the person approves): rename or recolour an account, or \
     change what its folder shares. Answers the account.";
pub const REMOVE_DESC: &str = "Internal (the person approves): remove an account (delete_files \
     deletes its folder too: in_use while a conversation runs on it). Not the built-in account, \
     the default one, or one a switch waits for. { removed: false } when it was already gone.";
pub const RULES_DESC: &str = "Internal (the person approves): change the rules for when the \
     default account runs low (mode, at, five_hour, back_after_reset, order) and answer them.";
pub const DISMISS_DESC: &str =
    "Internal (the person approves): \"Not now\" on a suggestion to change the default account.";
pub const RESOLVE_DESC: &str = "Internal (tmux's): the account a window opened in a folder takes: \
     { account: id | global, source: project | default, project_id? } from the chat project whose \
     folder holds it (the deepest; the oldest project on a tie).";
pub const ON_CHANGED_DESC: &str = "Private event: something in a family's accounts changed. { \
     revision, harness, change: accounts | default | sign_in | pins | rules | usage, account?, \
     login_id?, state? }. A hint to read harness::accounts::list again (and ::pins, if shown): \
     changes within 250 ms go out as one, named by the first of these kinds. Never a link, a \
     code or a key.";
pub const ON_TMUX_CHANGED_DESC: &str = "Internal: tmux's feed (tmux::on-changed) while \
     harness::accounts::on-changed is observed.";
pub const ON_OWNER_CHANGED_DESC: &str = "Internal: the event of a worker that holds a family's \
     accounts (<prefix>::accounts::on-changed) while harness::accounts::on-changed is observed.";

// ── timeouts (contract §1.3: shorter than the clients', D129) ──

pub(crate) const OWNER_MS: u64 = 10_000;
pub(crate) const REFRESH_MS: u64 = 25_000;
pub(crate) const START_MS: u64 = 80_000;
pub(crate) const INPUT_MS: u64 = 70_000;
pub(crate) const STATUS_WAIT_MAX_MS: u64 = 25_000;
pub(crate) const SWITCH_MS: u64 = 80_000;

/// The facade's clocks; tests shorten them.
#[derive(Debug, Clone)]
pub struct Timings {
    /// Changes of one family within this go out as one event.
    pub coalesce: Duration,
    /// How long an ended sign-in is kept for `status` (tmux keeps its own
    /// as long, `LINGER_MS`).
    pub ended_kept: Duration,
    /// A provisional account's removal: tried when its sign-in ends (after
    /// `ended_kept` for one that failed or expired, once its Claude Code
    /// is gone for one cancelled), then again after each of these (D108).
    pub removal_retries: Vec<Duration>,
    /// How often `sign_in::status` asks tmux while it waits.
    pub status_poll: Duration,
    /// How often tmux is asked about a sign-in under way, whether or not a
    /// client asks: well within the minute it lists one that ended.
    pub watch_poll: Duration,
    /// How long a cancel waits for the answer to a code being checked: tmux
    /// answers it with the cancel.
    pub code_answer: Duration,
    /// How long after its cancel a sign-in may still be saved: tmux gives a
    /// check under way 15 s to finish, then a few to stop.
    pub check_grace: Duration,
    /// The same for a cancelled sign-in with no check under way: tmux kills
    /// a Claude Code that hasn't stopped after 3 s.
    pub stop_grace: Duration,
    /// How soon the Chat's harnesses are asked again what they run on, and
    /// the accounts' owners what they hold, when one of them did not answer.
    pub describe_again: Duration,
    /// `set_default { now }`: the pauses before tmux's list is read again, once
    /// what held the switch stopped (Claude Code says it is idle a moment
    /// later).
    pub now_again: Vec<Duration>,
    /// The bound of the whole of a `set_default { now }`: within the
    /// client's ([`SWITCH_MS`]).
    pub now_within: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            coalesce: Duration::from_millis(250),
            ended_kept: Duration::from_secs(60),
            removal_retries: [2, 15, 60].map(Duration::from_secs).to_vec(),
            status_poll: Duration::from_secs(2),
            watch_poll: Duration::from_secs(15),
            code_answer: Duration::from_secs(3),
            check_grace: Duration::from_secs(20),
            stop_grace: Duration::from_secs(4),
            describe_again: Duration::from_secs(15),
            now_again: [1, 2, 3, 4].map(Duration::from_secs).to_vec(),
            now_within: Duration::from_millis(SWITCH_MS),
        }
    }
}

/// The facade's state: the sign-ins it runs, the provisional accounts, the
/// event's coalescing and tmux's feed. Cloned into [`Deps`].
#[derive(Clone, Default)]
pub struct Hub(Arc<HubInner>);

#[derive(Default)]
struct HubInner {
    timings: Timings,
    sign_ins: Mutex<sign_in::Book>,
    /// Something the book marked as under way is over.
    settled: tokio::sync::Notify,
    /// Held while a new account is named and added.
    adding: tokio::sync::Mutex<()>,
    /// Held while a conversation's `accounts` are read and written: the
    /// families share that field.
    pinning: tokio::sync::Mutex<()>,
    owners: owners::Owners,
    feed: feed::Feed,
    runs: Mutex<RunsCache>,
    schemas: Mutex<Schemas>,
    /// What each family's owner listed last, by family id (D479).
    listed: Mutex<std::collections::BTreeMap<String, Listed>>,
}

/// What a family's owner listed last: its default account and its built-in
/// one (id, name). A turn whose owner is gone runs on the built-in account
/// as before, and says so when the default was another one (D479).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub default: Option<String>,
    pub builtin: Option<(String, String)>,
}

/// tmux's request schemas the engine described, for the registry as it was
/// (its `generation`): read again once a worker comes or goes.
#[derive(Default)]
struct Schemas {
    generation: u64,
    by_id: std::collections::BTreeMap<String, Value>,
}

#[derive(Default)]
struct RunsCache {
    from: Weak<FunctionsSnapshot>,
    runs: Vec<(String, String)>,
    /// Until when, for a pass a harness did not answer.
    until: Option<Instant>,
}

impl Hub {
    pub fn with_timings(timings: Timings) -> Self {
        Self(Arc::new(HubInner {
            timings,
            ..HubInner::default()
        }))
    }

    fn timings(&self) -> &Timings {
        &self.0.timings
    }

    fn book(&self) -> std::sync::MutexGuard<'_, sign_in::Book> {
        self.0.sign_ins.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn feed(&self) -> &feed::Feed {
        &self.0.feed
    }

    fn schemas(&self) -> std::sync::MutexGuard<'_, Schemas> {
        self.0.schemas.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn owners(&self) -> &owners::Owners {
        &self.0.owners
    }

    /// Keeps what `family`'s owner listed now.
    fn remember(&self, family: &wire::Family) {
        // A listing its owner couldn't read says nothing of its default.
        if unreadable_family(family).is_some() {
            return;
        }
        let builtin = family.accounts.iter().find(|account| account.builtin);
        let listed = Listed {
            default: family.default.clone(),
            builtin: builtin.map(|account| (account.id.clone(), account.name.clone())),
        };
        let mut all = self.0.listed.lock().unwrap_or_else(|p| p.into_inner());
        all.insert(family.id.clone(), listed);
    }

    /// What `family`'s owner listed last, while this harness runs.
    pub(crate) fn last_listed(&self, family: &str) -> Option<Listed> {
        let all = self.0.listed.lock().unwrap_or_else(|p| p.into_inner());
        all.get(family).cloned()
    }
}

// ── errors (contract §1.2) ──

pub(crate) fn refused(code: &str, message: impl Into<String>) -> HarnessError {
    HarnessError::rejected(code, message, json!({}))
}

pub(crate) fn invalid_input(message: impl Into<String>) -> HarnessError {
    refused("invalid_input", message)
}

pub(crate) fn owner_unavailable(message: impl Into<String>) -> HarnessError {
    HarnessError::rejected("owner_unavailable", message, json!({ "retry": true }))
}

pub(crate) fn unknown_harness(harness: &str) -> HarnessError {
    refused(
        "unknown_harness",
        format!("No account family is called {harness:?}: harness::accounts::list names them."),
    )
}

pub(crate) fn not_supported(family: &str, what: &str) -> HarnessError {
    refused(
        "not_supported",
        format!("The {family} accounts can't {what}: see the family's `can`."),
    )
}

pub(crate) fn unknown_account(account: &str) -> HarnessError {
    refused(
        "unknown_account",
        format!("There is no account {account:?}: it may have been removed."),
    )
}

/// [`call_failed`] for tmux.
pub(crate) fn owner_error(function_id: &str, error: calls::CallError) -> HarnessError {
    if error == calls::CallError::Absent {
        return owner_unavailable(
            "The tmux worker, which holds Claude Code's accounts, is not on this engine.",
        );
    }
    call_failed("The tmux worker", function_id, error)
}

/// A call to an owner (`who`) that did not answer as the facade needs, as
/// the client reads it: the owner's own `{code, …}` passes through (P47), a
/// plain sentence is `failed`, no answer is `owner_unavailable`.
pub(crate) fn call_failed(who: &str, function_id: &str, error: calls::CallError) -> HarnessError {
    match error {
        calls::CallError::Absent => owner_unavailable(format!("{who} is not on this engine.")),
        calls::CallError::Timeout => owner_unavailable(format!(
            "{who} did not answer {function_id} in time: try again."
        )),
        calls::CallError::Bus(message) => owner_unavailable(format!(
            "{who} could not be reached ({message}): try again."
        )),
        calls::CallError::Refused(object) => {
            let mut object = object;
            if object.get("message").and_then(Value::as_str).is_none() {
                object["message"] = json!(format!("{function_id} refused."));
            }
            HarnessError::Rejected(object.to_string())
        }
        calls::CallError::Sentence(message) => refused("failed", message),
    }
}

/// [`owner_error`] for a tmux that may be there and lack only this
/// function: one too old for it, which trying again won't change.
pub(crate) async fn owner_failed(
    deps: &Deps,
    function_id: &str,
    error: calls::CallError,
) -> HarnessError {
    if error == calls::CallError::Absent && Offered::by_tmux(deps).await.lacks(function_id) {
        return refused(
            "not_supported",
            format!("The tmux worker on this engine has no {function_id}: update it."),
        );
    }
    owner_error(function_id, error)
}

/// The functions of the tmux on this engine; `None` when none that holds
/// the accounts could be seen.
struct Offered(Option<BTreeSet<String>>);

impl Offered {
    /// From the registry as it was last read, and from the engine itself
    /// when that shows no tmux: the registry is read again a moment after a
    /// worker joins.
    async fn by_tmux(deps: &Deps) -> Self {
        let known = Self::of(&*deps.functions().await);
        if known.0.is_some() {
            return known;
        }
        let ids = deps.engine().await.internal_function_ids().await;
        Self(ids.filter(|ids| ids.contains(tmux::LIST_ID)))
    }

    fn of(snapshot: &FunctionsSnapshot) -> Self {
        let public = snapshot.functions.iter().map(|f| &f.function_id);
        let ids: BTreeSet<String> = public
            .chain(&snapshot.internal_ids)
            .filter(|id| id.starts_with("tmux::"))
            .cloned()
            .collect();
        Self(ids.contains(tmux::LIST_ID).then_some(ids))
    }

    /// Whether that tmux is too old for `function_id`. One not seen lacks
    /// nothing that is known: the call finds out.
    fn lacks(&self, function_id: &str) -> bool {
        self.0
            .as_ref()
            .is_some_and(|ids| !ids.contains(function_id))
    }
}

/// Whether tmux's `function_id`, as it is registered now, takes `field`:
/// from the registry the harness keeps (each worker's start reads it again),
/// else from the engine, once until the registry changes. `None` when
/// neither tells.
pub(crate) async fn takes(deps: &Deps, function_id: &str, field: &str) -> Option<bool> {
    let registry = deps.functions().await;
    let listed = registry
        .functions
        .iter()
        .find(|f| f.function_id == function_id);
    let schema = match listed.and_then(|f| f.parameters.clone()) {
        Some(schema) => schema,
        None => {
            let known = {
                let schemas = deps.accounts_facade.schemas();
                let current = schemas.generation == registry.generation;
                current
                    .then(|| schemas.by_id.get(function_id).cloned())
                    .flatten()
            };
            match known {
                Some(schema) => schema,
                None => {
                    let schema = calls::request_schema(&deps.iii, function_id).await?;
                    let mut schemas = deps.accounts_facade.schemas();
                    if schemas.generation != registry.generation {
                        schemas.by_id.clear();
                        schemas.generation = registry.generation;
                    }
                    schemas
                        .by_id
                        .insert(function_id.to_string(), schema.clone());
                    schema
                }
            }
        }
    };
    // A schema that names no field says nothing of this one.
    let properties = schema.get("properties").filter(|it| it.is_object())?;
    Some(properties.get(field).is_some())
}

/// A call to tmux, its failure as the client reads it.
pub(crate) async fn ask(
    deps: &Deps,
    function_id: &str,
    payload: Value,
    timeout_ms: u64,
) -> Result<Value, HarnessError> {
    match calls::call(&deps.iii, function_id, payload, timeout_ms).await {
        Ok(value) => Ok(value),
        Err(error) => Err(owner_failed(deps, function_id, error).await),
    }
}

/// Who serves a family.
enum Served {
    /// `claude-code`, over tmux.
    Tmux,
    Owner(owners::Owned),
}

/// tmux reads all the accounts it holds together.
pub(crate) fn tmux_holds(family: &str) -> bool {
    family == tmux::CLAUDE_CODE
}

/// Who serves the family a request names. `codex` with no owner is only
/// listed (its usage), and can't do `what` was asked.
async fn served(deps: &Deps, harness: &str, what: &str) -> Result<Served, HarnessError> {
    let harness = harness.trim();
    match harness {
        family if tmux_holds(family) => return Ok(Served::Tmux),
        "" => {
            return Err(invalid_input(
                "`harness` names the account family, e.g. claude-code.",
            ));
        }
        _ => {}
    }
    match owners::find(deps, harness).await {
        Some(owned) => Ok(Served::Owner(owned)),
        None if harness == tmux::CODEX => Err(not_supported("Codex", what)),
        None => Err(unknown_harness(harness)),
    }
}

/// A family's accounts as the worker that holds it lists them now, for a
/// turn of a harness that runs on them (harness-hub W8): `Ok(None)` when no
/// worker holds it, `Err` (why, in words) when the one that does can't say,
/// also when it answers that its accounts can't be read (`unavailable`):
/// that listing names no default, and the turn would run on another
/// account. `claude-code` is tmux's, and never asked here.
pub(crate) async fn owner_family(
    deps: &Deps,
    family: &str,
) -> Result<Option<wire::Family>, String> {
    let Some(owned) = owners::find(deps, family).await else {
        return Ok(None);
    };
    match owners::read(deps, &owned, Instant::now()).await {
        Ok(listed) => match unreadable_family(&listed) {
            Some(why) => Err(why),
            None => Ok(Some(listed)),
        },
        Err(error) => Err(handlers::told(&error).1),
    }
}

/// Refresh only the family that held the turn. A local Codex rollout from
/// tmux cannot identify an account held by a worker.
pub(crate) async fn refresh_usage(
    deps: &Deps,
    family: &str,
    account: Option<String>,
) -> Result<Option<wire::UsageReadResponse>, HarnessError> {
    let request = wire::UsageReadRequest {
        harness: Some(family.into()),
        account,
        refresh: Some(true),
    };
    let registered = deps.functions().await;
    let present = |id: &str| registered.internal_ids.contains(id) || registered.lists(id);
    match served(deps, family, "usage::read").await {
        Ok(Served::Tmux) if present(tmux::USAGE_READ_ID) => {
            handlers::usage_read(deps, request).await.map(Some)
        }
        Ok(Served::Owner(owned))
            if owned.info.can.usage
                && owned.failing.is_none()
                && present(&owned.function("usage::read")) =>
        {
            owners::pass(deps, &owned, "usage::read", &request, REFRESH_MS)
                .await
                .map(Some)
        }
        _ => Ok(None),
    }
}

/// The families whose accounts a worker holds, by id.
pub(crate) async fn owned_families(deps: &Deps) -> Vec<String> {
    let owned = owners::owned(deps).await;
    owned.iter().map(|owned| owned.info.id.clone()).collect()
}

/// Why a listing whose owner couldn't read its accounts can't decide a
/// turn: the owner's words, else ours.
fn unreadable_family(family: &wire::Family) -> Option<String> {
    let failed = family.state == wire::FamilyState::Unavailable || family.error.is_some();
    if !failed {
        return None;
    }
    let said = family.error.as_ref().map(|error| error.message.clone());
    let said = said
        .or_else(|| family.detail.clone())
        .filter(|said| !said.trim().is_empty());
    Some(said.unwrap_or_else(|| format!("{} can't read its accounts now", family.owner)))
}

/// Whether `id` can name an account family.
pub(crate) fn is_family(id: &str) -> bool {
    owners::named(id)
}

/// An answer of another shape is the owner's fault, said without the
/// answer: it may carry a link.
pub(crate) fn unreadable(function_id: &str) -> HarnessError {
    refused(
        "failed",
        format!("The answer of {function_id} is in a shape this harness can't read."),
    )
}

/// An owner's answer in the facade's types, else [`unreadable`]. The log
/// gets no more than the client: serde's message may quote a value.
pub(crate) fn parse<T: serde::de::DeserializeOwned>(
    function_id: &str,
    value: Value,
) -> Result<T, HarnessError> {
    serde_json::from_value(value).map_err(|error| {
        tracing::warn!(
            function_id,
            kind = ?error.classify(),
            wanted = std::any::type_name::<T>(),
            "an answer the accounts facade cannot read"
        );
        unreadable(function_id)
    })
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// The Chat harnesses that run on an account family (`runs`): described
/// once per registry snapshot, as `harness::harnesses::list`, and again in a
/// while when one did not answer.
pub(crate) async fn runs(deps: &Deps, family: &str) -> Vec<String> {
    let snapshot = deps.functions().await;
    let cached = {
        let cache = deps
            .accounts_facade
            .0
            .runs
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        cache
            .from
            .upgrade()
            .is_some_and(|from| Arc::ptr_eq(&from, &snapshot))
            .then_some(cache.until)
            .is_some_and(|until| until.is_none_or(|until| Instant::now() < until))
            .then(|| cache.runs.clone())
    };
    let pairs = match cached {
        Some(pairs) => pairs,
        None => {
            let (snapshot, described) = harnesses::describe_all(deps).await;
            deps.routes
                .remember(&snapshot, harnesses::targets(&described));
            let list = harnesses::catalogue(
                described
                    .iter()
                    .map(|(function_id, value)| (function_id.as_str(), value.clone())),
            );
            let pairs: Vec<(String, String)> = list
                .harnesses
                .into_iter()
                .filter_map(|entry| Some((entry.account_family?, entry.id)))
                .collect();
            let mut cache = deps
                .accounts_facade
                .0
                .runs
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let whole = described.len() == harnesses::describe_functions(&snapshot).len();
            cache.from = Arc::downgrade(&snapshot);
            cache.runs = pairs.clone();
            cache.until =
                (!whole).then(|| Instant::now() + deps.accounts_facade.timings().describe_again);
            pairs
        }
    };
    pairs
        .into_iter()
        .filter(|(of, _)| of == family)
        .map(|(_, id)| id)
        .collect()
}

/// Register the facade: the event with its hooks, then every function.
pub fn register(iii: &Arc<iii_sdk::IIIClient>, deps: &Arc<Deps>) {
    feed::register(iii, deps);
    handlers::register(iii, deps);
}

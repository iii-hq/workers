//! A conversation that runs in another harness (tech-specs acp-client 6.3).
//!
//! The harness worker keeps a foreign turn's record, idempotency, queue,
//! session status and turn events; the owning worker runs the agent and
//! writes everything it says. One row per session in [`SCOPE`]: the last
//! turn's row stays after it ends, so `harness::status` answers between
//! turns. iii's `TurnRecord` and loop never see these rows. The harness
//! appends to the transcript between turns, and during one only the message
//! its worker took into it ([`STEER_SUFFIX`], chat-harnesses H24), which
//! session-manager chains after the worker's own entries.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::harnesses::{CANCEL_SUFFIX, ForeignTarget, III, STEER_SUFFIX, TURN_SUFFIX};
use super::send::{DeliveryChannel, SendRequest, SendResponse};
use super::status::{StatusReport, StatusRequest};
use super::stop::{StopRequest, StopResponse};
use crate::accounts_facade::conversations;
use crate::calling_chat::Sender;
use crate::child_report::ChildTurn;
use crate::clients::session::StoredSession;
use crate::context_snapshot::ContextSnapshotV1;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::held_queue::HeldFor;
use crate::ids;
use crate::limit_wait::Trier;
use crate::state::QueuedMessage;
use crate::types::message::AgentMessage;
use crate::types::model::ThinkingLevel;
use crate::types::turn::{FunctionPolicy, IdemRecord, TurnFailure, TurnFailureDetails, TurnStatus};

pub const SCOPE: &str = "harness_ext_turn";

/// How long `<namespace>::harness::turn` may take to accept a turn. The
/// worker answers before it starts the agent, so this only catches a worker
/// that is gone.
pub const TURN_START_TIMEOUT_MS: u64 = 10_000;

/// How long a stopped turn waits for its worker's report before the harness
/// ends it as cancelled, so Stop ends the turn even when the worker is gone.
pub const STOP_DEADLINE_MS: i64 = 15_000;

/// How long `<namespace>::harness::cancel` may take. Nobody waits on it:
/// the Stop deadline ends the turn whatever the worker answers.
pub const CANCEL_TIMEOUT_MS: u64 = 10_000;

/// How long `<namespace>::harness::steer` may take to take a message into
/// the running turn. The send waits for it under the session lock, and the
/// worker answers before it hands the message to its agent; a worker that
/// does not answer in time leaves the message in the queue.
#[cfg(not(test))]
pub const STEER_TIMEOUT_MS: u64 = 3_000;
#[cfg(test)]
pub const STEER_TIMEOUT_MS: u64 = 300;

/// How long a namespace's turn function may be out of the registry before
/// the harness ends its running turns as failed.
pub const ABSENCE_GRACE_MS: i64 = 30_000;

/// The longest the liveness check sleeps without a registry change.
pub const LIVENESS_TICK_MS: u64 = 60_000;

/// The `error` reason of a foreign session left `working` without a record.
pub const LOST_TURN_REASON: &str =
    "This conversation's turn was lost: the harness has no record of it.";

/// What a send named for its turn, passed to the owning worker as is. A
/// queued message keeps its own, so it runs with what its send named.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TurnOpts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    /// The session's working folder (`options.metadata.fs_scope.root`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The iii session an agent started this conversation from
    /// (`harness::spawn { harness }`, chat-harnesses H32): the turn's end
    /// reports to it, and the worker runs the turn as a delegated one, never
    /// with more permission than the person's own conversations. Set only by
    /// the harness; a send never carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// `options.system_prompt`, for a harness that declares `instructions`:
    /// what its agent is told beside its own system prompt. The
    /// conversation's later turns keep it until a send brings another
    /// (chat-harnesses H47).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// `options.functions` when it asks the person: the conversation's
    /// limits, which stay with it as an iii conversation's do. The worker
    /// gets `limited: true` for them and asks `harness::limits::check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<FunctionPolicy>,
    /// The turn's message is a person's own (`send::written_by_a_person`).
    /// The worker is told in a conversation with limits, where any other
    /// message may not be a command of its agent's (`!ls`, `/login`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub person: bool,
    /// `options.carry_on` of the turn's message.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carry_on: bool,
    /// `carry_on` is there only because the message is news: no send asked for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub news: bool,
    /// When that was asked last (epoch ms): what somebody ended since then is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_on_at: Option<i64>,
    /// The harness's own worker tells of work its agent already does
    /// ([`from_own_worker`]): to refuse it would only hide it.
    #[serde(skip)]
    pub already_runs: bool,
    /// Somebody asks for a failed turn again, or their next message waits behind it.
    #[serde(skip)]
    pub asked_now: bool,
}

/// The limits a conversation has with a message that brings `sent`, or none.
fn in_force<'a>(
    kept: Option<&'a FunctionPolicy>,
    sent: Option<&'a FunctionPolicy>,
) -> Option<&'a FunctionPolicy> {
    match (kept, sent) {
        (Some(kept), Some(sent)) if !sent.replaces(kept) => Some(kept),
        (kept, sent) => sent.or(kept),
    }
}

impl TurnOpts {
    /// As [`crate::types::turn::TurnOptions::carry_on_news`].
    fn carry_on_news(&mut self, at: i64) {
        if !self.carry_on {
            (self.carry_on, self.news, self.carry_on_at) = (true, true, Some(at));
        }
    }

    /// What the conversation keeps of its last turn where this one names
    /// nothing new.
    fn keep(&mut self, last: &ExtTurnRecord) {
        // A delegated conversation stays one: a person's send, a notification
        // or a retry in it still reports to the parent and still runs
        // delegated.
        if self.parent_session_id.is_none() {
            self.parent_session_id = last.parent_session_id.clone();
        }
        if self.instructions.is_none() {
            self.instructions = last.instructions.clone();
        }
        self.limits = in_force(last.limits.as_ref(), self.limits.as_ref()).cloned();
    }

    /// As the worker gets them.
    fn wire(&self) -> Map<String, Value> {
        let mut own = self.clone();
        let limits = own.limits.take();
        // The harness's own to keep.
        (own.carry_on, own.news, own.carry_on_at) = (false, false, None);
        own.person &= limits.is_some();
        let mut wire = match serde_json::to_value(own) {
            Ok(Value::Object(wire)) => wire,
            _ => Map::new(),
        };
        if let Some(limits) = limits {
            wire.insert("limited".into(), json!(true));
            if limits.unheld {
                wire.insert("unheld".into(), json!(true));
            }
        }
        wire
    }
}

/// The context window as the owning worker last reported it, in tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReportedContext {
    pub used: u64,
    pub size: u64,
}

/// A session's foreign turn. `name` and `worker` are the described ones, for
/// messages a person reads; the turn inputs are reused by a queued message
/// that carries none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtTurnRecord {
    pub session_id: String,
    pub turn_id: String,
    pub harness: String,
    pub namespace: String,
    pub name: String,
    pub worker: String,
    pub status: TurnStatus,
    #[serde(default)]
    pub stopping: bool,
    /// The chat whose agent stopped it, as on iii's turns: the first stop
    /// decides. A turn that ended another way all the same drops it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by: Option<Sender>,
    pub started_at: i64,
    #[serde(default)]
    pub last_report_at: Option<i64>,
    #[serde(default)]
    pub context: Option<ReportedContext>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub thinking_level: Option<ThinkingLevel>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub result_error: Option<String>,
    /// The harness declared `accounts` when the turn started: a queued
    /// message that starts after it gets an account too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub accounts: bool,
    /// The account family the harness declared when the turn started, when
    /// it isn't Claude Code's (harness-hub W8: `codex`, D461): a queued message
    /// that starts after it gets one of its accounts too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_family: Option<String>,
    /// The harness declared `retry` when the turn started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// The harness declared `steer` when the turn started: a send while it
    /// runs is offered to `<namespace>::harness::steer` (chat-harnesses H24).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub steer: bool,
    /// The conversation got its first limits while this turn ran, which began without them:
    /// no message joins it any more, they wait for a turn that has them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub limits_came_late: bool,
    /// The harness declared `said` when the turn started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub said: bool,
    /// The account the turn runs on, or the pinned one that is gone
    /// (chat-harnesses H22): Claude Code's, or its family's (`family`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<crate::accounts::TurnAccount>,
    /// Whether the turn's Claude Code skips permission prompts, and which
    /// level decided (claude-code-skip-permissions §3): set on every turn of
    /// the `claude-code` harness that reached its worker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_permissions: Option<crate::skip_permissions::TurnSkipPermissions>,
    /// Why a failed turn failed, when the harness decided it (an account it
    /// could not use) or the worker reported it: what `harness::status`
    /// answers as `failure`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TurnFailure>,
    /// The person's message (its transcript entry) that a failed or stopped turn
    /// never handed over: refused before its worker ran, or not taken by it. A
    /// retry hands it to the worker instead of `retry: true` (chat-harnesses
    /// H23). Written with every turn that carries a message; the turn's end
    /// keeps it only when the agent never got it ([`TurnEnd::undelivered`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undelivered_entry_id: Option<String>,
    /// The iii session this conversation's turns report to: an agent started
    /// it as its sub-agent (`harness::spawn { harness }`, chat-harnesses
    /// H32). Every later turn of the session keeps it, as an iii child's
    /// turns keep their parent link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    /// The transcript entry of the message the turn started with (a retry
    /// keeps the failed turn's): a sub-agent's final reply is the last
    /// assistant text after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_entry_id: Option<String>,
    /// When the turn ended (epoch ms): the `ended_at` of a sub-agent's
    /// report event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// The code of the error the harness ended the turn with, when its worker
    /// did not ([`TurnEnd::error_notice`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_notice: Option<String>,
    /// [`TurnOpts::instructions`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// [`TurnOpts::limits`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<FunctionPolicy>,
    /// [`TurnOpts::person`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub person: bool,
    /// When the turn was asked to stop, if what waited then could not be held: its end
    /// tries again, and starts nothing while it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unheld_since: Option<i64>,
    /// [`TurnOpts::carry_on`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carry_on: bool,
    /// [`TurnOpts::news`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub news: bool,
    /// [`TurnOpts::carry_on_at`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carry_on_at: Option<i64>,
    /// The worker was there and did not take the turn.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refused: bool,
}

impl ExtTurnRecord {
    /// The send this turn runs, as [`TurnRecord::taken`]: none when its agent
    /// never got the message or was stopped, for then the same send is new.
    ///
    /// [`TurnRecord::taken`]: crate::types::turn::TurnRecord::taken
    fn taken(&self) -> Option<IdemRecord> {
        let undelivered = self.status == TurnStatus::Failed && self.undelivered_entry_id.is_some();
        if undelivered || self.stopping || self.status == TurnStatus::Cancelled {
            return None;
        }
        Some(IdemRecord {
            session_id: self.session_id.clone(),
            turn_id: self.turn_id.clone(),
            entry_id: self.user_entry_id.clone()?,
            ts: self.started_at,
            person: false,
        })
    }

    fn opts(&self) -> TurnOpts {
        TurnOpts {
            model: self.model.clone(),
            provider: self.provider.clone(),
            thinking_level: self.thinking_level,
            cwd: self.cwd.clone(),
            parent_session_id: self.parent_session_id.clone(),
            instructions: self.instructions.clone(),
            limits: self.limits.clone(),
            person: false,
            carry_on: false,
            news: false,
            carry_on_at: None,
            already_runs: false,
            asked_now: false,
        }
    }

    /// The same turn once more, for the message it had.
    fn again(&self) -> TurnOpts {
        TurnOpts {
            person: self.person,
            carry_on: self.carry_on,
            news: self.news,
            carry_on_at: self.carry_on_at,
            ..self.opts()
        }
    }

    pub(crate) fn target(&self) -> ForeignTarget {
        ForeignTarget {
            harness: self.harness.clone(),
            namespace: self.namespace.clone(),
            name: self.name.clone(),
            worker: self.worker.clone(),
            accounts: self.accounts,
            account_family: self
                .account_family
                .clone()
                .or_else(|| self.accounts.then(|| crate::accounts::PROVIDER.to_string())),
            retry: self.retry,
            // A running turn's target only reaches its worker again (the
            // queued messages after it); whether a send may carry
            // `/compact`, or a queued one be `/clear`, was settled when it was accepted.
            compact: false,
            clear: true,
            steer: self.steer,
            said: self.said,
            // Read only when a turn is first sent: a delegated session's
            // later turns keep its parent through the record.
            effort: false,
            permissions: false,
            delegation: false,
            side_chats: false,
            instructions: false,
            limits: false,
            limits_detail: None,
        }
    }
}

/// How a foreign turn ends.
#[derive(Debug, Clone)]
pub struct TurnEnd {
    pub status: TurnStatus,
    pub reason: Option<String>,
    pub result_error: Option<String>,
    /// The code of the error notice the harness writes, for an end the
    /// worker did not write a message for.
    pub error_notice: Option<String>,
    pub context: Option<ReportedContext>,
    /// The harness ended the turn without a report from the worker (a failed
    /// start, the Stop deadline, the liveness check).
    pub harness_ended: bool,
    /// What the record keeps for `harness::status`: the failure the harness
    /// decided, or the one the worker reported. Its `retryable` and
    /// `details` also go into the harness's error notice.
    pub failure: Option<TurnFailure>,
    /// The phase of a failure the harness decided before the worker ran
    /// (`pre_turn`): its error notice takes the iii loop's full shape.
    pub phase: Option<&'static str>,
    /// The technical detail of that failure, for the notice's `detail`.
    pub detail: Option<String>,
    /// The agent never got the turn's message: the failed or stopped record keeps
    /// [`ExtTurnRecord::undelivered_entry_id`] for a retry or a resume.
    pub undelivered: bool,
    /// [`ExtTurnRecord::refused`].
    pub refused: bool,
}

impl TurnEnd {
    /// A turn the harness failed before its worker ran: an account it could
    /// not use (chat-harnesses H22), with the notice the iii loop writes.
    fn refused(message: String, failure: TurnFailure, detail: Option<String>) -> Self {
        Self {
            status: TurnStatus::Failed,
            reason: Some(message.clone()),
            result_error: Some(message),
            error_notice: Some(failure.code.clone()),
            context: None,
            harness_ended: true,
            failure: Some(failure),
            phase: Some("pre_turn"),
            detail,
            undelivered: true,
            refused: false,
        }
    }
}

/// The end of a turn that nobody sits in front of and that would surely run into a
/// usage limit: its message waits for that one, and its harness is not asked.
async fn at_known_limit(deps: &Deps, record: &ExtTurnRecord) -> Option<TurnEnd> {
    let ran = crate::limit_wait::CheckRequest {
        harness: Some(record.harness.clone()),
        provider: record.provider.clone(),
        model: record.model.clone(),
        account: record.account.as_ref().map(|account| account.id.clone()),
        ..Default::default()
    };
    let session_id = &record.session_id;
    let limit = crate::limit_wait::known_limit(deps, session_id, ran).await?;
    let failure = TurnFailure {
        code: crate::accounts::USAGE_LIMIT_CODE.into(),
        retryable: false,
        details: Some(TurnFailureDetails {
            usage_limit: true,
            window: limit.window,
            resets_at_ms: limit.resets_at_ms,
            account: record.account.as_ref().map(|account| account.id.clone()),
            ..Default::default()
        }),
    };
    let message = crate::accounts::KNOWN_LIMIT_MESSAGE.to_string();
    Some(TurnEnd::refused(message, failure, None))
}

/// The family a foreign turn resolves its account in: the one its harness
/// declares, Claude Code's for one that declares `accounts` (records of
/// before harness-hub W8 have only that), else none.
pub(crate) fn family_of(target: &ForeignTarget) -> Option<&str> {
    let declared = target.account_family.as_deref();
    declared.or(target.accounts.then_some(crate::accounts::PROVIDER))
}

/// The account a foreign turn runs on, and the end of one that cannot run.
async fn turn_account(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
) -> (Option<crate::accounts::TurnAccount>, Option<TurnEnd>) {
    use crate::accounts::Resolved;
    let Some(family) = family_of(target) else {
        return (None, None);
    };
    match crate::accounts::resolve_foreign(deps, session_id, family).await {
        Resolved::None => (None, None),
        Resolved::Account(account) => (Some(account), None),
        Resolved::Unknown(account) => {
            let failure = TurnFailure {
                code: crate::accounts::UNKNOWN_ACCOUNT_CODE.into(),
                retryable: false,
                details: Some(TurnFailureDetails {
                    account: Some(account.id.clone()),
                    ..Default::default()
                }),
            };
            let message = crate::accounts::unknown_account_message_in(family, &account.id);
            (
                Some(account),
                Some(TurnEnd::refused(message, failure, None)),
            )
        }
        Resolved::Unavailable(detail) => (None, Some(accounts_unavailable(detail, family))),
    }
}

fn accounts_unavailable(detail: String, family: &str) -> TurnEnd {
    let failure = TurnFailure {
        code: crate::accounts::ACCOUNTS_UNAVAILABLE_CODE.into(),
        retryable: true,
        details: None,
    };
    let message = crate::accounts::accounts_unavailable_message_in(family);
    TurnEnd::refused(message, failure, Some(detail))
}

/// Why a worker did not take a turn, and whether it was there to say so.
struct NotTaken {
    why: String,
    refused: bool,
}

/// The end of a turn that the worker did not take: its harness is away, or
/// answered with an error.
fn not_started(target: &ForeignTarget, NotTaken { why, refused }: NotTaken) -> TurnEnd {
    TurnEnd {
        status: TurnStatus::Failed,
        reason: Some(format!("{} did not start the turn: {why}", target.name)),
        result_error: None,
        error_notice: Some("harness_start_failed".into()),
        context: None,
        harness_ended: true,
        failure: None,
        phase: None,
        detail: None,
        // Even a timeout: the message sent twice beats a retry that types
        // "continue" into a session that never got it.
        undelivered: true,
        refused,
    }
}

/// The code of a message under a policy that asks, for a harness that holds
/// nobody to one.
pub(crate) const LIMITS_NOT_HELD: &str = "limits_not_held";

/// Whether `target`, as it was described, may get a message under `limits`: it
/// holds the conversation to them, or their sender knows that it does not.
fn may_run(target: &ForeignTarget, limits: Option<&FunctionPolicy>) -> bool {
    target.limits || limits.is_none_or(|limits| limits.unheld)
}

/// `target` as it describes itself, read again where it held nobody when the
/// registry last changed: the person may have taken away the rule that let it
/// past their limits.
async fn as_it_is(deps: &Deps, target: &ForeignTarget) -> Result<ForeignTarget, HarnessError> {
    use super::harnesses::{Route, resolve_route};
    let mut now = resolve_route(deps, Some(&target.harness), None).await?.0;
    if !matches!(&now, Route::Foreign(now) if now.limits) {
        deps.routes.forget();
        now = resolve_route(deps, Some(&target.harness), None).await?.0;
    }
    match now {
        Route::Foreign(now) => Ok(now),
        Route::Iii => Ok(target.clone()),
    }
}

/// Why `target` got no message, for the person who wrote it.
async fn not_held(deps: &Deps, target: &ForeignTarget) -> String {
    let mut can = vec!["iii".to_string()];
    can.extend(deps.routes.holding(&deps.functions().await));
    let last = can.pop().unwrap_or_default();
    let can = match can.is_empty() {
        true => last,
        false => format!("{} and {last}", can.join(", ")),
    };
    let name = &target.name;
    match &target.limits_detail {
        Some(why) => format!(
            "Nothing would hold {name} to this conversation's limits, so it didn't get the message. \
             {why} {can} can hold it to them."
        ),
        None => format!(
            "{name} can't hold this conversation to its limits: it would do what has to wait for your yes. \
             So it didn't get the message. {can} can."
        ),
    }
}

/// Refuses what would start a turn, or join one, that nothing holds to
/// `limits`.
pub(crate) async fn refuse_unheld(
    deps: &Deps,
    target: &ForeignTarget,
    limits: Option<&FunctionPolicy>,
) -> Result<(), HarnessError> {
    if may_run(target, limits) {
        return Ok(());
    }
    let target = &as_it_is(deps, target).await?;
    if may_run(target, limits) {
        return Ok(());
    }
    Err(HarnessError::rejected(
        LIMITS_NOT_HELD,
        not_held(deps, target).await,
        json!({
            "harness": target.harness,
            "to_send_all_the_same": "options.functions.unheld: true, where the person was told that nothing holds it",
        }),
    ))
}

/// The end of a turn that nobody is there to refuse: of a message that waited,
/// or a notification. By what the harness declares now, for its worker may have
/// been replaced since the turn before.
async fn unheld_end(
    deps: &Deps,
    target: &ForeignTarget,
    limits: Option<&FunctionPolicy>,
) -> Option<TurnEnd> {
    if may_run(target, limits) {
        return None;
    }
    match as_it_is(deps, target).await {
        Ok(now) if now.limits => None,
        Ok(now) => {
            let failure = TurnFailure {
                code: LIMITS_NOT_HELD.into(),
                retryable: true,
                details: None,
            };
            Some(TurnEnd::refused(not_held(deps, &now).await, failure, None))
        }
        Err(error) => {
            let why = error.to_string();
            let away = NotTaken {
                why,
                refused: false,
            };
            Some(not_started(target, away))
        }
    }
}

/// Per-process state of foreign turns.
#[derive(Clone, Default)]
pub struct ExtTurns {
    /// The Stop deadline of each session being stopped ([`stop_timer_id`]).
    pub stop_timers: crate::timer::OneShots,
    /// Since when (epoch ms) each namespace's turn function has been out of
    /// the registry.
    pub absent_since: Arc<Mutex<HashMap<String, i64>>>,
    /// When a worker last left it open whether it took the message, by entry id.
    unanswered: Arc<Mutex<HashMap<String, i64>>>,
}

/// How long a press can take to its turn.
const PRESS_KEPT_MS: i64 = 600_000;

impl ExtTurns {
    fn note_unanswered(&self, entry_id: &str, at: i64) {
        let mut unanswered = self.unanswered.lock().unwrap_or_else(|p| p.into_inner());
        unanswered.retain(|_, noted| at - *noted < PRESS_KEPT_MS);
        unanswered.insert(entry_id.to_string(), at);
    }

    /// Whether who asked for `row` at `asked_at` could not know yet that the agent may have
    /// it: a press in a second tab, say, while the first one's was on its way.
    pub(crate) fn asked_unknowing(&self, row: &QueuedMessage, asked_at: i64) -> bool {
        let unanswered = self.unanswered.lock().unwrap_or_else(|p| p.into_inner());
        row.held_for == Some(HeldFor::Unconfirmed)
            && (unanswered.get(&row.entry_id)).is_some_and(|noted| asked_at < *noted)
    }
}

/// The [`ExtTurns::stop_timers`] id of a session's Stop deadline.
pub(crate) fn stop_timer_id(session_id: &str) -> String {
    format!("ext-stop:{session_id}")
}

pub async fn get_record(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<ExtTurnRecord>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let value = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|e| HarnessError::State(format!("malformed {SCOPE} row {session_id}: {e}")))
}

pub async fn list_records(deps: &Deps) -> Result<Vec<ExtTurnRecord>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    let mut records = Vec::with_capacity(rows.len());
    let mut turns = Vec::with_capacity(rows.len());
    for row in rows.iter().filter(|row| !row.is_null()) {
        let session_id = row["session_id"].as_str().unwrap_or_default();
        let (record, turn) = read_row(session_id, row);
        records.extend(record);
        turns.push(turn);
    }
    conversations::all(&deps.iii, conversations::Kind::Foreign, turns.into_iter());
    Ok(records)
}

/// A stored row, `None` when it doesn't parse here, and what counts of it
/// for its account all the same.
fn read_row(session_id: &str, row: &Value) -> (Option<ExtTurnRecord>, conversations::Turn) {
    match ExtTurnRecord::deserialize(row) {
        Ok(record) => {
            let turn = conversations::Turn::from(&record);
            (Some(record), turn)
        }
        Err(error) => {
            tracing::warn!(session_id, %error, "skipping an unparseable {SCOPE} row");
            let kind = conversations::Kind::Foreign;
            let turn = conversations::Turn::unparsed(kind, session_id, row);
            (None, turn)
        }
    }
}

/// The stored record of a session, in what counts for its account.
pub(crate) async fn stored_turn(
    deps: &Deps,
    session_id: &str,
) -> Result<Option<conversations::Turn>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let row = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    Ok((!row.is_null()).then(|| read_row(session_id, &row).1))
}

/// Replace `before` with `after` only if the row still holds `before`
/// (`None` before: only if there is no row; `None` after: delete). Every
/// write of this scope goes through here: the public `state::set` and
/// `state::delete` cannot reach a claimed scope.
pub(crate) async fn swap_record(
    deps: &Deps,
    before: Option<&ExtTurnRecord>,
    after: Option<&ExtTurnRecord>,
) -> Result<bool, HarnessError> {
    let Some(session_id) = after.or(before).map(|r| r.session_id.clone()) else {
        return Ok(true);
    };
    let encode = |record: &ExtTurnRecord| {
        serde_json::to_value(record)
            .map_err(|e| HarnessError::State(format!("{SCOPE} serialize: {e}")))
    };
    let expected = before.map(encode).transpose()?;
    let value = after.map(encode).transpose()?.unwrap_or(Value::Null);
    let timeout = deps.cfg().await.session_timeout_ms;
    let swapped =
        crate::state::cas_value(&deps.iii, SCOPE, &session_id, expected, value, timeout).await;
    match (&swapped, after) {
        (Ok(None), Some(record)) => conversations::note(&deps.iii, record),
        (Ok(None), None) => {
            conversations::forget(&deps.iii, conversations::Kind::Foreign, &session_id);
        }
        // Someone else wrote it, and noted that.
        (Ok(Some(_)), _) => {}
        (Err(_), _) => {
            conversations::doubt(&deps.iii, conversations::Kind::Foreign, &session_id);
        }
    }
    Ok(swapped?.is_none())
}

/// `harness::send` for a harness another worker runs (6.3 steps 1 to 5).
/// Of the send's options only `thinking_level`, `require_existing_session`,
/// `metadata.fs_scope.root`, `system_prompt` where the harness declares
/// `instructions`, and a `functions` that asks the person apply; the rest
/// belong to iii's loop. `person`: a person wrote it.
#[allow(clippy::too_many_arguments)]
pub async fn send(
    deps: &Deps,
    req: SendRequest,
    target: ForeignTarget,
    stored: Option<StoredSession>,
    person: bool,
    written_at: Option<i64>,
    asked_by: Option<&str>,
    sender: Option<Sender>,
) -> Result<SendResponse, HarnessError> {
    let options = req.options.clone().unwrap_or_default();
    if options.require_existing_session && (req.session_id.is_none() || stored.is_none()) {
        return Err(HarnessError::InvalidRequest(
            "require_existing_session needs an existing session_id".into(),
        ));
    }
    if let (Some(id), Some(stored)) = (req.session_id.as_deref(), stored.as_ref()) {
        super::send::ensure_writable(&stored.metadata, id)?;
    }
    let cfg = deps.cfg().await;
    // Taken before the idempotency read, so a retried send waits for the
    // first one's answer instead of racing it.
    let mut guard = match req.session_id.as_deref() {
        Some(id) => Some(deps.locks.guard(id).await),
        None => None,
    };
    if let Some(key) = &req.idempotency_key
        && let Some(first) = known_send(deps, key, req.session_id.as_deref()).await?
    {
        super::send::validate_idempotency_session(&first, req.session_id.as_deref())?;
        let mut response = accepted(first.session_id, first.turn_id);
        response.deduplicated = Some(true);
        return Ok(response);
    }
    let voice = options.voice.as_ref();
    let voice = voice.and_then(|voice| voice.outside_side_chats());
    if let Some(id) = req.session_id.as_deref() {
        crate::side_chat::voice::refuse_waiting(deps, id, voice.as_ref())?;
    }
    let message = super::send::normalize_message(req.message)?;
    let root = |scope: Option<&Value>| {
        scope
            .and_then(|scope| scope.get(crate::types::turn::FS_SCOPE_ROOT_KEY))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let sent_root = root(
        options
            .metadata
            .as_ref()
            .and_then(|m| m.get(crate::types::turn::FS_SCOPE_KEY)),
    );
    // A client that sends no options (the CLI, the mobile app) still runs
    // the turn in the folder the session was opened in.
    let stored_root = || {
        root(
            stored
                .as_ref()
                .and_then(|s| s.metadata.get(crate::types::turn::FS_SCOPE_KEY)),
        )
    };
    let mut init = req.session.unwrap_or_default();
    let init_root = root(
        init.metadata
            .as_ref()
            .and_then(|m| m.get(crate::types::turn::FS_SCOPE_KEY)),
    );
    // Membership on send (D8) takes the default folder only for a session
    // this send creates, as an iii send does.
    let folder_known = sent_root.is_some() || init_root.is_some() || stored_root().is_some();
    // With no folder anywhere, the default an iii chat gets, so a new ADE
    // chat without a folder works on any harness.
    let cwd = sent_root
        .or(init_root)
        .or_else(stored_root)
        .or_else(|| cfg.resolved_default_filesystem_root());
    let mut opts = TurnOpts {
        model: req.model,
        provider: req.provider,
        thinking_level: options.thinking_level,
        cwd: cwd.clone(),
        parent_session_id: None,
        instructions: instructions(&target, options.system_prompt.as_deref())?,
        limits: options.functions.filter(FunctionPolicy::asks),
        person,
        carry_on: options.carry_on.unwrap_or_default(),
        news: false,
        carry_on_at: (options.carry_on.unwrap_or_default()).then(AgentMessage::now_ms),
        already_runs: from_own_worker(&target),
        asked_now: false,
    };
    // Before a session is made, or anything is written in one.
    let mut last = match req.session_id.as_deref() {
        Some(id) => get_record(deps, id).await?,
        None => None,
    };
    if !opts.already_runs {
        let kept = last.as_ref().and_then(|last| last.limits.as_ref());
        refuse_unheld(deps, &target, in_force(kept, opts.limits.as_ref())).await?;
    }
    // Stored with the session it creates, so a follow-up without options
    // runs in the same folder. `session::ensure` keeps an existing session's.
    // A scope the client sent keeps its keys: it only gains a missing root.
    if let Some(sent) = init
        .metadata
        .as_mut()
        .and_then(|m| m.get_mut(crate::types::turn::FS_SCOPE_KEY))
        .and_then(Value::as_object_mut)
    {
        if let Some(cwd) = &cwd {
            sent.entry(crate::types::turn::FS_SCOPE_ROOT_KEY)
                .or_insert_with(|| cwd.clone().into());
        }
    } else {
        let scope = cwd.as_deref().map(crate::types::turn::fs_scope_metadata);
        init.metadata = crate::subagent::session_metadata_with_scope(init.metadata, scope.as_ref());
    }
    let session = deps.session().await;
    let topology = deps.topology.lock().await;
    // The metadata the session holds now, for membership on send.
    let (session_id, known_metadata) = match req.session_id {
        Some(id) => {
            super::delete_session_tree::ensure_live(deps, &id).await?;
            // A send that requires an existing session never ensures it:
            // that would bring a deleted one back.
            if options.require_existing_session {
                // A switch may have moved the chat since the route was read;
                // the session lock taken above orders this read after it.
                let now = session.stored(&id).await?.ok_or_else(|| {
                    HarnessError::InvalidRequest(
                        "require_existing_session needs an existing session_id".into(),
                    )
                })?;
                super::harnesses::check_session_harness(
                    Some(&target.harness),
                    &id,
                    now.harness
                        .as_deref()
                        .filter(|h| !h.is_empty())
                        .unwrap_or(III),
                )?;
                (id, Some(now.metadata))
            } else {
                let ensured = session
                    .ensure(
                        &id,
                        &target.harness,
                        init.title.as_deref(),
                        init.metadata.as_ref(),
                        init.kind.as_deref(),
                    )
                    .await?;
                // session-manager applies `harness` only when it creates the
                // session: one another client ensured first keeps its own.
                super::harnesses::check_session_harness(
                    Some(&target.harness),
                    &id,
                    ensured.stored_harness.as_deref().unwrap_or(III),
                )?;
                (id, Some(ensured.metadata))
            }
        }
        None => {
            let id = session
                .create(
                    &target.harness,
                    init.title.as_deref(),
                    init.metadata.as_ref(),
                    init.kind.as_deref(),
                )
                .await?;
            (
                id,
                init.metadata.as_ref().and_then(Value::as_object).cloned(),
            )
        }
    };
    drop(topology);
    if guard.is_none() {
        guard = Some(deps.locks.guard(&session_id).await);
    }
    // As for an iii turn: one that an agent opens counts with its own.
    if last.is_none()
        && let Some(asked_by) = asked_by
    {
        crate::private_form::opened(deps, &session_id, asked_by).await?;
    }
    // Membership on send (D8), as for an iii turn: a conversation without
    // `project_id` whose working folder belongs to a project joins it before
    // its turn starts, so the turn's account and skip_permissions follow that
    // project. `"none"` (kept out on purpose) is never stamped.
    let stamp_root = cwd.as_deref().filter(|_| folder_known || stored.is_none());
    super::projects::stamp_on_send(
        deps,
        &session,
        &session_id,
        known_metadata.as_ref(),
        stamp_root,
    )
    .await;
    let keyed_entry = req.idempotency_key.as_deref().map(ids::idem_user_entry_id);
    // Only a turn that ran before this send takes it in: one `wait_behind`
    // starts now carries a refused message of its own first.
    let was_running = last
        .as_ref()
        .is_some_and(|r| r.status == TurnStatus::Running);
    // A refused message goes again first, under what this one brings.
    if let Some(record) = last.as_mut().filter(|record| holds_queue(record)) {
        keep_now(deps, record, &mut opts).await?;
    }
    // Sent before a Stop that held the queue: it joins it, whether a turn
    // runs or not. One the Stop did not name has to have come while the turn ran, as
    // in iii's own loop (`send::try_enqueue`).
    let ended_at = last.as_ref().and_then(|last| last.ended_at);
    let ran_then =
        was_running || ended_at.is_some_and(|ended| written_at.is_some_and(|came| came < ended));
    let own_worker = from_own_worker(&target);
    let expected_held = |session_id: &str| {
        let id = keyed_entry.as_deref().filter(|_| options.hold_on_restart);
        id.is_some_and(|id| deps.expected_held.has(session_id, id))
            || (ran_then && !own_worker && deps.expected_held.came_before(session_id, written_at))
    };
    let arrives_held = last.is_some() && expected_held(&session_id);
    // Only what a person sends may try the limit; a command and an answer to a
    // card are theirs too.
    let persons = written_at.is_some()
        || crate::compaction::parse_message(&message).is_some()
        || keyed_entry
            .as_deref()
            .is_some_and(crate::ask_store::is_ask_delivery);
    // Words said aloud want their answer now or never.
    let at_limit = !arrives_held
        && !own_worker
        && !persons
        && options.voice.is_none()
        && waits_for_limit(deps, last.as_ref()).await?;
    // The person's own words, typed: what was held goes on with them.
    let typed_at = written_at.filter(|_| options.voice.is_none());
    let behind_held = match last.as_ref().filter(|_| typed_at.is_some() && !own_worker) {
        Some(record) => goes_behind_held(deps, record, &message).await,
        None => false,
    };
    let behind_alone = !own_worker && is_behind_alone(deps, last.as_ref()).await?;
    let shows_held = written_at.is_some() && voice.is_none() && options.hold_on_restart;
    // The same send came before, and the harness died while the agent got it.
    let offered_before = match keyed_entry
        .as_ref()
        .filter(|_| shows_held && last.is_some())
    {
        Some(id) => {
            let id = std::slice::from_ref(id);
            !(crate::steered::given(deps, &session_id, id).await?).is_empty()
        }
        None => false,
    };
    let behind = match &last {
        Some(record)
            if arrives_held || at_limit || behind_held || behind_alone || offered_before =>
        {
            Some(record.turn_id.clone())
        }
        _ => {
            let brings = match opts.carry_on {
                true => Brings::Send,
                false => Brings::Person,
            };
            wait_behind(deps, &target, &session_id, &mut last, brings).await?
        }
    };
    // The conversation gets its first limits with this message: the turn that
    // runs began without them, so the message waits for one that has them.
    let mut limits_begin = false;
    if behind.is_some()
        && let Some(record) = last.as_mut()
    {
        let had = record.limits.is_some();
        keep_now(deps, record, &mut opts).await?;
        limits_begin = !had && record.limits.is_some();
        // The refused message failed again before it had what this one asks for: it
        // goes first, so this one gets its answer only if that is carried on.
        if opts.carry_on && record.status == TurnStatus::Failed {
            Box::pin(crate::limit_wait::foreign_turn_ended(deps, record)).await;
        }
    }
    // The agent can have it, and nobody knows. It waits for the person then, in a client
    // that shows such a message: sent again by itself, the agent could get it twice.
    let mut unconfirmed = offered_before;
    // The worker can know it by this: it waits in the queue under the same id.
    let mut offered_as = None;
    let steered = match last.as_ref().filter(|r| {
        was_running
            && !arrives_held
            && !offered_before
            && !options.after_turn
            && !limits_begin
            && behind.as_ref() == Some(&r.turn_id)
    }) {
        Some(record) => {
            let entry_id = keyed_entry
                .clone()
                .unwrap_or_else(|| format!("e_{}", uuid::Uuid::new_v4().simple()));
            let offered = match from_own_worker(&target) {
                true => Ok(Offer::Refused),
                false => {
                    let marks = Marks {
                        sender: sender.as_ref(),
                        ..Marks::default()
                    };
                    steer_locked(deps, record, &message, &entry_id, person, marks, written_at).await
                }
            };
            match offered {
                Ok(Offer::Taken) => Some(entry_id),
                Ok(Offer::Unanswered) => {
                    unconfirmed = shows_held;
                    offered_as = Some(entry_id);
                    None
                }
                Ok(Offer::Refused) => None,
                // The worker took it, and the chat could not write it down.
                Err(Offered::NotWritten(error)) if shows_held => {
                    tracing::warn!(%session_id, %error, "the agent has a message the chat could not take: it is held");
                    unconfirmed = true;
                    offered_as = Some(entry_id);
                    None
                }
                Err(Offered::NotWritten(error) | Offered::NotOffered(error)) => return Err(error),
            }
        }
        None => None,
    };
    let (response, entry_id) = match (behind, steered) {
        (Some(live_turn_id), Some(entry_id)) => {
            let mut response = accepted(session_id.clone(), live_turn_id);
            response.merged = Some(true);
            (response, entry_id)
        }
        (Some(live_turn_id), None) => {
            let given = keyed_entry.clone().or(offered_as);
            let id = given.clone().unwrap_or_else(ids::new_queued_id);
            let entry_id = given.unwrap_or_else(|| ids::queued_entry_id(&id));
            // Before the new one is there: it would pass them if the turn ended in between.
            let released = match typed_at.filter(|_| !arrives_held && !unconfirmed) {
                Some(at) => release_before(deps, last.as_ref(), &message, at).await?,
                None => Vec::new(),
            };
            let answer = crate::stands_alone::place_of_answer(
                deps,
                &session_id,
                Some(&entry_id),
                typed_at.is_some() && !options.after_turn,
            )
            .await;
            // It waits behind a message that is handed over once more.
            let place = if answer.is_none()
                && persons
                && !was_running
                && !arrives_held
                && !behind_held
                && !behind_alone
            {
                crate::held_queue::ahead_of_the_limit(deps, &session_id).await?
            } else {
                answer
            };
            // Words said aloud are given back below, not held.
            let held =
                unconfirmed || arrives_held && !crate::side_chat::voice::returnable(voice.as_ref());
            let row = QueuedMessage {
                alone: None,
                after_turn: options.after_turn && was_running,
                model_follows: options.model_follows,
                picks: None,
                id,
                session_id: session_id.clone(),
                message,
                entry_id,
                origin: own_worker.then(|| json!({ OWN_WORKER: true })),
                sender,
                channel: Some(DeliveryChannel::Direct),
                written_at,
                turn_opts: Some(opts),
                voice,
                hold_on_restart: options.hold_on_restart,
                held: held || at_limit,
                held_for: if unconfirmed {
                    Some(HeldFor::Unconfirmed)
                } else if at_limit {
                    Some(HeldFor::Limit)
                } else {
                    held.then_some(HeldFor::Stop)
                },
                editors: Vec::new(),
                carry_on: false,
                carry_on_at: None,
                queued_at: place.unwrap_or_else(AgentMessage::now_ms),
            };
            let timeout = cfg.session_timeout_ms;
            if let Err(error) = crate::state::enqueue_message(&deps.iii, &row, timeout).await {
                crate::held_queue::hold_again(deps, released).await;
                return Err(error);
            }
            // "Don't wait" needs no lock, so it can have come meanwhile: then it
            // is paused. Or the message ahead of it was refused once more.
            // The person's own that goes behind a fresh session is tried at once.
            let own_try = behind_held || behind_alone;
            if at_limit || (!own_try && waits_for_limit(deps, last.as_ref()).await?) {
                crate::limit_wait::queue::hold(deps, &session_id).await;
            }
            // The Stop may have come while the row was written.
            let idle = behind_held || behind_alone;
            let stopped = expected_held(&session_id)
                || (idle
                    && deps
                        .cancels
                        .stopped_since(&session_id, written_at)
                        .is_some());
            let mut together = released;
            together.push(row.clone());
            deps.events
                .emit_queued(&session_id, &row.entry_id, row.queued_at)
                .await;
            if held {
                // It waits for the person, with the rest.
            } else if arrives_held || stopped {
                crate::held_queue::hold_again(deps, together).await;
            } else if behind_held {
                if let Err(error) = start_idle(deps, &session_id, written_at).await {
                    tracing::warn!(%session_id, %error, "could not go on with the held messages");
                    crate::held_queue::hold_again(deps, together).await;
                }
            } else if behind_alone {
                crate::stands_alone::go_on_later(deps, &session_id, true);
            }
            // It began to wait while the row was written, as in an iii turn.
            if crate::side_chat::voice::refuse_waiting(deps, &session_id, row.voice.as_ref())
                .is_err()
            {
                crate::side_chat::voice::give_back(deps, &session_id).await;
            }
            let mut response = accepted(session_id.clone(), live_turn_id);
            response.queued = Some(true);
            (response, row.entry_id)
        }
        (None, _) => {
            let entry_id = keyed_entry
                .clone()
                .unwrap_or_else(|| format!("e_{}", uuid::Uuid::new_v4().simple()));
            let turn_id = start_turn_locked(
                deps,
                &target,
                &session_id,
                message,
                entry_id.clone(),
                opts,
                Marks {
                    origin: None,
                    sender: sender.as_ref(),
                    at_once: false,
                },
            )
            .await?;
            (accepted(session_id.clone(), turn_id), entry_id)
        }
    };
    if let Some(key) = &req.idempotency_key {
        let first = IdemRecord {
            session_id,
            turn_id: response.turn_id.clone(),
            entry_id,
            ts: AgentMessage::now_ms(),
            person: false,
        };
        let _ = crate::state::put_idem(&deps.iii, key, &first, cfg.session_timeout_ms).await;
    }
    drop(guard);
    Ok(response)
}

/// Whether a message that stands alone is about to go on in the idle session of `last`:
/// what comes now waits behind it.
async fn is_behind_alone(deps: &Deps, last: Option<&ExtTurnRecord>) -> Result<bool, HarnessError> {
    let idle = last.filter(|r| r.status != TurnStatus::Running && !holds_queue(r));
    match idle {
        Some(record) => crate::stands_alone::waits(deps, &record.session_id).await,
        None => Ok(false),
    }
}

/// Release what goes on with the person's `message`, written at `at`, which is about to
/// wait in the queue of `last`'s session: all that is held when a turn runs or holds the
/// queue, or when one of the queue stands alone. Else the message starts at once, and what
/// is held follows it ([`crate::held_queue::follow`]).
async fn release_before(
    deps: &Deps,
    last: Option<&ExtTurnRecord>,
    message: &AgentMessage,
    at: i64,
) -> Result<Vec<QueuedMessage>, HarnessError> {
    let (Some(last), AgentMessage::User(user)) = (last, message) else {
        return Ok(Vec::new());
    };
    let session_id = last.session_id.as_str();
    let text = crate::types::content::ContentBlock::join_text(&user.content);
    if crate::held_queue::going_along(deps, session_id, &text)
        .await
        .is_empty()
    {
        return Ok(Vec::new());
    }
    let waits = last.status == TurnStatus::Running || holds_queue(last);
    if !waits && !crate::stands_alone::is_among(deps, session_id).await {
        return Ok(Vec::new());
    }
    crate::held_queue::release_before(deps, session_id, at, None).await
}

/// Whether the person's `message` in the idle session of `last` belongs behind what is
/// held there: so when one of the queue stands alone, as in iii's own loop.
async fn goes_behind_held(deps: &Deps, last: &ExtTurnRecord, message: &AgentMessage) -> bool {
    let AgentMessage::User(user) = message else {
        return false;
    };
    // A failed one that keeps its message goes first ([`wait_behind`]).
    if last.status == TurnStatus::Running || holds_queue(last) {
        return false;
    }
    let text = crate::types::content::ContentBlock::join_text(&user.content);
    let held = crate::held_queue::going_along(deps, &last.session_id, &text).await;
    !held.is_empty() && crate::stands_alone::is_among(deps, &last.session_id).await
}

/// The longest `instructions` a turn carries: they are an argument of the
/// agent's command line.
const INSTRUCTIONS_MAX: usize = 32 * 1024;

/// A send's system prompt, for a harness that gives it to its agent.
fn instructions(
    target: &ForeignTarget,
    system_prompt: Option<&str>,
) -> Result<Option<String>, HarnessError> {
    let text = system_prompt.map(str::trim).filter(|text| !text.is_empty());
    let Some(text) = text.filter(|_| target.instructions) else {
        return Ok(None);
    };
    if text.len() > INSTRUCTIONS_MAX {
        return Err(HarnessError::rejected(
            "instructions_too_long",
            format!(
                "{} takes at most {} KB of instructions (options.system_prompt), and these are {} KB.",
                target.name,
                INSTRUCTIONS_MAX / 1024,
                text.len().div_ceil(1024)
            ),
            json!({ "harness": target.harness, "max_bytes": INSTRUCTIONS_MAX }),
        ));
    }
    Ok(Some(text.to_string()))
}

/// What a send that starts no turn of its own brings for the conversation:
/// it holds from now on, for the running turn and for every message that
/// waits before it. `opts` is left without it, so that a message which waits
/// brings nothing older back when its turn comes.
async fn keep_now(
    deps: &Deps,
    record: &mut ExtTurnRecord,
    opts: &mut TurnOpts,
) -> Result<(), HarnessError> {
    let mut next = record.clone();
    if let Some(instructions) = opts.instructions.take() {
        next.instructions = Some(instructions);
    }
    let limits = opts.limits.take();
    next.limits = in_force(record.limits.as_ref(), limits.as_ref()).cloned();
    next.limits_came_late |= record.limits.is_none() && next.limits.is_some();
    next.news &= !opts.carry_on;
    next.carry_on |= opts.carry_on;
    next.carry_on_at = next.carry_on_at.max(opts.carry_on_at);
    if next == *record {
        return Ok(());
    }
    if !swap_record(deps, Some(record), Some(&next)).await? {
        return Err(HarnessError::State(format!(
            "the turn record of session {} changed while a message joined it",
            record.session_id
        )));
    }
    *record = next;
    Ok(())
}

/// A notification (from an observer, or a harness notice) for a session
/// another harness runs: queued behind its running turn, or behind a turn
/// that holds the queue ([`wait_behind`]), else a new turn in its worker with
/// the last turn's inputs. A fixed `entry_id` is one message: a repeat
/// already launched or queued runs nothing new.
pub(crate) async fn inject(
    deps: &Deps,
    session_id: &str,
    message: AgentMessage,
    entry_id: Option<&str>,
    marks: Marks<'_>,
) -> Result<super::send::StartOutcome, HarnessError> {
    let cfg = deps.cfg().await;
    let _guard = deps.locks.guard(session_id).await;
    let previous = get_record(deps, session_id).await?;
    let outcome = |turn_id: String, queued: bool, deduplicated: bool| super::send::StartOutcome {
        session_id: session_id.to_string(),
        turn_id,
        merged: false,
        queued,
        deduplicated,
        reasoning: None,
    };
    // Not the transcript: an entry appended before a failed launch never ran.
    if let Some(id) = entry_id
        && let Some(first) = launched(deps, session_id, id).await?
    {
        return Ok(outcome(first.turn_id, false, true));
    }
    // Told again while the first one is held: it waits on for the person. After a
    // switch to another harness there is no turn yet to name.
    if let Some(id) = entry_id
        && crate::state::is_queued_held(&deps.iii, session_id, id, cfg.session_timeout_ms).await?
    {
        let last = previous.map(|record| record.turn_id).unwrap_or_default();
        return Ok(outcome(last, true, false));
    }
    // Queued before the route is read: a worker that is briefly gone still
    // gets the message once its running turn ends.
    if let Some(live) = previous
        .as_ref()
        .filter(|record| record.status == TurnStatus::Running)
    {
        if marks.at_once
            && let Some(id) = entry_id
            && steer_injected(deps, session_id, live, &message, id, marks).await?
        {
            mark_launched(deps, session_id, id, &live.turn_id).await;
            return Ok(super::send::StartOutcome {
                merged: true,
                ..outcome(live.turn_id.clone(), false, false)
            });
        }
        queue_notification(deps, session_id, message, entry_id, marks, None).await?;
        return Ok(outcome(live.turn_id.clone(), true, false));
    }
    if let Some(last) = previous.as_ref()
        && waits_for_limit(deps, Some(last)).await?
    {
        let held_for = Some(HeldFor::Limit);
        queue_notification(deps, session_id, message, entry_id, marks, held_for).await?;
        // Paused, should "Don't wait" have come meanwhile: it needs no lock.
        crate::limit_wait::queue::hold(deps, session_id).await;
        return Ok(outcome(last.turn_id.clone(), true, false));
    }
    let (route, stored) = super::harnesses::resolve_route(deps, None, Some(session_id)).await?;
    let super::harnesses::Route::Foreign(target) = route else {
        return Err(HarnessError::State(format!(
            "session `{session_id}` is no longer run by another harness"
        )));
    };
    // A row a failed drain left behind would run this message a second time,
    // here or in the drain a held turn's restart below can run.
    if let Some(id) = entry_id {
        crate::state::delete_queued(&deps.iii, session_id, id, cfg.session_timeout_ms).await?;
    }
    let mut previous = previous;
    if is_behind_alone(deps, previous.as_ref()).await? {
        queue_notification(deps, session_id, message, entry_id, marks, None).await?;
        crate::stands_alone::go_on_later(deps, session_id, true);
        let last = previous.map(|record| record.turn_id).unwrap_or_default();
        return Ok(outcome(last, true, false));
    }
    if let Some(live_turn_id) =
        wait_behind(deps, &target, session_id, &mut previous, Brings::News).await?
    {
        queue_notification(deps, session_id, message, entry_id, marks, None).await?;
        return Ok(outcome(live_turn_id, true, false));
    }
    let keyed = entry_id.is_some();
    let entry_id = entry_id
        .map(str::to_string)
        .unwrap_or_else(|| format!("e_{}", uuid::Uuid::new_v4().simple()));
    let opts = previous.map(|record| record.opts()).unwrap_or_else(|| {
        let root = stored
            .as_ref()
            .and_then(|s| s.metadata.get(crate::types::turn::FS_SCOPE_KEY))
            .and_then(|scope| scope.get(crate::types::turn::FS_SCOPE_ROOT_KEY))
            .and_then(Value::as_str)
            .map(str::to_string);
        TurnOpts {
            cwd: root.or_else(|| cfg.resolved_default_filesystem_root()),
            ..Default::default()
        }
    });
    // Nobody sits in front of news.
    let mut opts = opts;
    if Box::pin(crate::limit_wait::may_wait(deps, session_id)).await {
        opts.carry_on_news(AgentMessage::now_ms());
    }
    let turn_id = start_turn_locked(
        deps,
        &target,
        session_id,
        message,
        entry_id.clone(),
        opts,
        marks,
    )
    .await?;
    if keyed {
        mark_launched(deps, session_id, &entry_id, &turn_id).await;
    }
    Ok(outcome(turn_id, false, false))
}

/// [`steer_locked`] for a message no person wrote. A turn that waits on a
/// card is left alone: only the person answers it.
async fn steer_injected(
    deps: &Deps,
    session_id: &str,
    live: &ExtTurnRecord,
    message: &AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
) -> Result<bool, HarnessError> {
    if crate::ask_store::waits_on_worker(deps, session_id, &live.namespace).await? {
        return Ok(false);
    }
    let route = super::harnesses::resolve_route(deps, None, Some(session_id)).await;
    let Ok((super::harnesses::Route::Foreign(target), _)) = route else {
        return Ok(false);
    };
    // Its agent may have it from before: it waits for that agent's word, or for the end.
    let id = [entry_id.to_string()];
    if from_own_worker(&target) || !(crate::steered::given(deps, session_id, &id).await?).is_empty()
    {
        return Ok(false);
    }
    match steer_locked(deps, live, message, entry_id, false, marks, None).await {
        Ok(Offer::Taken) => Ok(true),
        // Unanswered, it waits under the same id, and goes out of the queue when the agent
        // says that it has read it ([`confirmed`]).
        Ok(Offer::Refused | Offer::Unanswered) => Ok(false),
        // The agent that sent it sends it again when told it failed, and this one has it.
        Err(Offered::NotWritten(error)) => {
            tracing::warn!(session_id, entry_id, %error, "the agent has a message the chat could not take yet");
            append_later(deps, live, message, entry_id, marks);
            Ok(true)
        }
        Err(Offered::NotOffered(error)) => Err(error),
    }
}

/// Start the task of a sub-agent an iii agent runs in `target`
/// (`harness::spawn { harness }`, chat-harnesses H32): `opts.parent_session_id`
/// names the parent its end reports to. The spawn created the session, or
/// re-tasks it: a re-tasked one must have reported to that parent since its
/// first turn (a chat a person started is never taken over), and must not
/// wait on a card, which a message would answer (only the person answers a
/// card, H18). Behind a running turn the task is queued, never steered into
/// it. The task's entry is a spawn's (`e_spawn_…`, origin `{spawn: true}`).
/// The turn id answered is the one the task starts, or the running one it
/// waits behind.
pub(crate) async fn delegate(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    task: AgentMessage,
    opts: TurnOpts,
    reused: bool,
) -> Result<String, HarnessError> {
    let entry_id = ids::spawn_entry_id();
    let origin = json!({ "spawn": true });
    let _guard = deps.locks.guard(session_id).await;
    let mut last = get_record(deps, session_id).await?;
    if reused || last.is_some() {
        let parent = opts.parent_session_id.as_deref();
        if last.as_ref().and_then(|r| r.parent_session_id.as_deref()) != parent {
            return Err(HarnessError::rejected(
                "not_a_delegated_child",
                format!(
                    "Session {session_id} is not a sub-agent this session started in {}: a spawn \
                     re-tasks only its own sub-agent. Omit session_id to start a new one.",
                    target.name
                ),
                json!({ "session_id": session_id, "harness": target.harness }),
            ));
        }
        let open = crate::ask_store::open_count(deps, session_id).await?;
        if open > 0 {
            return Err(HarnessError::rejected(
                "child_waits_on_person",
                format!(
                    "{} in session {session_id} waits on the person's answer to {open} question(s); \
                     only the person answers them. Its end notifies you: spawn into it again after that.",
                    target.name
                ),
                json!({ "session_id": session_id, "harness": target.harness, "open_asks": open }),
            ));
        }
    }
    if waits_for_limit(deps, last.as_ref()).await? {
        return Err(crate::limit_wait::queue::refuse_task(session_id));
    }
    if let Some(live_turn_id) =
        wait_behind(deps, target, session_id, &mut last, Brings::News).await?
    {
        let timeout = deps.cfg().await.session_timeout_ms;
        let row = QueuedMessage {
            alone: None,
            after_turn: false,
            model_follows: false,
            picks: None,
            id: ids::new_queued_id(),
            session_id: session_id.to_string(),
            message: task,
            entry_id,
            origin: Some(origin),
            sender: None,
            channel: Some(DeliveryChannel::InvokedAgent),
            written_at: None,
            turn_opts: Some(opts),
            voice: None,
            carry_on: false,
            carry_on_at: None,
            queued_at: AgentMessage::now_ms(),
            hold_on_restart: false,
            held: false,
            held_for: None,
            editors: Vec::new(),
        };
        crate::state::enqueue_message(&deps.iii, &row, timeout).await?;
        deps.events
            .emit_queued(session_id, &row.entry_id, row.queued_at)
            .await;
        return Ok(live_turn_id);
    }
    start_turn_locked(
        deps,
        target,
        session_id,
        task,
        entry_id,
        opts,
        Marks {
            origin: Some(&origin),
            sender: None,
            at_once: false,
        },
    )
    .await
}

/// Whether the session waits for its usage limit since its turn `last`: what
/// no person sent waits along. The caller holds the session lock.
async fn waits_for_limit(deps: &Deps, last: Option<&ExtTurnRecord>) -> Result<bool, HarnessError> {
    let Some(last) = last.filter(|record| record.status == TurnStatus::Failed) else {
        return Ok(false);
    };
    crate::limit_wait::queue::waits_since(deps, &last.session_id, &last.turn_id).await
}

/// Park a notification in the session's queue, behind the turn it waits for.
async fn queue_notification(
    deps: &Deps,
    session_id: &str,
    message: AgentMessage,
    entry_id: Option<&str>,
    marks: Marks<'_>,
    held_for: Option<HeldFor>,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    // Keyed by the entry id, as iii's queue is: a repeat replaces its row.
    let id = entry_id
        .map(str::to_string)
        .unwrap_or_else(ids::new_queued_id);
    let entry_id = entry_id
        .map(str::to_string)
        .unwrap_or_else(|| ids::queued_entry_id(&id));
    let row = QueuedMessage {
        alone: None,
        after_turn: false,
        model_follows: false,
        picks: None,
        id,
        session_id: session_id.to_string(),
        message,
        entry_id,
        origin: marks.origin.cloned(),
        sender: marks.sender.cloned(),
        channel: Some(DeliveryChannel::Notification),
        written_at: None,
        turn_opts: None,
        voice: None,
        carry_on: false,
        carry_on_at: None,
        queued_at: AgentMessage::now_ms(),
        hold_on_restart: false,
        held: held_for.is_some(),
        held_for,
        editors: Vec::new(),
    };
    crate::state::enqueue_message(&deps.iii, &row, timeout).await?;
    deps.events
        .emit_queued(session_id, &row.entry_id, row.queued_at)
        .await;
    Ok(())
}

/// The earlier send with this key: as it was noted, else as the session's
/// turn runs it, when the harness died before noting it.
async fn known_send(
    deps: &Deps,
    key: &str,
    session_id: Option<&str>,
) -> Result<Option<IdemRecord>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let noted = crate::state::get_idem(&deps.iii, key, timeout).await?;
    let (None, Some(session_id)) = (&noted, session_id) else {
        return Ok(noted);
    };
    let entry_id = ids::idem_user_entry_id(key);
    let Some(turn) = get_record(deps, session_id).await? else {
        return Ok(None);
    };
    if let Some(send) = turn.taken().filter(|send| send.entry_id == entry_id) {
        return Ok(Some(send));
    }
    // It joined a running turn, whose worker has it.
    let joined = crate::steered::turn_of(deps, session_id, &entry_id).await?;
    Ok(joined.map(|turn_id| IdemRecord {
        session_id: session_id.to_string(),
        turn_id,
        entry_id,
        ts: turn.started_at,
        person: false,
    }))
}

/// The `harness_idem` key of a launched notification, apart from send keys.
fn launched_key(session_id: &str, entry_id: &str) -> String {
    format!("launched:{session_id}:{entry_id}")
}

/// What [`mark_launched`] noted of `entry_id`.
pub(crate) async fn launched(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
) -> Result<Option<IdemRecord>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::get_idem(&deps.iii, &launched_key(session_id, entry_id), timeout).await
}

/// Record that a notification's turn was launched, so a repeat of its entry
/// id runs nothing new. Best effort, as a send's idempotency record is.
pub(crate) async fn mark_launched(deps: &Deps, session_id: &str, entry_id: &str, turn_id: &str) {
    let record = IdemRecord {
        session_id: session_id.to_string(),
        turn_id: turn_id.to_string(),
        entry_id: entry_id.to_string(),
        ts: AgentMessage::now_ms(),
        person: false,
    };
    let key = launched_key(session_id, entry_id);
    let timeout = deps.cfg().await.session_timeout_ms;
    let _ = crate::state::put_idem(&deps.iii, &key, &record, timeout).await;
}

pub(super) fn accepted(session_id: String, turn_id: String) -> SendResponse {
    SendResponse {
        session_id,
        turn_id,
        accepted: true,
        merged: None,
        queued: None,
        deduplicated: None,
        reasoning: None,
        compaction: None,
        cleared: None,
    }
}

/// Offer a send to the running turn `record` (chat-harnesses H24): when its
/// harness declared `steer`, the turn is not being stopped, no message waits
/// in the queue before this one (held ones and those that wait for the turn's
/// end aside, unless one starts a fresh session), and the send is not the
/// harness's own worker's (work its agent already runs, see [`from_own_worker`]), the
/// worker's `<namespace>::harness::steer` gets the message and the entry id
/// it will have, as a turn gets them. `true` only when the worker took it:
/// the message is then appended now, after the worker's answer, so a refused
/// one never shows in the transcript ahead of its turn. A refusal leaves the message to the
/// queue, and so does no answer, where the caller decides whether it goes on by itself. The
/// caller holds the session lock, and keeps what the harness's own worker sent out of it
/// (work its agent already runs, see [`from_own_worker`]).
async fn steer_locked(
    deps: &Deps,
    record: &ExtTurnRecord,
    message: &AgentMessage,
    entry_id: &str,
    person: bool,
    marks: Marks<'_>,
    asked_at: Option<i64>,
) -> Result<Offer, Offered> {
    if !takes_messages(record) {
        return Ok(Offer::Refused);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let waiting = crate::state::list_queued(&deps.iii, &record.session_id, timeout)
        .await
        .map_err(Offered::NotOffered)?;
    let before = |row: &QueuedMessage| (!row.held && !row.after_turn) || row.alone.is_some();
    if waiting.iter().any(before) {
        return Ok(Offer::Refused);
    }
    // `offer` fails only once the worker has it.
    offer(deps, record, message, entry_id, marks, person, asked_at)
        .await
        .map_err(Offered::NotWritten)
}

/// Why a message is not in the running turn, when something failed.
enum Offered {
    /// Before the worker got it.
    NotOffered(HarnessError),
    /// The worker took it, and the chat could not write it down.
    NotWritten(HarnessError),
}

/// Whether the running turn `record` can take in a message: its harness declared `steer`, it
/// is not being stopped, and it knows the conversation's limits.
pub(crate) fn takes_messages(record: &ExtTurnRecord) -> bool {
    record.steer && !record.stopping && !record.limits_came_late
}

/// What became of a message offered to a running turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Offer {
    Taken,
    Refused,
    /// The worker did not answer: it can have the message all the same.
    Unanswered,
}

/// Hand `message` to `<namespace>::harness::steer` of the running turn `record`, and
/// append it once the worker took it. `person`: they wrote it. Not past a Stop since
/// `asked_at`, which waits for the lock. The caller holds the session
/// lock and has checked that the turn takes messages ([`takes_messages`]).
pub(crate) async fn offer(
    deps: &Deps,
    record: &ExtTurnRecord,
    message: &AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
    person: bool,
    asked_at: Option<i64>,
) -> Result<Offer, HarnessError> {
    let function_id = format!("{}{STEER_SUFFIX}", record.namespace);
    let mut payload = json!({
        "session_id": record.session_id,
        "turn_id": record.turn_id,
        "harness": record.harness,
        "user_entry_id": entry_id,
        // A worker that tells what became of it needs no notice of its own for that.
        "confirm_read": true,
    });
    let told = crate::sender_note::for_worker(message, marks.sender);
    let said = crate::said::put(deps, &record.session_id, &told, record.said, &mut payload).await;
    if person && record.limits.is_some() {
        payload["person"] = json!(true);
    }
    let (session_id, turn_id) = (record.session_id.as_str(), record.turn_id.as_str());
    let given = crate::steered::Given {
        message: message.clone(),
        origin: marks.origin.cloned(),
        sender: marks.sender.cloned(),
    };
    let before = match crate::steered::offered(deps, session_id, turn_id, entry_id, given).await {
        Ok(before) => before,
        // Then nobody would know after a crash that the agent may have it: it waits instead.
        Err(error) => {
            tracing::warn!(session_id, entry_id, %error, "a message waits, for it could not be noted that the agent gets it");
            return Ok(Offer::Refused);
        }
    };
    if deps.cancels.stopped_since(session_id, asked_at).is_some() {
        crate::steered::refused(deps, session_id, entry_id, before).await;
        return Ok(Offer::Refused);
    }
    let call = deps.iii.call(CallRequest {
        function_id: function_id.clone(),
        payload,
        action: None,
        timeout_ms: Some(STEER_TIMEOUT_MS),
    });
    let mut confirms_read = false;
    let taken = match tokio::time::timeout(Duration::from_millis(STEER_TIMEOUT_MS), call).await {
        Ok(Ok(answer)) if answer.get("accepted") == Some(&Value::Bool(true)) => {
            confirms_read = answer.get("confirms_read") == Some(&Value::Bool(true));
            Offer::Taken
        }
        Ok(Ok(_)) => Offer::Refused,
        Ok(Err(error)) => {
            tracing::warn!(session_id = %record.session_id, %function_id, %error, "steer failed; the message waits in the queue");
            // Nobody was there to take it.
            match crate::accounts_facade::is_absent(&function_id, &error) {
                true => Offer::Refused,
                false => Offer::Unanswered,
            }
        }
        Err(_) => {
            tracing::warn!(session_id = %record.session_id, %function_id, "steer did not answer; the message waits in the queue");
            Offer::Unanswered
        }
    };
    let left_open = || {
        let now = deps.cancels.tick(None);
        deps.ext_turns.note_unanswered(entry_id, now);
    };
    if taken != Offer::Taken {
        if taken == Offer::Refused {
            crate::steered::refused(deps, session_id, entry_id, before).await;
        } else {
            left_open();
        }
        return Ok(taken);
    }
    // The worker has it: an append that fails now fails the send, and the message reached
    // the agent without a transcript row. That it may have it is noted already.
    if let Err(error) = append_user(deps, session_id, message, entry_id, marks).await {
        left_open();
        return Err(error);
    }
    if said {
        crate::said::told(deps, &record.session_id).await;
    }
    crate::steered::taken(
        deps,
        &record.session_id,
        &record.turn_id,
        entry_id,
        confirms_read,
    )
    .await;
    tracing::info!(session_id = %record.session_id, turn_id = %record.turn_id, entry_id, "a send was taken into the running foreign turn");
    Ok(Offer::Taken)
}

/// Append `message` and start a turn with it in `target`'s worker; the
/// caller holds the session lock. A turn the worker did not take is
/// finalized as failed, and its id is still returned.
pub(crate) async fn start_turn_locked(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    message: AgentMessage,
    entry_id: String,
    opts: TurnOpts,
    marks: Marks<'_>,
) -> Result<String, HarnessError> {
    append_user(deps, session_id, &message, &entry_id, marks).await?;
    let message = Some((&message, entry_id.as_str(), marks.sender));
    let by = Trier::Person;
    let (turn_id, failed) = launch(deps, target, session_id, message, None, opts, by).await?;
    if let Some(end) = failed {
        finalize_locked(deps, session_id, &turn_id, end, false).await?;
    }
    Ok(turn_id)
}

async fn in_transcript(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
) -> Result<bool, HarnessError> {
    let session = deps.session().await;
    Ok(session.entry(session_id, entry_id).await?.is_some())
}

/// What a user message's entry says about it beside its words.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Marks<'a> {
    pub origin: Option<&'a Value>,
    /// The chat whose agent sent it ([`crate::calling_chat`]).
    pub sender: Option<&'a Sender>,
    /// A notification that a running turn is offered at once, as it is a
    /// person's message ([`steer_locked`]).
    pub at_once: bool,
}

async fn append_user(
    deps: &Deps,
    session_id: &str,
    message: &AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
) -> Result<(), HarnessError> {
    let _topology = deps.topology.lock().await;
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    deps.session()
        .await
        .append_from(
            session_id,
            message,
            Some(entry_id),
            None,
            marks.origin,
            marks.sender,
        )
        .await?;
    Ok(())
}

/// How long what the store would not take is left alone each time.
pub(crate) const AGAIN_SECS: [u64; 10] = [1, 2, 5, 10, 30, 60, 60, 60, 60, 60];

/// Write in the chat what its running turn took already, when the chat can be
/// written again. Nothing of it reaches the agent from here.
// ponytail: in-process, as the asks' retries; a restart before it is written
// leaves the chat without the entry, which the agent has read.
fn append_later(
    deps: &Deps,
    turn: &ExtTurnRecord,
    message: &AgentMessage,
    entry_id: &str,
    marks: Marks<'_>,
) {
    let (deps, message) = (deps.clone(), message.clone());
    let (session_id, turn_id) = (turn.session_id.clone(), turn.turn_id.clone());
    let entry_id = entry_id.to_string();
    let (origin, sender) = (marks.origin.cloned(), marks.sender.cloned());
    tokio::spawn(async move {
        let marks = Marks {
            origin: origin.as_ref(),
            sender: sender.as_ref(),
            at_once: true,
        };
        for wait in AGAIN_SECS {
            tokio::time::sleep(Duration::from_secs(wait)).await;
            match append_user(&deps, &session_id, &message, &entry_id, marks).await {
                Ok(()) => {
                    return crate::steered::taken(&deps, &session_id, &turn_id, &entry_id, false)
                        .await;
                }
                Err(error) => {
                    tracing::warn!(session_id, entry_id, %error, "a message its agent read is not in the chat yet");
                }
            }
        }
        tracing::error!(
            session_id,
            entry_id,
            "an agent read a message the chat does not show"
        );
    });
}

/// Write the running record, mark the session working, announce the turn
/// and hand it to the worker: with the user message and its entry id, or
/// none for a retry (`retry: true`). A harness that declares `accounts`
/// gets the turn's Claude Code account; the `claude-code` harness gets
/// `skip_permissions {on, source}` (claude-code-skip-permissions §3). A turn
/// the worker did not take, or that has no account it can run on, comes
/// back with how it ends. `waited` is the message's row in the queue: once the record is
/// there, the message is appended and the row goes. A launch that fails before that leaves
/// the row alone, and the message out of the chat.
async fn launch(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    message: Option<(&AgentMessage, &str, Option<&Sender>)>,
    waited: Option<(&QueuedMessage, crate::locks::LockGuard)>,
    opts: TurnOpts,
    by: Trier,
) -> Result<(String, Option<TurnEnd>), HarnessError> {
    let turn_id = ids::new_turn_id();
    let given = conversations::giving(&deps.iii);
    let (account, mut refused) = turn_account(deps, target, session_id).await;
    let previous = get_record(deps, session_id).await?;
    let mut opts = opts;
    if let Some(previous) = &previous {
        opts.keep(previous);
    }
    let user_entry_id = message
        .map(|(_, entry_id, _)| entry_id.to_string())
        .or_else(|| previous.as_ref().and_then(|p| p.user_entry_id.clone()));
    // Resolved when the turn starts, as its account is (D3); a turn refused
    // before its worker runs needs none.
    let skip_permissions = if target.harness == crate::skip_permissions::HARNESS
        && refused.is_none()
    {
        Some(
            crate::skip_permissions::resolve(deps, session_id, opts.parent_session_id.as_deref())
                .await,
        )
    } else {
        None
    };
    let record = ExtTurnRecord {
        session_id: session_id.to_string(),
        turn_id: turn_id.clone(),
        harness: target.harness.clone(),
        namespace: target.namespace.clone(),
        name: target.name.clone(),
        worker: target.worker.clone(),
        status: TurnStatus::Running,
        stopping: false,
        stopped_by: None,
        started_at: AgentMessage::now_ms(),
        last_report_at: None,
        // Until this turn reports its own, the meter shows the last one.
        context: previous.as_ref().and_then(|p| p.context),
        model: opts.model.clone(),
        provider: opts.provider.clone(),
        thinking_level: opts.thinking_level,
        cwd: opts.cwd.clone(),
        reason: None,
        result_error: None,
        accounts: target.accounts,
        // Claude Code's stays `accounts`, as every record before.
        account_family: family_of(target)
            .filter(|family| *family != crate::accounts::PROVIDER)
            .map(str::to_string),
        retry: target.retry,
        steer: target.steer,
        limits_came_late: false,
        said: target.said,
        account: account.clone(),
        skip_permissions,
        failure: None,
        // Until the worker takes the turn; its end decides whether it stays.
        undelivered_entry_id: message.map(|(_, entry_id, _)| entry_id.to_string()),
        parent_session_id: opts.parent_session_id.clone(),
        user_entry_id,
        ended_at: None,
        error_notice: None,
        instructions: opts.instructions.clone(),
        limits: opts.limits.clone(),
        person: opts.person,
        unheld_since: None,
        carry_on: opts.carry_on,
        news: opts.news,
        carry_on_at: opts.carry_on_at,
        refused: false,
    };
    if refused.is_none() && !opts.already_runs {
        refused = unheld_end(deps, target, opts.limits.as_ref()).await;
    }
    if by == Trier::Harness && refused.is_none() {
        Box::pin(crate::limit_wait::may_start_on(
            deps,
            session_id,
            record.account.as_ref(),
        ))
        .await?;
    }
    Box::pin(crate::limit_wait::starting(deps, session_id, by)).await?;
    if refused.is_none() && opts.carry_on && target.retry && !opts.already_runs && !opts.asked_now {
        refused = Box::pin(at_known_limit(deps, &record)).await;
    }
    if let Some(send) = previous.as_ref().and_then(ExtTurnRecord::taken) {
        let timeout = deps.cfg().await.session_timeout_ms;
        crate::state::note_sends(&deps.iii, &[send], timeout).await;
    }
    let started = match swap_record(deps, previous.as_ref(), Some(&record)).await {
        Ok(swapped) => swapped,
        // The write may have landed, and only its answer was lost.
        Err(error) => match get_record(deps, session_id).await {
            Ok(Some(stored)) if stored.turn_id == turn_id => true,
            _ => {
                end_unstarted_later(deps, target, session_id, &turn_id);
                return Err(error);
            }
        },
    };
    if !started {
        return Err(HarnessError::State(format!(
            "the turn record of session {session_id} changed while a turn started"
        )));
    }
    if let Some((row, claim)) = waited {
        let marks = Marks {
            origin: row.origin.as_ref().filter(|_| !is_own_workers(row)),
            sender: row.sender.as_ref(),
            at_once: false,
        };
        if let Err(error) = append_user(deps, session_id, &row.message, &row.entry_id, marks).await
            // It may have landed, and only its answer was lost.
            && !in_transcript(deps, session_id, &row.entry_id).await.unwrap_or(false)
        {
            // Nobody but the wait for a limit heard of this turn yet.
            match swap_record(deps, Some(&record), previous.as_ref()).await {
                Ok(_) => Box::pin(crate::limit_wait::never_started(deps, session_id)).await,
                // Its end tells the wait, or that it never was there.
                Err(_) => end_unstarted_later(deps, target, session_id, &turn_id),
            }
            return Err(error);
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        let delete = || crate::state::delete_queued(&deps.iii, session_id, &row.id, timeout);
        // Not `?`: the turn is there. [`start_queued`] knows the message by it.
        if delete().await.is_err()
            && let Err(error) = delete().await
        {
            tracing::warn!(session_id, %error, "could not take a started message out of the queue");
        }
        drop(claim);
    }
    // Only Claude Code's folders are removed through the harness: another
    // family's owner refuses a removal while its CLI runs there.
    if refused.is_none()
        && let Some(account) = &account
        && account.family() == crate::accounts::PROVIDER
        && let Some(removal) = given.removal(&account.id)
    {
        let why = crate::accounts::being_removed(removal);
        refused = Some(accounts_unavailable(why.into(), account.family()));
    }
    let waiting = format!("waiting for {}", target.name);
    if let Err(error) = deps
        .session()
        .await
        .set_status(session_id, "working", Some(&waiting))
        .await
    {
        tracing::warn!(session_id, %error, "could not mark the foreign session working");
    }
    let preview = message.and_then(|(message, entry_id, _)| preview(message, entry_id));
    deps.events
        .emit_started(
            session_id,
            &turn_id,
            None,
            None,
            preview.as_deref(),
            message.map(|(_, entry_id, _)| entry_id),
            0,
            account.as_ref(),
        )
        .await;
    deps.kicks.ext_turns.notify_one();
    if refused.is_some() {
        return Ok((turn_id, refused));
    }
    let mut payload = json!({
        "session_id": session_id,
        "turn_id": turn_id,
        "harness": target.harness,
    });
    let mut said = false;
    match message {
        Some((message, entry_id, sender)) => {
            // Only the worker's copy says that another chat sent it.
            let told = crate::sender_note::for_worker(message, sender);
            said = crate::said::put(deps, session_id, &told, target.said, &mut payload).await;
            payload["user_entry_id"] = json!(entry_id);
        }
        None => payload["retry"] = json!(true),
    }
    if let Some(payload) = payload.as_object_mut() {
        payload.extend(opts.wire());
    }
    if let Some(account) = &account {
        payload["account"] = json!(account.public());
    }
    // Always there for `claude-code`, `on: false` included: the provider
    // tells "ask" from a harness without this feature (no key).
    if let Some(skip_permissions) = &skip_permissions {
        payload["skip_permissions"] = json!(skip_permissions);
        if let Some(auto) = crate::claude_auto_compact::resolve(deps, session_id).await {
            payload["auto_compact"] = json!(auto);
        }
    }
    let function_id = format!("{}{TURN_SUFFIX}", target.namespace);
    let failed = call_turn(deps, &function_id, payload)
        .await
        .err()
        .map(|error| not_started(target, error));
    if said && failed.is_none() {
        crate::said::told(deps, session_id).await;
    }
    Ok((turn_id, failed))
}

/// The first wait before [`end_unstarted_later`] looks; each next one doubles, up to
/// [`UNSTARTED_MAX`].
#[cfg(not(test))]
const UNSTARTED_FIRST: Duration = Duration::from_secs(1);
#[cfg(test)]
const UNSTARTED_FIRST: Duration = Duration::from_millis(100);
const UNSTARTED_MAX: Duration = Duration::from_secs(10);
/// So often it looks for a record that is not there: a write can land late.
const UNSTARTED_LOOKS: usize = 3;

/// The launch of `turn_id` failed, and nobody could tell whether its record is stored:
/// the write or its undoing can have landed with only the answer lost. No worker has that
/// turn, so nothing would ever end it. It ends as one that did not start once the store
/// answers, and what was queued behind it goes on.
// ponytail: in-process. After a harness that died here too, a Stop ends the turn.
fn end_unstarted_later(deps: &Deps, target: &ForeignTarget, session_id: &str, turn_id: &str) {
    let (deps, target) = (deps.clone(), target.clone());
    let (session_id, turn_id) = (session_id.to_string(), turn_id.to_string());
    tokio::spawn(async move {
        let mut wait = UNSTARTED_FIRST;
        let mut looks = 0;
        while looks < UNSTARTED_LOOKS {
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(UNSTARTED_MAX);
            match end_unstarted(&deps, &target, &session_id, &turn_id).await {
                Ok(true) => return,
                Ok(false) => looks += 1,
                Err(error) => {
                    tracing::warn!(%session_id, %turn_id, %error, "could not end a turn that no worker has; trying again");
                }
            }
        }
        // It was never stored, or taken back: nothing tries a usage limit by it.
        let _guard = deps.locks.guard(&session_id).await;
        let last = get_record(&deps, &session_id).await;
        if last.is_ok_and(|last| last.is_none_or(|last| last.status != TurnStatus::Running)) {
            Box::pin(crate::limit_wait::never_started(&deps, &session_id)).await;
        }
    });
}

/// One look of [`end_unstarted_later`]: `false` when the turn is not the session's
/// running one.
async fn end_unstarted(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    turn_id: &str,
) -> Result<bool, HarnessError> {
    let _guard = deps.locks.guard(session_id).await;
    let stored = get_record(deps, session_id).await?;
    if let Some(stored) = stored.filter(|stored| stored.turn_id == turn_id) {
        // The Stop's deadline ends it, and says what becomes of the queue.
        if stored.stopping || holds_queue(&stored) {
            return Ok(true);
        }
        // An earlier look ended it, and only the answer was lost: the queue still waits.
        if stored.status == TurnStatus::Failed {
            // Nor did a wait for a limit hear of it, which the queue waits along with.
            Box::pin(crate::limit_wait::foreign_turn_ended(deps, &stored)).await;
            let queued = waiting(deps, session_id).await?;
            if queued.is_empty() {
                say_over(deps, &stored).await;
            } else {
                start_or_hold(deps, &stored, queued, false).await?;
            }
            return Ok(true);
        }
    }
    let not_saved = NotTaken {
        why: "it could not be saved".into(),
        refused: false,
    };
    let end = not_started(target, not_saved);
    finalize_locked(deps, session_id, turn_id, end, false).await
}

/// An error, a timeout or an answer without `accepted: true` means the
/// worker did not take the turn.
async fn call_turn(deps: &Deps, function_id: &str, payload: Value) -> Result<(), NotTaken> {
    let call = deps.iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload,
        action: None,
        timeout_ms: Some(TURN_START_TIMEOUT_MS),
    });
    let refused = |why: String| NotTaken { why, refused: true };
    let away = |why: String| NotTaken {
        why,
        refused: false,
    };
    match tokio::time::timeout(Duration::from_millis(TURN_START_TIMEOUT_MS), call).await {
        Err(_) => Err(away(format!(
            "it did not answer within {} s",
            TURN_START_TIMEOUT_MS / 1000
        ))),
        Ok(Err(error)) => Err(match is_the_workers_own(&error) {
            true => refused(error.to_string()),
            false => away(error.to_string()),
        }),
        Ok(Ok(answer)) if answer.get("accepted") == Some(&Value::Bool(true)) => Ok(()),
        Ok(Ok(answer)) => Err(refused(match answer["reason"].as_str() {
            Some(reason) => reason.to_string(),
            None => format!("it answered {answer}"),
        })),
    }
}

/// Whether a worker answered with `error`, and not the engine for one that is away or
/// went away.
fn is_the_workers_own(error: &iii_sdk::errors::Error) -> bool {
    let engines = [
        "function_not_found",
        "not_found",
        "invocation_stopped",
        "channel_send_failed",
        "timeout",
    ];
    match error {
        iii_sdk::errors::Error::Remote { code, .. } => !engines
            .iter()
            .any(|engines| code.eq_ignore_ascii_case(engines)),
        _ => false,
    }
}

pub const REPORT_ID: &str = "harness::turn::report";
/// The owning worker opens a question card for a foreign turn.
pub const ASK_OPEN_ID: &str = "harness::ask::open";
pub const REPORT_DESC: &str = "Internal: the owning harness worker reports a foreign turn's progress or \
end. `progress` keeps the context window; `completed` ends the turn once and starts the session's next \
queued message. A turn that is not the session's running one answers { ok: false, stale: true }: stop \
the agent and write nothing more for that turn.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    Progress,
    Completed,
}

/// How a `completed` report ends its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportStatus {
    Completed,
    Cancelled,
    Failed,
}

/// Who ended a turn that was cancelled without `harness::stop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoppedBy {
    /// Somebody stopped the agent itself, as in its own terminal.
    Person,
    /// The worker, to move the conversation to another account.
    Switch,
    /// The agent ended its turn by itself, and nobody asked it to.
    Agent,
    /// A newer worker's word counts as a person's.
    #[serde(other)]
    Other,
}

/// Why a turn failed, as the worker classified it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    AuthRequired,
    AgentExited,
    AgentStalled,
    WorkerRestarted,
    /// A newer worker's kind still settles the turn.
    #[serde(other)]
    Other,
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct TurnReportRequest {
    pub session_id: String,
    pub turn_id: String,
    pub kind: ReportKind,
    /// For `completed`; absent means `completed`.
    #[serde(default)]
    pub status: Option<ReportStatus>,
    /// For an end that `harness::stop` did not ask for, `cancelled` or `completed`: after
    /// `person` what waits is held. After `switch` and `agent` the queue goes on, and so
    /// it does when this is absent, as for a worker from before it.
    #[serde(default)]
    pub stopped_by: Option<StoppedBy>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub result_error: Option<String>,
    #[serde(default)]
    pub error_kind: Option<ErrorKind>,
    /// Tokens in the window, and the window.
    #[serde(default)]
    pub context: Option<ReportedContext>,
    /// For a `failed` end: its code and details, which `harness::status`
    /// answers as the turn's `failure` (a Claude Code usage limit is
    /// `llm.usage_limit` with `details {usage_limit, window?, resets_at_ms?,
    /// account?}`). The worker still writes the failure's message itself.
    #[serde(default)]
    pub failure: Option<TurnFailure>,
    /// For a `failed` or `cancelled` end: it came before the worker handed the
    /// turn's message to its agent, so `harness::retry` or `harness::resume`
    /// hands that message over again instead of `retry: true` (chat-harnesses H23).
    #[serde(default)]
    pub undelivered: bool,
    /// The `user_entry_id`s of messages taken into a turn that the agent has read by now, for a
    /// worker that answered `confirms_read: true` to `<namespace>::harness::steer`. Also taken
    /// from a report on a turn that is over.
    #[serde(default)]
    pub read: Vec<String>,
    /// The ones it took and could not hand to the agent after all. `read` counts over it.
    #[serde(default)]
    pub lost: Vec<String>,
    /// The account the turn runs on, when the worker put it on another than
    /// the turn's `account`: the family's built-in one, as the owner named
    /// no folder for it (harness-hub W8, D479). The record and
    /// `harness::status` then name it, as `source: "fallback"`.
    #[serde(default)]
    pub account: Option<RanOn>,
}

/// The account a worker ran a turn on instead of the turn's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
pub struct RanOn {
    /// The account id in the turn's family.
    pub id: String,
    /// Why, in words.
    #[serde(default)]
    pub why: Option<String>,
}

/// `record` with the account its worker says the turn ran on, when that is
/// another one of its family; `None` when nothing changes.
fn ran_on(deps: &Deps, record: &ExtTurnRecord, ran: Option<&RanOn>) -> Option<ExtTurnRecord> {
    let ran = ran?;
    let account = record.account.as_ref()?;
    if account.id == ran.id {
        return None;
    }
    let family = account.family.clone()?;
    let listed = deps.accounts_facade.last_listed(&family);
    let builtin = listed.and_then(|listed| listed.builtin);
    let name = builtin.and_then(|(id, name)| (id == ran.id).then_some(name));
    let why = ran.why.clone().filter(|why| !why.trim().is_empty());
    let mut next = record.clone();
    next.account = Some(crate::accounts::TurnAccount {
        id: ran.id.clone(),
        source: crate::accounts::AccountSource::Fallback,
        project_id: account.project_id.clone(),
        family: Some(family.clone()),
        name,
        why: why.or_else(|| Some(crate::accounts::fallback_why(&family))),
    });
    Some(next)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TurnReportResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    /// The session's running turn, when a report names another one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_turn_id: Option<String>,
}

impl TurnReportResponse {
    fn stale(live_turn_id: Option<String>) -> Self {
        Self {
            ok: false,
            stale: true,
            live_turn_id,
        }
    }
}

/// `harness::turn::report`. A stale answer tells the worker to stop the
/// agent, so a session that is gone answers stale too; only a session that
/// runs iii is refused.
pub async fn report(
    deps: &Deps,
    req: TurnReportRequest,
) -> Result<TurnReportResponse, HarnessError> {
    let session_id = req.session_id.as_str();
    let _guard = deps.locks.guard(session_id).await;
    let Some(record) = get_record(deps, session_id).await? else {
        refuse_iii_session(
            deps,
            session_id,
            "only a harness worker's own turns are reported here",
        )
        .await?;
        return Ok(TurnReportResponse::stale(None));
    };
    // The worker says it again after an error. Not with an end: a mark in the chat never
    // costs a turn that.
    let told = async {
        confirmed(deps, session_id, &req.turn_id, &req.read).await?;
        crate::steered::told(deps, session_id, &req.turn_id, &req.read, &req.lost).await
    };
    if let Err(error) = Box::pin(told).await {
        if matches!(req.kind, ReportKind::Progress) {
            return Err(error);
        }
        tracing::warn!(session_id, %error, "could not note what became of the messages sent into a turn");
    }
    let live = (record.status == TurnStatus::Running).then(|| record.turn_id.clone());
    if live.as_deref() != Some(req.turn_id.as_str()) {
        return Ok(TurnReportResponse::stale(live));
    }
    match req.kind {
        ReportKind::Progress => {
            let mut next = ran_on(deps, &record, req.account.as_ref()).unwrap_or(record.clone());
            next.last_report_at = Some(AgentMessage::now_ms());
            if req.context.is_some() {
                next.context = req.context;
            }
            if !swap_record(deps, Some(&record), Some(&next)).await? {
                return Err(HarnessError::State(format!(
                    "the turn record of session {session_id} changed during a progress report"
                )));
            }
            if req.context.is_some() {
                store_context(deps, &next).await;
            }
        }
        ReportKind::Completed => {
            let status = match req.status.unwrap_or(ReportStatus::Completed) {
                ReportStatus::Completed => TurnStatus::Completed,
                ReportStatus::Cancelled => TurnStatus::Cancelled,
                ReportStatus::Failed => TurnStatus::Failed,
            };
            if let Some(kind) = req.error_kind {
                tracing::info!(session_id, turn_id = %req.turn_id, ?kind, "foreign turn reported a failure");
            }
            // The account it ran on goes into the record the end settles.
            let mut next = ran_on(deps, &record, req.account.as_ref()).unwrap_or(record.clone());
            // As a Stop in iii, also after a turn that ended as any other because of the
            // person's no: its end holds the queue, or starts nothing of it.
            if status != TurnStatus::Failed
                && !record.stopping
                && matches!(req.stopped_by, Some(StoppedBy::Person | StoppedBy::Other))
            {
                let now = deps.cancels.tick(None);
                note_stop(deps, session_id, now, None);
                next.unheld_since = Some(now);
            }
            if next != record && !swap_record(deps, Some(&record), Some(&next)).await? {
                return Err(HarnessError::State(format!(
                    "the turn record of session {session_id} changed during its report"
                )));
            }
            if req.error_kind == Some(ErrorKind::WorkerRestarted) {
                hold_after_restart(deps, &record).await;
            }
            let signed_out = req.error_kind == Some(ErrorKind::AuthRequired);
            let failure = match req.failure {
                Some(mut own) => {
                    if signed_out && !crate::limit_wait::is_sign_in(&own.code) {
                        own.details.get_or_insert_with(Default::default).signed_out = true;
                    }
                    Some(own)
                }
                None => signed_out.then(|| TurnFailure {
                    code: "llm.auth_expired".into(),
                    retryable: false,
                    details: None,
                }),
            };
            // The worker wrote its own message for the end, so no notice here.
            let end = TurnEnd {
                status,
                reason: req.reason,
                result_error: req.result_error,
                error_notice: None,
                context: req.context,
                harness_ended: false,
                failure: failure.filter(|_| status == TurnStatus::Failed),
                phase: None,
                detail: None,
                undelivered: req.undelivered,
                refused: false,
            };
            if !finalize_locked(deps, session_id, &req.turn_id, end, true).await? {
                return Ok(TurnReportResponse::stale(None));
            }
        }
    }
    Ok(TurnReportResponse {
        ok: true,
        stale: false,
        live_turn_id: None,
    })
}

/// The agent has read these. One nobody knew that of ([`crate::steered::offered`]) is in the
/// chat now, as the agent got it, and does not wait in the queue any more, held or let go. It
/// cannot be edited meanwhile. The caller holds the session lock.
async fn confirmed(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    read: &[String],
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    for (entry_id, given) in crate::steered::given(deps, session_id, read).await? {
        // Written first: cut off in between, the worker says it again.
        let marks = Marks {
            origin: given.origin.as_ref(),
            sender: given.sender.as_ref(),
            at_once: false,
        };
        append_user(deps, session_id, &given.message, &entry_id, marks).await?;
        // Moved just now, it is looked at again, or the move would bring it back.
        loop {
            let rows = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
            let Some(row) = rows.into_iter().find(|row| row.entry_id == entry_id) else {
                break;
            };
            if crate::state::swap_queued(&deps.iii, &row, None, timeout).await? {
                break;
            }
        }
        crate::steered::confirmed(deps, session_id, turn_id, &entry_id).await?;
    }
    Ok(())
}

/// A worker's restart cut the turn: what the person queued was written for that moment,
/// so it waits for them, as when the harness itself starts again, unless the setting lets
/// it go on. The caller holds the session lock, and ends the turn next.
async fn hold_after_restart(deps: &Deps, cut: &ExtTurnRecord) {
    let session_id = cut.session_id.as_str();
    let held =
        crate::held_queue::after_restart::hold_behind_cut(deps, session_id, cut.started_at).await;
    if let Err(error) = held {
        tracing::warn!(session_id, %error, "could not hold the queue of a turn a restart cut");
    }
}

/// Refuse a session that runs in iii: a harness worker reaches only its own
/// sessions through these functions.
async fn refuse_iii_session(deps: &Deps, session_id: &str, what: &str) -> Result<(), HarnessError> {
    let stored = deps.session().await.stored(session_id).await?;
    if stored.is_some_and(|s| s.harness.as_deref().unwrap_or(III) == III) {
        return Err(HarnessError::rejected(
            "not_foreign_session",
            format!("Session {session_id} runs in the iii harness; {what}."),
            json!({ "session_id": session_id }),
        ));
    }
    Ok(())
}

pub const ASK_OPEN_DESC: &str = "Internal: the owning harness worker opens a question card for its \
running turn. The answer goes to <namespace>::harness::answer, never into a new turn; a card whose turn \
the harness ends without the worker is withdrawn. A turn that is not the session's running one is \
refused with stale_turn, unless it is the last one and another card of that worker waits in the session.";

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct AskOpenRequest {
    pub session_id: String,
    pub turn_id: String,
    /// The card's id, unique in the session.
    pub question_id: String,
    /// The question, plus at most one v2 object (`permission`, `trust` or
    /// `terminal`, each at most 16 KiB) the harness keeps as given. The
    /// limits this schema gives a question's `options` are a model's: here a
    /// question may have none (the person types the answer) or up to 12, and
    /// `free_text: false` makes it take only its options.
    pub request: crate::ask::CardRequest,
}

/// `harness::ask::open`: store a card for the session's running foreign
/// turn, answered through its namespace's `harness::answer`. A turn may end
/// on its card (the person's answer reaches the agent, which waits), and an
/// agent whose sub-agents ask for several things at once then asks for the
/// next with no turn running: while a card of its worker waits, the next one
/// goes to the session's last turn.
pub async fn ask_open(
    deps: &Deps,
    req: AskOpenRequest,
) -> Result<crate::ask::AskResponse, HarnessError> {
    req.request
        .validate()
        .map_err(HarnessError::InvalidRequest)?;
    // Also keeps the block-expiry notice, which is a send, off worker cards.
    if req.request.ask.expires_in_min.is_some() {
        return Err(HarnessError::InvalidRequest(
            "A harness worker's question cannot expire: its request ends with the turn".into(),
        ));
    }
    let session_id = req.session_id.as_str();
    // Held so the turn cannot end between the check and the store, which
    // would leave a card nobody withdraws.
    let _guard = deps.locks.guard(session_id).await;
    let last = get_record(deps, session_id)
        .await?
        .filter(|r| r.turn_id == req.turn_id);
    let record = match last {
        Some(r)
            if r.status == TurnStatus::Running
                || crate::ask_store::waits_on_worker(deps, session_id, &r.namespace).await? =>
        {
            Some(r)
        }
        _ => None,
    };
    let Some(record) = record else {
        refuse_iii_session(
            deps,
            session_id,
            "only a harness worker's own turns open cards here",
        )
        .await?;
        return Err(HarnessError::rejected(
            "stale_turn",
            format!(
                "Turn {} is not the running turn of session {session_id}, so its question cannot be shown.",
                req.turn_id
            ),
            json!({ "session_id": session_id, "turn_id": req.turn_id }),
        ));
    };
    let stored = crate::ask_store::accept_card(
        deps,
        session_id,
        &req.turn_id,
        &req.question_id,
        &req.request.ask,
        &req.request.card,
        Some(record.namespace.clone()),
    )
    .await?;
    // The question id had a card already: a retry of the same open answers
    // it again while it is open; anything else is refused, never echoed as
    // if it were shown.
    let ids = json!({ "session_id": session_id, "question_id": req.question_id });
    if !crate::ask_store::same_card(
        &stored,
        &req.turn_id,
        &req.request.ask,
        &req.request.card,
        Some(&record.namespace),
    ) {
        return Err(HarnessError::rejected(
            "ask.question_id_taken",
            format!(
                "Question {} of session {session_id} is another card already; open this one with a new question_id.",
                req.question_id
            ),
            ids,
        ));
    }
    if !stored.is_open() {
        return Err(HarnessError::rejected(
            "ask.question_closed",
            format!(
                "Question {} of session {session_id} is no longer open: it was answered, withdrawn or dismissed.",
                req.question_id
            ),
            ids,
        ));
    }
    Ok(crate::ask::AskResponse {
        status: crate::ask::AskStatus::AwaitingAnswer,
        question_id: req.question_id,
        session_id: req.session_id,
        turn_id: req.turn_id,
        questions: req.request.ask.questions,
        about: req.request.ask.about,
        expires_in_min: None,
        on_expiry: req.request.ask.on_expiry,
        card: req.request.card,
    })
}

/// End `turn_id` once, then start the next queued message, one per turn
/// (none while a refused turn holds the queue, see [`holds_queue`]).
/// `false` when the turn is not the session's running one. `in_report`: the
/// agent's worker waits for the answer to its report meanwhile, see
/// [`start_queued`]. The caller holds the session lock.
pub(crate) async fn finalize_locked(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    end: TurnEnd,
    in_report: bool,
) -> Result<bool, HarnessError> {
    let Some((finished, queued)) = settle(deps, session_id, turn_id, end).await? else {
        return Ok(false);
    };
    start_or_hold(deps, &finished, queued, in_report).await?;
    Ok(true)
}

/// Whether somebody sits in front of a message that waits: not news, and not one whose
/// send said that nobody does.
fn wants_an_answer_now(row: &QueuedMessage) -> bool {
    let nobody = row.turn_opts.as_ref().is_some_and(|opts| opts.carry_on);
    row.channel != Some(DeliveryChannel::Notification) && !nobody
}

/// [`start_queued`]. When nothing followed `last` though its end said so, that end is told
/// again. When the start fails, what the person wrote, or what stands alone, is held, so
/// that it has a Resume. A notice is told again, or goes on after the session's next turn.
async fn start_or_hold(
    deps: &Deps,
    last: &ExtTurnRecord,
    queued: Vec<QueuedMessage>,
    in_report: bool,
) -> Result<(), HarnessError> {
    let promised = !queued.is_empty();
    let mut written = queued.clone();
    written.retain(|row| row.written_at.is_some() || row.alone.is_some());
    match start_queued(deps, last, queued, in_report, None).await {
        Ok(false) if promised => say_over(deps, last).await,
        Ok(_) => {}
        Err(error) => {
            crate::held_queue::hold_again(deps, written).await;
            return Err(error);
        }
    }
    Ok(())
}

/// The queue goes on with a message that stands alone behind the ended turn `turn_id`,
/// once the agent's worker has the answer to its report: until then the turn is not over
/// for it, and it keeps its session. A crash meanwhile leaves the queue as one before it
/// does: held at the next start, or to the session's next message.
fn go_on_behind_report(deps: &Deps, session_id: &str, turn_id: &str) {
    let deps = deps.clone();
    let (session_id, turn_id) = (session_id.to_string(), turn_id.to_string());
    tokio::spawn(async move {
        let _guard = deps.locks.guard(&session_id).await;
        let gone_on = async {
            let last = get_record(&deps, &session_id).await?;
            let is_over = |last: &ExtTurnRecord| {
                last.turn_id == turn_id && last.status != TurnStatus::Running && !holds_queue(last)
            };
            // Something else went on with the queue meanwhile.
            let Some(last) = last.filter(is_over) else {
                return Ok(());
            };
            let queued = waiting(&deps, &session_id).await?;
            if !start_queued(&deps, &last, queued, false, None).await? {
                say_over(&deps, &last).await;
            }
            Ok::<(), HarnessError>(())
        };
        let Err(error) = gone_on.await else {
            return;
        };
        tracing::warn!(%session_id, %error, "could not go on with a queue behind an ended turn");
        if let Err(error) = hold_waiting(&deps, &session_id).await {
            tracing::warn!(%session_id, %error, "messages wait that nothing starts");
        }
    });
}

/// Nothing starts what waits in the session's queue: hold it, so that the person sees it
/// and has Resume. The turn before it is told as the last one.
pub(crate) async fn hold_waiting(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let last = get_record(deps, session_id).await?;
    // A turn that runs, or keeps its message for a retry, goes on with them at its end.
    let is_idle = |last: &ExtTurnRecord| last.status != TurnStatus::Running && !holds_queue(last);
    let Some(last) = last.filter(is_idle) else {
        return Ok(());
    };
    let held = async {
        match waiting(deps, session_id).await?.first() {
            Some(first) => crate::held_queue::hold_from(deps, first).await,
            None => Ok(()),
        }
    }
    .await;
    // Also when they could not be held: whoever waits for the end hears it.
    say_over(deps, &last).await;
    held
}

/// How `harness::on-turn-completed` names an end.
fn end_word(status: TurnStatus) -> &'static str {
    match status {
        TurnStatus::Completed => "completed",
        TurnStatus::Cancelled => "cancelled",
        _ => "failed",
    }
}

/// Nothing followed the ended turn `done` after all, though its end said so: only a
/// fresh session stood behind it. Its end is told again, as the last one.
async fn say_over(deps: &Deps, done: &ExtTurnRecord) {
    // The fresh session may have been refused, in a chat that still waits.
    let waits =
        crate::limit_wait::waiting_after(deps, &done.session_id, &done.turn_id, done.status).await;
    deps.events
        .emit_completed(
            &done.session_id,
            &done.turn_id,
            end_word(done.status),
            None,
            done.result_error.as_deref(),
            done.reason.as_deref(),
            None,
            None,
            true,
            None,
            // As in `settle`: an unreadable count is not "none".
            crate::ask_store::open_count(deps, &done.session_id)
                .await
                .unwrap_or(1),
            None,
            waits,
            done.stopped_by.as_ref(),
        )
        .await;
    crate::child_report::on_foreign_completed(deps, done, true);
}

/// The queue of an idle session goes on, for what the person wrote at `asked_at`: not past
/// a Stop since. The caller holds the session lock.
pub(crate) async fn start_idle(
    deps: &Deps,
    session_id: &str,
    asked_at: Option<i64>,
) -> Result<(), HarnessError> {
    let Some(last) = get_record(deps, session_id).await? else {
        return Ok(());
    };
    if last.status == TurnStatus::Running || holds_queue(&last) {
        return Ok(());
    }
    let queued = waiting(deps, session_id).await?;
    start_queued(deps, &last, queued, false, asked_at)
        .await
        .map(|_| ())
}

/// Start the first of `queued` in the harness of `last`, the session's ended
/// turn, after the fresh session it asks for ([`crate::stands_alone`]). `false` when no
/// turn started. `in_report`: the agent's worker waits for the answer to its report, so a
/// fresh session starts behind that. One from before a Stop is held instead; `asked_at` is
/// when the person asked for the start, for what has no stamp of its own. The caller holds
/// the session lock.
async fn start_queued(
    deps: &Deps,
    last: &ExtTurnRecord,
    mut queued: Vec<QueuedMessage>,
    in_report: bool,
    asked_at: Option<i64>,
) -> Result<bool, HarnessError> {
    let session_id = last.session_id.as_str();
    let target = last.target();
    let timeout = deps.cfg().await.session_timeout_ms;
    // Not one that `last` never handed over.
    let mut launched = last
        .user_entry_id
        .clone()
        .filter(|_| last.undelivered_entry_id.is_none());
    // A loop, not a recursion through `start_turn_locked`: a start that
    // fails settles here and the next message goes on.
    let mut started = false;
    let mut ended = last.turn_id.clone();
    while !queued.is_empty() {
        let row = queued.remove(0);
        // Its turn was there, and only the row could not go.
        if launched.as_ref() == Some(&row.entry_id)
            && in_transcript(deps, session_id, &row.entry_id).await?
        {
            crate::state::delete_queued(&deps.iii, session_id, &row.id, timeout).await?;
            continue;
        }
        let stopped_at = deps
            .cancels
            .stopped_since(session_id, row.written_at.or(asked_at));
        if let Some(stopped_at) = stopped_at.filter(|_| !is_own_workers(&row)) {
            crate::held_queue::hold_all(deps, session_id, stopped_at).await?;
            queued = waiting(deps, session_id).await?;
            continue;
        }
        if row.alone.is_some() {
            if in_report {
                go_on_behind_report(deps, session_id, &ended);
                return Ok(true);
            }
            crate::stands_alone::begin(deps, Some(&target), &row).await?;
            // Without its mark, gone, or held with the rest.
            queued = waiting(deps, session_id).await?;
            continue;
        }
        // Nobody edits, holds or removes it from here until its turn is there.
        let Some(claim) = crate::state::claim_queued(&deps.iii, &row, timeout).await? else {
            queued = waiting(deps, session_id).await?;
            continue;
        };
        let mut opts = row.turn_opts.clone().unwrap_or_else(|| last.opts());
        opts.carry_on_at = row.carry_on_asked_at();
        // Nobody sits in front of news.
        if row.channel == Some(DeliveryChannel::Notification) {
            // Held at a known limit, it holds what waits behind it, and so it goes on for
            // the send that asked.
            if let Some(at) = queued
                .iter()
                .filter_map(QueuedMessage::carry_on_asked_at)
                .max()
            {
                (opts.carry_on, opts.news, opts.carry_on_at) = (true, false, Some(at));
            } else if Box::pin(crate::limit_wait::may_wait(deps, session_id)).await {
                opts.carry_on_news(row.queued_at);
            }
        }
        // Held, it would hold what somebody wrote after it too. And whoever let it go is
        // there.
        opts.asked_now = asked_at.is_some() || queued.iter().any(wants_an_answer_now);
        let (next, failed) = launch(
            deps,
            &target,
            session_id,
            Some((&row.message, &row.entry_id, row.sender.as_ref())),
            Some((&row, claim)),
            opts,
            Trier::Person,
        )
        .await?;
        if row.channel == Some(DeliveryChannel::Notification) {
            mark_launched(deps, session_id, &row.entry_id, &next).await;
        }
        started = true;
        launched = Some(row.entry_id);
        let Some(end) = failed else { break };
        queued = match settle(deps, session_id, &next, end).await? {
            Some((_, rows)) => rows,
            None => break,
        };
        ended = next;
    }
    Ok(started)
}

/// Start what waits behind the ended turn `last`, the session's last one, whose
/// end a harness that went down did not get to. The caller holds the session
/// lock.
pub(crate) async fn start_waiting(deps: &Deps, last: &ExtTurnRecord) -> Result<(), HarnessError> {
    let queued = waiting(deps, &last.session_id).await?;
    start_queued(deps, last, queued, false, None)
        .await
        .map(|_| ())
}

/// Release the held messages of a session another harness runs
/// ([`crate::held_queue::resume`]): behind its running turn, else the first
/// one starts now. The caller holds the session lock.
pub(crate) async fn resume_locked(
    deps: &Deps,
    record: ExtTurnRecord,
    by: crate::held_queue::Release<'_>,
    at: i64,
) -> Result<usize, HarnessError> {
    let session_id = record.session_id.clone();
    if record.status == TurnStatus::Running {
        let released = crate::held_queue::release(deps, &session_id, by, at).await?;
        return Ok(released.len());
    }
    // Before anything is released: a harness that is not there takes nothing.
    let (route, _) = super::harnesses::resolve_route(deps, None, Some(&session_id)).await?;
    let super::harnesses::Route::Foreign(target) = route else {
        return Err(HarnessError::State(format!(
            "session `{session_id}` is no longer run by another harness"
        )));
    };
    let released = crate::held_queue::release(deps, &session_id, by, at).await?;
    let resumed = released.len();
    if resumed == 0 {
        return Ok(0);
    }
    let started = async {
        let mut last = Some(record.clone());
        // A refused message goes before them, and its turn's end starts them.
        if wait_behind(deps, &target, &session_id, &mut last, Brings::Person)
            .await?
            .is_some()
        {
            return Ok(());
        }
        let queued = waiting(deps, &session_id).await?;
        let last = last.as_ref().unwrap_or(&record);
        start_queued(deps, last, queued, false, by.is_a_persons().then_some(at))
            .await
            .map(|_| ())
    }
    .await;
    if let Err(error) = started {
        crate::held_queue::hold_again(deps, released).await;
        return Err(error);
    }
    Ok(resumed)
}

/// The queued messages a turn's end may start: not the held ones, nor what stands alone
/// behind one.
async fn waiting(deps: &Deps, session_id: &str) -> Result<Vec<QueuedMessage>, HarnessError> {
    crate::stands_alone::list_due(deps, session_id).await
}

/// The end of one turn: its terminal record, the notices, what the chat does
/// at a usage limit, the session status and `harness::on-turn-completed`, in
/// this order. Answers the terminal record and
/// the queued messages to start now, oldest first: none while the turn holds
/// the queue ([`holds_queue`]), and none when the queue cannot be read (its
/// messages then start when the session's next turn ends). `None` when the
/// turn is not the running one.
async fn settle(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    end: TurnEnd,
) -> Result<Option<(ExtTurnRecord, Vec<QueuedMessage>)>, HarnessError> {
    let Some(live) = get_record(deps, session_id)
        .await?
        .filter(|r| r.turn_id == turn_id && r.status == TurnStatus::Running)
    else {
        return Ok(None);
    };
    // Before the record says ended: [`super::stop_and_hold`] reads there whether it worked.
    let unheld = match live.unheld_since {
        Some(asked_at) => crate::held_queue::hold_all(deps, session_id, asked_at).await,
        None => Ok(()),
    };
    let mut done = live.clone();
    done.unheld_since = live.unheld_since.filter(|_| unheld.is_err());
    done.status = end.status;
    done.ended_at = Some(AgentMessage::now_ms());
    done.reason = end.reason.clone();
    done.result_error = end.result_error.clone();
    done.error_notice = end.error_notice.clone();
    done.refused = end.refused;
    done.failure = end
        .failure
        .clone()
        .filter(|_| end.status == TurnStatus::Failed);
    if end.context.is_some() {
        done.context = end.context;
    }
    // Kept after a stop too: `harness::resume` hands it over then.
    if !end.undelivered || end.status == TurnStatus::Completed {
        done.undelivered_entry_id = None;
    }
    if end.status != TurnStatus::Cancelled {
        done.stopped_by = None;
    }
    if !swap_record(deps, Some(&live), Some(&done)).await? {
        return Err(HarnessError::State(format!(
            "the turn record of session {session_id} changed while turn {turn_id} ended"
        )));
    }
    if end.context.is_some() {
        store_context(deps, &done).await;
    }
    deps.ext_turns
        .stop_timers
        .cancel(&stop_timer_id(session_id));
    let session = deps.session().await;
    let origin = json!({ "turn_id": turn_id });
    if end.status == TurnStatus::Cancelled {
        // The shape iii's stop notice has; the ADE dedupes on its id.
        let _ = session
            .append_custom(
                session_id,
                "notice",
                crate::turn_stopped::notice(session_id, done.stopped_by.as_ref()),
                &format!("e_{turn_id}_stopped"),
                Some(&origin),
            )
            .await;
        crate::turn_stopped::append(&session, session_id, turn_id, done.stopped_by.as_ref()).await;
    }
    if let Some(code) = &end.error_notice {
        let _ = session
            .append_custom(
                session_id,
                "error",
                error_notice(code, &end, &done),
                &format!("e_{turn_id}_error"),
                Some(&origin),
            )
            .await;
    }
    if end.harness_ended {
        withdraw_worker_cards(deps, session_id, turn_id, withdraw_reason(&end)).await;
    }
    // Before the queue, which waits along with the chat or goes on after it, and
    // before the event: whoever hears of the failure finds what the chat does
    // about it.
    Box::pin(crate::limit_wait::foreign_turn_ended(deps, &done)).await;
    // After it, as in iii's own loop: a list of chats would call one that waits
    // failed until the wait is known.
    if let Some((status, reason)) =
        crate::session_status::projection_for(end.status, end.reason.as_deref(), false)
        && let Err(error) = session.set_status(session_id, status, reason).await
    {
        tracing::warn!(session_id, %error, "could not write the foreign session's status");
    }
    let queued = if let Err(error) = unheld {
        tracing::warn!(session_id, %error, "could not hold the queue of a stopped turn; nothing of it starts");
        Vec::new()
    } else if holds_queue(&done) {
        Vec::new()
    } else {
        // Not `?`: the record already says ended, so an error here would
        // leave the end unannounced for good (a resend is stale).
        waiting(deps, session_id)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(session_id, %error, "could not read the queue of an ended turn; its messages wait for the session's next turn to end");
                Vec::new()
            })
    };
    let open_asks = crate::ask_store::open_count(deps, session_id)
        .await
        .unwrap_or_else(|error| {
            tracing::warn!(session_id, %error, "could not count the session's open questions");
            // Not 0: a reader of the event then holds and asks
            // `harness::status`, where 0 let it move on from a turn that
            // ended on a question.
            1
        });
    // Nothing continues it: no queued message starts now, and its own
    // message is not held for a retry ([`holds_queue`]).
    let terminal = !holds_queue(&done) && queued.is_empty();
    let waits = crate::limit_wait::waiting_after(deps, session_id, turn_id, done.status).await;
    deps.events
        .emit_completed(
            session_id,
            turn_id,
            end_word(end.status),
            None,
            end.result_error.as_deref(),
            end.reason.as_deref(),
            None,
            None,
            terminal,
            foreign_snapshot(&done).as_ref(),
            open_asks,
            None,
            waits,
            done.stopped_by.as_ref(),
        )
        .await;
    crate::steered::turn_over(deps, session_id, turn_id).await;
    // A sub-agent's end for good notifies its parent (chat-harnesses H32); a
    // failure held for its retry notifies it when the retry ends.
    crate::child_report::on_foreign_completed(deps, &done, terminal);
    Ok(Some((done, queued)))
}

/// A turn that failed with a classified failure (an account it could not
/// use, refused by the harness before its worker ran or reported by the
/// worker) before its message was handed over keeps the session's later
/// queued messages queued when its harness retries: the retry hands the
/// refused message over first, and that turn's end starts the rest in order.
/// Started now, the next one would take the record and, with it, the only
/// reference to the refused message; new work waits behind it too
/// ([`wait_behind`]). A failure with no class (a start the worker did not
/// take, say) goes on with the queue, as before: the Chat offers a retry
/// only on the cards it draws for a failure's code. `settle` keeps
/// `undelivered_entry_id` only on an undelivered end, and `failure` only on a
/// failed one, so the record alone answers it.
pub(crate) fn holds_queue(record: &ExtTurnRecord) -> bool {
    record.status == TurnStatus::Failed
        && record.failure.is_some()
        && record.retry
        && record.undelivered_entry_id.is_some()
}

/// The new work that comes to a conversation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Brings {
    /// A person's message: they wait for the answer.
    Person,
    /// A send that asks to be carried on (`options.carry_on`).
    Send,
    /// News, or an agent's task: nobody sits in front of it.
    News,
}

/// The turn new work queues behind, under the session lock: the running
/// one, or one that holds the queue ([`holds_queue`]). That one is handed
/// its refused message again first, as `harness::retry` does, so the new
/// work cannot take its record or run before it; refused again, it holds
/// the queue once more and the new work stays queued behind it. Started
/// once per call: a refusal never starts another one here. `None`: the new
/// work starts now (no turn to wait for, the refused message is gone from
/// the transcript, a start the worker did not take let the queue go on, or
/// the harness's own worker sent it, see [`from_own_worker`]). `last` is the
/// session's record, kept current for the caller.
async fn wait_behind(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    last: &mut Option<ExtTurnRecord>,
    brings: Brings,
) -> Result<Option<String>, HarnessError> {
    let Some(record) = last.clone() else {
        return Ok(None);
    };
    if record.status == TurnStatus::Running {
        return Ok(Some(record.turn_id));
    }
    if !holds_queue(&record) || from_own_worker(target) {
        return Ok(None);
    }
    let Some(message) = undelivered_message(deps, session_id, &record).await? else {
        return Ok(None);
    };
    let asked_now = brings == Brings::Person || {
        // One that is held gets no answer now either.
        let queued = waiting(deps, session_id).await?;
        queued.iter().any(wants_an_answer_now)
    };
    // The refused message goes on waiting as it did unless a person is there now, or has
    // said that it shouldn't.
    let carry_on = record.carry_on
        && match brings {
            Brings::Send => true,
            Brings::News => Box::pin(crate::limit_wait::may_wait(deps, session_id)).await,
            Brings::Person => Box::pin(crate::limit_wait::for_a_send(deps, session_id)).await,
        };
    let mut held = record;
    // News alone has it go on: it gives no wait back to a send that has lost it to the
    // setting or a person.
    if brings == Brings::News
        && carry_on
        && !Box::pin(crate::limit_wait::for_a_send(deps, session_id)).await
    {
        (held.news, held.carry_on_at) = (true, Some(AgentMessage::now_ms()));
    }
    let start = Relaunch {
        by: Trier::Person,
        asked_now,
        carry_on,
    };
    relaunch_locked(
        deps,
        target,
        session_id,
        held.again(),
        Some(&message),
        start,
    )
    .await?;
    *last = get_record(deps, session_id).await?;
    Ok(last
        .as_ref()
        .filter(|r| r.status == TurnStatus::Running || holds_queue(r))
        .map(|r| r.turn_id.clone()))
}

/// A send from the harness's own worker reports work its agent already runs
/// (a prompt typed in its terminal, output it started by itself): it starts
/// at once, as it always did. Held behind the refused message, that message
/// would be typed into a busy agent and the Chat would show the two out of
/// the agent's order. The held message then stays in the transcript with its
/// error, not handed over again by itself.
fn from_own_worker(target: &ForeignTarget) -> bool {
    iii_sdk::current_invocation()
        .and_then(|ctx| ctx.caller)
        .and_then(|caller| caller.worker_name)
        .is_some_and(|name| name == target.worker)
}

/// In the `origin` of a queued row [`from_own_worker`]; not in the transcript.
const OWN_WORKER: &str = "own_worker";

/// Whether `row` tells of work its agent already runs. No stop holds it: the agent
/// goes on with it all the same, and its worker waits for the turn.
pub(crate) fn is_own_workers(row: &QueuedMessage) -> bool {
    (row.origin.as_ref()).is_some_and(|origin| origin[OWN_WORKER] == true)
}

/// A message a failed turn never handed over: its words, its entry id and
/// who sent it.
type Undelivered = (AgentMessage, String, Option<Sender>);

/// The message a failed turn never handed over, while its entry is still in
/// the transcript.
async fn undelivered_message(
    deps: &Deps,
    session_id: &str,
    failed: &ExtTurnRecord,
) -> Result<Option<Undelivered>, HarnessError> {
    let Some(entry_id) = failed.undelivered_entry_id.as_deref() else {
        return Ok(None);
    };
    Ok(deps
        .session()
        .await
        .sent_message(session_id, entry_id)
        .await?
        .map(|(message, sender)| (message, entry_id.to_string(), sender)))
}

/// How a failed turn starts again.
struct Relaunch {
    by: Trier,
    /// A known limit doesn't hold it back.
    asked_now: bool,
    /// Whether the harness still carries it on, where it did so far.
    carry_on: bool,
}

/// Start a failed turn again on its inputs and a newly resolved account:
/// with the message it never handed over, else with `retry: true`. A turn
/// refused again ends here. The caller holds the session lock.
async fn relaunch_locked(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    mut opts: TurnOpts,
    message: Option<&Undelivered>,
    start: Relaunch,
) -> Result<String, HarnessError> {
    let message = message.map(|(message, id, sender)| (message, id.as_str(), sender.as_ref()));
    opts.carry_on = start.carry_on;
    opts.news &= start.carry_on;
    opts.asked_now = start.asked_now;
    let (turn_id, refused) =
        launch(deps, target, session_id, message, None, opts, start.by).await?;
    if let Some(end) = refused {
        finalize_locked(deps, session_id, &turn_id, end, false).await?;
    }
    Ok(turn_id)
}

/// The harness's error notice for a turn it ended. A failure it decided
/// before the worker ran (`phase`, an account it could not use) takes the
/// shape the iii loop writes (`finalize_failed`): class, phase, detail,
/// provider, model, next actions and the failure's `details`, which the
/// Chat reads for its account cards.
fn error_notice(code: &str, end: &TurnEnd, done: &ExtTurnRecord) -> Value {
    let text = end.reason.as_deref().unwrap_or_default();
    let retryable = end.failure.as_ref().is_some_and(|f| f.retryable);
    let mut notice = json!({
        "status": "error",
        "summary": text,
        "reason": text,
        "message": text,
        "code": code,
        "retryable": retryable,
        "timestamp": AgentMessage::now_ms(),
    });
    if let Some(details) = end.failure.as_ref().and_then(|f| f.details.as_ref()) {
        notice["details"] = json!(details);
    }
    if let Some(phase) = end.phase {
        let detail = end.detail.as_deref().unwrap_or(text);
        notice["phase"] = json!(phase);
        notice["detail"] = json!(detail);
        notice["reason"] = json!(detail);
        notice["class"] = json!(if retryable {
            "llm.transient"
        } else {
            "llm.unknown"
        });
        notice["next_actions"] = json!([
            "Inspect the failure details.",
            "Retry only after correcting the dependency or request."
        ]);
        if let Some(provider) = &done.provider {
            notice["provider"] = json!(provider);
        }
        if let Some(model) = &done.model {
            notice["model"] = json!(model);
        }
    }
    notice
}

/// Why the harness withdraws the cards of a turn it ended: `hook_gone` when
/// the turn's worker went away (the liveness check's
/// `harness_worker_gone`), whose agent stopped asking; `turn_stopped` for
/// every other end (Stop's deadline, a failed start, a refused account).
pub(crate) fn withdraw_reason(end: &TurnEnd) -> crate::ask_store::WithdrawReason {
    if end.error_notice.as_deref() == Some("harness_worker_gone") {
        crate::ask_store::WithdrawReason::HookGone
    } else {
        crate::ask_store::WithdrawReason::TurnStopped
    }
}

/// Withdraw turn `turn_id`'s open worker cards when the harness ended the
/// turn without its worker, which can no longer withdraw them itself,
/// saying why ([`withdraw_reason`]). Another turn's cards are left alone.
/// A failure is only logged: the turn still ends.
async fn withdraw_worker_cards(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    reason: crate::ask_store::WithdrawReason,
) {
    use crate::ask_store::WithdrawRequest;
    // Filtered to the turn before anything is cut: open cards of earlier
    // turns (a worker may leave them open) never hide this turn's.
    let entries = match crate::ask_store::all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not list the open questions of an ended foreign turn");
            return;
        }
    };
    for entry in entries.into_iter().filter(|e| {
        e.session_id == session_id && e.turn_id == turn_id && e.deliver_to.is_some() && e.is_open()
    }) {
        let req = WithdrawRequest {
            session_id: entry.session_id,
            question_id: entry.question_id,
            reason: Some(reason),
            detail: None,
        };
        if let Err(error) = crate::ask_store::withdraw(deps, req).await {
            tracing::warn!(session_id, %error, "could not withdraw an ended foreign turn's question");
        }
    }
}

/// Who counted a foreign turn's tokens, as the snapshot's `estimator`.
const AGENT_ESTIMATOR: &str = "agent";

/// The context meter of a foreign turn: the three numbers the ADE reads
/// (`total`, `usable`, `free`), the rest zero. `None` before any report.
pub(crate) fn foreign_snapshot(rec: &ExtTurnRecord) -> Option<ContextSnapshotV1> {
    let context = rec.context?;
    Some(ContextSnapshotV1 {
        session_id: rec.session_id.clone(),
        turn_id: rec.turn_id.clone(),
        step: 0,
        model: rec.model.clone().unwrap_or_else(|| rec.harness.clone()),
        provider: Some(rec.harness.clone()),
        // The agent's own count, not an estimate of ours.
        estimator: Some(AGENT_ESTIMATOR.into()),
        usable: context.size,
        effective_max_output_tokens: 0,
        total: context.used,
        free: context.size.saturating_sub(context.used),
        categories: Default::default(),
        compacted: false,
        summarized_head_tokens: None,
        usage: None,
        session_cost_usd: None,
        prompt_surface_digest: None,
        prompt_sections_fallback: None,
        prefix_divergences: Vec::new(),
        autocompact: None,
        inherited: None,
        // The end's numbers are the newest: a reader keeps the later of two.
        timestamp: rec
            .ended_at
            .or(rec.last_report_at)
            .unwrap_or(rec.started_at),
    })
}

/// Stores a foreign turn's context where the ADE's meter reads it live, the
/// row iii's own generations write (`harness_context`). Best effort: the
/// next report writes it again, and `harness::status` answers from the turn.
async fn store_context(deps: &Deps, rec: &ExtTurnRecord) {
    let Some(mut snapshot) = foreign_snapshot(rec) else {
        return;
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let stored = async {
        // What iii's own turns of the conversation counted stays theirs.
        let prior = crate::context_snapshot::get(&deps.iii, &snapshot.session_id, timeout).await?;
        crate::context_snapshot::carry_forward(&mut snapshot, prior.as_ref());
        snapshot.session_cost_usd = prior.and_then(|prior| prior.session_cost_usd);
        crate::context_snapshot::put(&deps.iii, &snapshot, timeout).await
    };
    if let Err(error) = stored.await {
        tracing::warn!(session_id = %rec.session_id, %error, "could not store a foreign turn's context");
    }
}

/// `harness::stop` for a foreign session, asked for at `asked_at` by the chat `by`; `None`
/// when the session has no foreign turn record.
pub async fn stop(
    deps: &Deps,
    req: &StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
) -> Result<Option<StopResponse>, HarnessError> {
    stop_within(deps, req, asked_at, by, STOP_DEADLINE_MS).await
}

/// A message from before the stop at `asked_at` that arrives after it waits with the rest.
fn note_stop(deps: &Deps, session_id: &str, asked_at: i64, by: Option<&Sender>) {
    deps.expected_held.note(session_id, &[], asked_at);
    deps.cancels.note_stop(session_id, asked_at, by);
}

/// Mark the running turn stopping, ask its worker to cancel, and end it as
/// cancelled `deadline_ms` from now unless a report ends it first. What waits then
/// stays where it is, held ([`crate::held_queue::hold_all`]).
pub(crate) async fn stop_within(
    deps: &Deps,
    req: &StopRequest,
    asked_at: i64,
    by: Option<&Sender>,
    deadline_ms: i64,
) -> Result<Option<StopResponse>, HarnessError> {
    let session_id = req.session_id.as_str();
    let stops = |r: &ExtTurnRecord| {
        r.status == TurnStatus::Running && req.turn_id.as_deref().is_none_or(|id| id == r.turn_id)
    };
    // Read before locking: an iii session's stop must not wait on its turn's lock.
    let Some(live) = get_record(deps, session_id).await? else {
        return Ok(None);
    };
    let note = || note_stop(deps, session_id, asked_at, by);
    // Before the wait for the lock: a send that has it, or gets it first, looks here.
    if stops(&live) {
        note();
    }
    let _guard = deps.locks.guard(session_id).await;
    let answer = |stopping| Ok(Some(StopResponse { stopping }));
    let Some(record) = get_record(deps, session_id).await?.filter(stops) else {
        // It may wait for its usage limit. Under the lock, so a turn that was
        // just ending has noted that by now.
        let turn_id = req.turn_id.as_deref();
        Box::pin(crate::limit_wait::stopped(deps, session_id, turn_id)).await?;
        return answer(false);
    };
    // Again: the turn may only have started during the wait.
    note();
    // It may be a try of a usage limit. The wait ends with it, as in iii's loop:
    // what the person writes from now on is not held for that limit.
    // First, so that it ends also when the turn can't be stopped now. Should this
    // fail, the turn is stopped all the same: its end ends the wait too.
    if let Err(error) = Box::pin(crate::limit_wait::stopped(deps, session_id, None)).await {
        tracing::warn!(session_id, %error, "could not end the wait for the usage limit of a stopped foreign turn");
    }
    // The agent hears of it before the queue is touched, however long that takes. Until
    // the queue is held the record says so, and the turn's end, which waits for this
    // lock, holds it before it starts anything.
    let timer = stop_timer_id(session_id);
    let next = ExtTurnRecord {
        stopping: true,
        // The first one stopped it.
        stopped_by: match record.stopping {
            true => record.stopped_by.clone(),
            false => by.cloned(),
        },
        unheld_since: Some(asked_at),
        ..record.clone()
    };
    if next != record && !swap_record(deps, Some(&record), Some(&next)).await? {
        return Err(HarnessError::State(format!(
            "the turn record of session {session_id} changed while it was being stopped"
        )));
    }
    if !record.stopping {
        spawn_cancel(deps, &record);
    }
    // A deadline lost with a restarted process is scheduled again; a pending one is
    // never moved.
    if !record.stopping || !deps.ext_turns.stop_timers.is_armed(&timer) {
        arm_stop_deadline(deps, &record, deadline_ms);
    }
    match crate::held_queue::hold_all(deps, session_id, asked_at).await {
        Ok(()) => {
            let held = ExtTurnRecord {
                unheld_since: None,
                ..next.clone()
            };
            // Left as it is, the turn's end holds the queue once more.
            if let Err(error) = swap_record(deps, Some(&next), Some(&held)).await {
                tracing::warn!(session_id, %error, "could not note that the queue is held");
            }
        }
        Err(error) => {
            tracing::warn!(session_id, %error, "could not hold the queue of a stopped foreign turn");
        }
    }
    answer(true)
}

fn arm_stop_deadline(deps: &Deps, record: &ExtTurnRecord, deadline_ms: i64) {
    let task_deps = deps.clone();
    let session_id = record.session_id.clone();
    let turn_id = record.turn_id.clone();
    deps.ext_turns.stop_timers.arm(
        stop_timer_id(&session_id),
        AgentMessage::now_ms().saturating_add(deadline_ms),
        async move {
            let deps = task_deps;
            let _guard = deps.locks.guard(&session_id).await;
            let end = TurnEnd {
                status: TurnStatus::Cancelled,
                reason: Some("stopped".into()),
                result_error: None,
                error_notice: None,
                context: None,
                harness_ended: true,
                failure: None,
                phase: None,
                detail: None,
                undelivered: false,
                refused: false,
            };
            if let Err(error) = finalize_locked(&deps, &session_id, &turn_id, end, false).await {
                tracing::warn!(%session_id, %turn_id, %error, "could not end the stopped foreign turn");
            }
        },
    );
}

/// Ask the owning worker to stop the agent, without waiting for it: a
/// worker that is gone or slow is only logged.
pub(crate) fn spawn_cancel(deps: &Deps, record: &ExtTurnRecord) {
    let iii = deps.iii.clone();
    let function_id = format!("{}{CANCEL_SUFFIX}", record.namespace);
    let payload = json!({ "session_id": record.session_id, "turn_id": record.turn_id });
    tokio::spawn(async move {
        let call = iii.call(CallRequest {
            function_id: function_id.clone(),
            payload,
            action: None,
            timeout_ms: Some(CANCEL_TIMEOUT_MS),
        });
        match tokio::time::timeout(Duration::from_millis(CANCEL_TIMEOUT_MS), call).await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::warn!(%function_id, %error, "foreign turn cancel failed"),
            Err(_) => tracing::warn!(%function_id, "foreign turn cancel did not answer"),
        }
    });
}

/// What one liveness pass ended, and when the next one is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivenessPass {
    /// Turns it ended and sessions it settled.
    pub finalized: usize,
    /// Until the earliest grace runs out, at most [`LIVENESS_TICK_MS`].
    pub next_check_ms: u64,
}

/// End each running foreign turn whose turn function has been out of the
/// registry for `grace_ms`, schedule again a Stop deadline a restart lost, and
/// settle each `working` foreign session that has no running record. With
/// no running record it reads no registry.
pub async fn liveness_pass(deps: &Deps, now_ms: i64, grace_ms: i64) -> LivenessPass {
    let mut pass = LivenessPass {
        finalized: 0,
        next_check_ms: LIVENESS_TICK_MS,
    };
    let running: Vec<ExtTurnRecord> = match list_records(deps).await {
        Ok(records) => records
            .into_iter()
            .filter(|r| r.status == TurnStatus::Running)
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "liveness: the foreign turn records are unreadable");
            return pass;
        }
    };
    let mut gone = HashSet::new();
    if !running.is_empty() {
        let namespaces: HashSet<&str> = running.iter().map(|r| r.namespace.as_str()).collect();
        // Read fresh: the snapshot can lag the disconnect that kicked this pass.
        let fresh = deps.engine().await.internal_function_ids().await;
        let snapshot = deps.functions().await;
        let present = |namespace: &str| match &fresh {
            Some(ids) => ids.contains(&format!("{namespace}{TURN_SUFFIX}")),
            None => super::harnesses::turn_registered(&snapshot, namespace),
        };
        let mut absent = deps
            .ext_turns
            .absent_since
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        absent.retain(|namespace, _| namespaces.contains(namespace.as_str()));
        for namespace in namespaces {
            if present(namespace) {
                absent.remove(namespace);
                continue;
            }
            let since = *absent.entry(namespace.to_string()).or_insert(now_ms);
            let left = since.saturating_add(grace_ms).saturating_sub(now_ms);
            if left <= 0 {
                gone.insert(namespace.to_string());
            } else {
                pass.next_check_ms = pass.next_check_ms.min(left as u64);
            }
        }
    }
    for record in &running {
        if gone.contains(&record.namespace) {
            let _guard = deps.locks.guard(&record.session_id).await;
            let end = TurnEnd {
                status: TurnStatus::Failed,
                reason: Some(format!(
                    "{} stopped: the {} worker is not running.",
                    record.name, record.worker
                )),
                result_error: None,
                error_notice: Some("harness_worker_gone".into()),
                context: None,
                harness_ended: true,
                failure: None,
                phase: None,
                detail: None,
                undelivered: false,
                refused: false,
            };
            hold_after_restart(deps, record).await;
            match finalize_locked(deps, &record.session_id, &record.turn_id, end, false).await {
                Ok(true) => pass.finalized += 1,
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(session_id = %record.session_id, %error, "liveness: could not end a foreign turn whose worker is gone");
                }
            }
        } else if record.stopping
            && !deps
                .ext_turns
                .stop_timers
                .is_armed(&stop_timer_id(&record.session_id))
        {
            arm_stop_deadline(deps, record, STOP_DEADLINE_MS);
        }
    }
    pass.finalized += settle_lost(deps, &running).await;
    pass
}

/// Repair each `working` foreign session without a running record: its
/// terminal record's status is written again, or it ends as lost. A session
/// whose status another agent worker owns (a claude-code sub-agent child) is
/// left alone ([`crate::session_status::run_by_another_agent`]).
async fn settle_lost(deps: &Deps, running: &[ExtTurnRecord]) -> usize {
    let working = match deps.session().await.working_sessions().await {
        Ok(working) => working,
        Err(error) => {
            tracing::warn!(%error, "liveness: the working sessions are unreadable");
            return 0;
        }
    };
    let mut settled = 0;
    for (session_id, harness) in working {
        if harness.as_deref().is_none_or(|h| h == III)
            || running.iter().any(|r| r.session_id == session_id)
        {
            continue;
        }
        match crate::session_status::reconcile(deps, &session_id).await {
            Ok(true) => settled += 1,
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%session_id, %error, "liveness: could not repair a working foreign session");
            }
        }
    }
    settled
}

/// The liveness check: a pass at boot, on every registry change and every
/// started foreign turn ([`crate::engine_events::RecoveryKicks::ext_turns`]),
/// and at least once a minute.
pub async fn run_liveness(deps: Arc<Deps>) {
    loop {
        let pass = liveness_pass(&deps, AgentMessage::now_ms(), ABSENCE_GRACE_MS).await;
        tokio::select! {
            _ = deps.kicks.ext_turns.notified() => {}
            _ = tokio::time::sleep(Duration::from_millis(pass.next_check_ms)) => {}
        }
    }
}

/// What a fresh session leaves of the chat's last turn: what the next one
/// inherits (model, effort, folder, account), but no message to hand over
/// again. The caller holds the session lock.
pub(crate) async fn start_over(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    for _ in 0..3 {
        let Some(record) = get_record(deps, session_id).await? else {
            return Ok(());
        };
        let next = ExtTurnRecord {
            undelivered_entry_id: None,
            context: None,
            ..record.clone()
        };
        if swap_record(deps, Some(&record), Some(&next)).await? {
            return Ok(());
        }
    }
    Err(HarnessError::State(format!(
        "the turn record of session {session_id} kept changing while it was cleared"
    )))
}

/// Drop a deleted session's record, and tell a running turn's worker to
/// cancel so the agent stops. A later report then answers stale. The caller
/// holds the session lock. A wait for a usage limit goes first: it has no
/// failed turn left to carry on.
pub async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    // A failure is told at the end: the agent has to stop all the same.
    let forgot = crate::limit_wait::forget(deps, session_id).await;
    for _ in 0..3 {
        let Some(record) = get_record(deps, session_id).await? else {
            return forgot;
        };
        if swap_record(deps, Some(&record), None).await? {
            if record.status == TurnStatus::Running {
                spawn_cancel(deps, &record);
            }
            return forgot;
        }
    }
    Err(HarnessError::State(format!(
        "the turn record of session {session_id} kept changing while the session was deleted"
    )))
}

/// `harness::status` for a foreign session, from its record; `None` when
/// the session has none. The record's status is the turn's: a turn being
/// stopped reads `running`.
pub async fn status(
    deps: &Deps,
    req: &StatusRequest,
) -> Result<Option<StatusReport>, HarnessError> {
    let Some(mut record) = get_record(deps, &req.session_id).await? else {
        return Ok(None);
    };
    let end = crate::limit_wait::end_noted(
        deps,
        &record.session_id,
        &record.turn_id,
        record.status,
        record.failure.as_ref(),
        record.carry_on,
    )
    .await?;
    if end == crate::limit_wait::EndNoted::Since
        && let Some(again) = get_record(deps, &req.session_id).await?
    {
        record = again;
    }
    let queued = if req.verbose {
        let timeout = deps.cfg().await.session_timeout_ms;
        Some(crate::state::list_queued(&deps.iii, &req.session_id, timeout).await?)
            .filter(|rows| !rows.is_empty())
    } else {
        None
    };
    let steered = if req.verbose {
        let running = (record.status == TurnStatus::Running).then_some(record.turn_id.as_str());
        Some(crate::steered::list(deps, &record.session_id, running).await)
    } else {
        None
    };
    let waits =
        crate::limit_wait::waiting(deps, &record.session_id, &record.turn_id, record.status)
            .await?;
    let goes_on = waits.is_some() || end == crate::limit_wait::EndNoted::NotYet;
    let (waiting_for_limit, waiting_for_provider) = crate::limit_wait::WaitsFor::fields(waits);
    Ok(Some(StatusReport {
        session_id: record.session_id.clone(),
        turn_id: Some(record.turn_id.clone()),
        status: record.status,
        step: 0,
        turn_count: 0,
        max_turns: None,
        validation_retries: None,
        max_validation_retries: None,
        transient_resumes: None,
        max_transient_resumes: None,
        partial_result_available: None,
        depth: None,
        // What makes the report verbose when serialized.
        pending_function_calls: req.verbose.then(Vec::new),
        account: req
            .verbose
            .then(|| {
                record
                    .account
                    .as_ref()
                    .map(crate::accounts::TurnAccount::public)
            })
            .flatten(),
        skip_permissions: record.skip_permissions.filter(|_| req.verbose),
        children: Vec::new(),
        observing: goes_on,
        expects_wake: goes_on,
        open_asks: crate::ask_store::open_count(deps, &record.session_id).await?,
        observers: None,
        armed_wakes: None,
        queued,
        steered,
        result: None,
        // A Claude Code turn's own sign-in words reach no agent (`child_report`).
        result_error: claude_code_text(&record, record.result_error.as_deref()),
        stop_reason: claude_code_text(&record, record.reason.as_deref()),
        stopped_by: record.stopped_by.clone(),
        failure: record
            .failure
            .clone()
            .filter(|_| record.status == TurnStatus::Failed),
        waiting_for_limit,
        waiting_for_provider,
        context: req.verbose.then(|| foreign_snapshot(&record)).flatten(),
        todo: None,
    }))
}

/// `text` of `record` as `harness::status` hands it out: a Claude Code
/// turn's without Claude Code's own sign-in words.
fn claude_code_text(record: &ExtTurnRecord, text: Option<&str>) -> Option<String> {
    let text = text?;
    Some(match crate::child_report::ran_claude_code(record) {
        true => crate::child_report::without_claude_code_sign_in(
            text,
            record.status == TurnStatus::Failed,
        ),
        false => text.to_string(),
    })
}

/// Refuse `what` (`compact`) on a session another harness runs: only iii's
/// loop does it.
pub async fn refuse_unsupported(
    deps: &Deps,
    session_id: &str,
    what: &str,
) -> Result<(), HarnessError> {
    let stored = deps.session().await.stored(session_id).await?;
    match stored.and_then(|s| s.harness).filter(|h| h != III) {
        Some(harness) => Err(unsupported(&harness, what)),
        None => Ok(()),
    }
}

fn unsupported(harness: &str, what: &str) -> HarnessError {
    HarnessError::rejected(
        "unsupported_by_harness",
        format!("{harness} does not support {what}."),
        json!({ "harness": harness, "what": what }),
    )
}

/// `harness::retry` on a session another harness runs (chat-harnesses H23):
/// `None` when the session runs in iii. A harness that declares `retry`
/// gets a new turn with `retry: true` and no message, the failed turn's
/// inputs and a newly resolved account; nothing is appended to the
/// transcript, since the worker continues the conversation itself. Any
/// other harness refuses it with `unsupported_by_harness`.
pub async fn retry(deps: &Deps, session_id: &str) -> Result<Option<String>, HarnessError> {
    let _guard = deps.locks.guard(session_id).await;
    retry_locked(deps, session_id, Trier::Person).await
}

/// [`retry`] under the session lock its caller holds, for whoever starts it.
pub(crate) async fn retry_locked(
    deps: &Deps,
    session_id: &str,
    by: Trier,
) -> Result<Option<String>, HarnessError> {
    let stored = deps.session().await.stored(session_id).await?;
    let Some(harness) = stored
        .and_then(|s| s.harness)
        .filter(|h| !h.is_empty() && h != III)
    else {
        return Ok(None);
    };
    let (route, stored) = super::harnesses::resolve_route(deps, None, Some(session_id)).await?;
    let super::harnesses::Route::Foreign(target) = route else {
        // Switched to iii since the first read: iii's retry runs it.
        return Ok(None);
    };
    if !target.retry {
        return Err(unsupported(&harness, "retry"));
    }
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    if let Some(stored) = stored.as_ref() {
        super::send::ensure_writable(&stored.metadata, session_id)?;
    }
    let failed = match get_record(deps, session_id).await? {
        Some(record) if record.status == TurnStatus::Running => {
            return Err(crate::accounts::busy(session_id));
        }
        Some(record) if record.status == TurnStatus::Failed => record,
        _ => return Err(crate::accounts::nothing_to_retry(session_id)),
    };
    crate::fresh::refuse_turn_before_line(deps, session_id, failed.started_at).await?;
    refuse_unheld(deps, &target, failed.limits.as_ref()).await?;
    // A turn refused before its worker ran never handed over the person's
    // message: the retry hands it over now. Gone from the transcript, the
    // worker continues as for any other failure.
    let undelivered = undelivered_message(deps, session_id, &failed).await?;
    let message = undelivered.as_ref();
    // Somebody who starts it themselves is there, unless it still waits for its send.
    let carry_on = failed.carry_on
        && (by == Trier::Harness
            || Box::pin(crate::limit_wait::for_a_send(deps, session_id)).await);
    let start = Relaunch {
        by,
        asked_now: by == Trier::Person,
        carry_on,
    };
    let turn_id =
        relaunch_locked(deps, &target, session_id, failed.again(), message, start).await?;
    Ok(Some(turn_id))
}

/// Ends the entry id of the sentence [`go_on`] hands over, which is in no transcript.
const GO_ON_SUFFIX: &str = "_resume";

impl ExtTurnRecord {
    /// The person's message, or another in the transcript, that its agent never got.
    pub(crate) fn has_undelivered(&self) -> bool {
        let entry = self.undelivered_entry_id.as_ref();
        entry.is_some_and(|id| !id.ends_with(GO_ON_SUFFIX))
    }
}

/// What names a turn in a client's list of turns: the start of the person's message, and
/// nothing for a turn that goes on ([`go_on`]), whose sentence nobody wrote.
fn preview(message: &AgentMessage, entry_id: &str) -> Option<String> {
    (!entry_id.ends_with(GO_ON_SUFFIX))
        .then(|| super::send::message_preview(message))
        .flatten()
}

/// `harness::resume` of a turn another harness ran: as [`retry`], also after a stop,
/// and in a harness that does not declare `retry`, whose agent is told to go on as by a
/// message. That one is not in the transcript: no person wrote it. `None`: the session
/// has moved on since `turn_id` was read, or was stopped after `asked_at`.
pub(crate) async fn go_on(
    deps: &Deps,
    target: &ForeignTarget,
    session_id: &str,
    turn_id: &str,
    picked: &super::resume::Picked,
    asked_at: i64,
) -> Result<Option<String>, HarnessError> {
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    let _guard = deps.locks.guard(session_id).await;
    let was_cut =
        |r: &ExtTurnRecord| matches!(r.status, TurnStatus::Failed | TurnStatus::Cancelled);
    let last = get_record(deps, session_id).await?;
    let Some(last) = last.filter(|r| r.turn_id == turn_id && was_cut(r)) else {
        return Ok(None);
    };
    if crate::fresh::is_before_line(deps, session_id, last.started_at).await? {
        return Ok(None);
    }
    if deps
        .cancels
        .stopped_since(session_id, Some(asked_at))
        .is_some()
    {
        return Ok(None);
    }
    refuse_unheld(deps, target, last.limits.as_ref()).await?;
    let mut opts = last.again();
    if picked.model.is_some() {
        opts.model = picked.model.clone();
        opts.provider = picked.provider.clone();
    }
    if picked.names_effort() {
        opts.thinking_level = picked.thinking_level;
    }
    let mut message = undelivered_message(deps, session_id, &last).await?;
    if message.is_none() && !target.retry {
        let go_on = AgentMessage::user_text(super::resume::GO_ON);
        opts.person = false;
        message = Some((go_on, format!("e_{turn_id}{GO_ON_SUFFIX}"), None));
    }
    // They are there, unless it still waits for its send.
    let start = Relaunch {
        by: Trier::Person,
        asked_now: true,
        carry_on: last.carry_on && Box::pin(crate::limit_wait::for_a_send(deps, session_id)).await,
    };
    // A sub-agent's parent heard the turn end: it hears this one's end too.
    let child = ChildTurn::Foreign(Box::new(last));
    let readded = crate::child_report::observe_again_for_retry(deps, &child).await;
    let turn_id = relaunch_locked(deps, target, session_id, opts, message.as_ref(), start).await;
    if let (Err(_), Some(report)) = (&turn_id, &readded) {
        crate::child_report::roll_back_report(deps, report).await;
    }
    turn_id.map(Some)
}

#[cfg(test)]
#[path = "ext_turn_tests.rs"]
pub(crate) mod tests;

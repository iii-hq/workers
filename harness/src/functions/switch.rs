//! `harness::switch`: move a started chat from one agent harness to another
//! between turns. Every check that could make the move lose something (a
//! running turn, a queued message, an open card, an active observer, a working
//! sub-agent) runs under the session lock, before anything is released or
//! written.

use std::collections::{BTreeSet, VecDeque};
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::calling_chat;
use crate::clients::SessionClient;
use crate::clients::session::SET_HARNESS_FN;
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::functions::handover_rights::{NeedsYes, Rights};
use crate::functions::harnesses::{
    HarnessEntry, HarnessState, III, RELEASE_SUFFIX, describe_all, find_described, iii_entry,
    namespace_of, registered, session_harness, turn_registered,
};
use crate::functions::switch_iii;
use crate::handover;
use crate::standing_approvals::{self, Standing};
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

pub const SWITCH_ID: &str = "harness::switch";
pub const SWITCH_DESC: &str = "Internal control-plane: move a started chat to another harness between turns, { session_id, harness, anyway?, confirmed? } -> { session_id, from, to }. Only from a harness that advertises switch_from (iii's own loop too) to an agent worker's that advertises switch_to. The old agent's worker releases the chat (<namespace>::harness::release, 15 s), its turn record is dropped, session::set-harness stores the new harness and clears model, thinking_level, speed and account_in_use, and a harness_switch entry in the transcript says from whom to whom, and once the new agent has read the earlier part, that it is done and how much it got. Refused with target_unavailable, target_cannot_switch, or switch_refused and a reason; every refusal but release_failed comes before anything changes, and after release_failed the chat is still on the old harness. A release_failed with worker_gone: true can be repeated with anyway: true, which moves the chat without its old worker. A chat of iii's own on Manual or Auto may ask less with the new agent, so the person has to say yes first: refused with switch_refused, reason: \"needs_yes\" and the sentence to show, unless confirmed is the id of its needs_yes { id, sentence }. Only the person's own apps may send confirmed. The mode is read again right before the chat moves.";

const RELEASE_TIMEOUT_MS: u64 = 15_000;
/// The per-chat model settings the ADE writes, and the account the old
/// harness's agent ran on (P156): the new harness has its own.
const CLEARED_META_KEYS: [&str; 4] = [
    "model",
    "thinking_level",
    "speed",
    crate::accounts::IN_USE_KEY,
];

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SwitchRequest {
    /// The chat to move.
    pub session_id: String,
    /// The harness to move it to: an id from harness::harnesses::list.
    pub harness: String,
    /// Move the chat although its old agent's worker is gone and cannot let
    /// go of it: what that agent remembers of the chat is lost. Only after a
    /// `release_failed` refusal with `worker_gone: true`; a worker that runs
    /// is still asked, and its refusal stands.
    #[serde(default)]
    pub anyway: bool,
    /// The person read why the new agent may ask less than the chat does now,
    /// and said yes: the `id` of the `needs_yes` they were shown in the
    /// refusal. It counts for that sentence alone, and only from one of the
    /// person's own apps.
    pub confirmed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SwitchResponse {
    /// The chat that moved.
    pub session_id: String,
    /// The harness the chat ran in.
    pub from: String,
    /// The harness it runs in now.
    pub to: String,
}

/// The entry `harness` describes for itself. Only its own namespace can take
/// a chat, so another namespace's description of the id is never a target.
fn own_entry(harness: &str, described: &[(String, Value)]) -> Option<HarnessEntry> {
    find_described(harness, described.iter().cloned())
        .filter(|(function_id, _)| namespace_of(function_id) == harness)
        .map(|(_, entry)| entry)
}

fn target_error(code: &str, message: String, session_id: &str, to: &str) -> HarnessError {
    HarnessError::rejected(code, message, json!({ "session_id": session_id, "to": to }))
}

/// The chat, the harness it runs in and the one it goes to.
pub(super) type Ids<'a> = (&'a str, &'a str, &'a str);

/// `more` names what `reason` alone does not say, one key and its value.
pub(super) fn refused(
    reason: &str,
    message: String,
    more: Option<(&str, Value)>,
    (session_id, from, to): Ids<'_>,
) -> HarnessError {
    let mut extra = json!({ "reason": reason, "session_id": session_id, "from": from, "to": to });
    if let Some((key, value)) = more {
        extra[key] = value;
    }
    HarnessError::rejected("switch_refused", message, extra)
}

/// A chat no switch moves; `why` says what it is.
pub(super) fn not_switchable(why: &str, message: String, ids: Ids<'_>) -> HarnessError {
    refused("not_switchable", message, Some(("why", json!(why))), ids)
}

/// The chat may ask less with the new agent, and the person has not said yes
/// to `question`.
fn needs_yes(question: &NeedsYes, ids: Ids<'_>) -> HarnessError {
    let more = Some(("needs_yes", json!(question)));
    refused("needs_yes", question.sentence.clone(), more, ids)
}

/// Whether the call failed because nobody registers the function any more.
/// Only the outer code counts: a worker quotes the errors of its own calls.
pub(crate) fn is_gone(error: &str) -> bool {
    error.starts_with("remote error (function_not_found)")
}

/// What the registry says of the old agent's worker.
enum OldWorker {
    /// It lets go of a chat when asked.
    Asked,
    /// It runs and holds nothing: its harness registers no release, or the
    /// agent was removed from its settings.
    Left,
    /// Nothing of it is registered.
    Gone,
}

/// `worker` is the one that ran the chat's last turn; without one, a harness
/// nobody registers counts as gone.
fn old_worker(snapshot: &FunctionsSnapshot, from: &str, worker: Option<&str>) -> OldWorker {
    let runs = |worker: &str| {
        let own = format!("{worker}::");
        let mut callable = snapshot.functions.iter().map(|f| &f.function_id);
        snapshot.internal_ids.iter().any(|id| id.starts_with(&own))
            || callable.any(|id| id.starts_with(&own))
    };
    if registered(snapshot, &format!("{from}{RELEASE_SUFFIX}")) {
        OldWorker::Asked
    } else if turn_registered(snapshot, from) || worker.is_some_and(runs) {
        OldWorker::Left
    } else {
        OldWorker::Gone
    }
}

enum Released {
    Released,
    Busy(String),
}

/// Ask the old harness's worker to give up the chat; `Err` says why it did not.
async fn call_release(
    deps: &Deps,
    function_id: &str,
    session_id: &str,
) -> Result<Released, String> {
    let call = deps.iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload: json!({ "session_id": session_id }),
        action: None,
        timeout_ms: Some(RELEASE_TIMEOUT_MS),
    });
    match tokio::time::timeout(Duration::from_millis(RELEASE_TIMEOUT_MS), call).await {
        Err(_) => Err(format!(
            "it did not answer within {} s",
            RELEASE_TIMEOUT_MS / 1000
        )),
        Ok(Err(error)) => Err(error.to_string()),
        Ok(Ok(answer)) if answer["status"] == "released" => Ok(Released::Released),
        Ok(Ok(answer)) if answer["status"] == "busy" => Ok(Released::Busy(
            answer["reason"].as_str().unwrap_or("turn").to_string(),
        )),
        Ok(Ok(answer)) => Err(format!("it answered {answer}")),
    }
}

/// Whether any sub-agent below `session_id`, at any depth, is working. A
/// read-only child is its agent's own and does not count, but its children
/// are still walked.
async fn working_descendant(
    session: &SessionClient,
    session_id: &str,
) -> Result<bool, HarnessError> {
    let mut seen = BTreeSet::from([session_id.to_string()]);
    let mut queue = VecDeque::from([session_id.to_string()]);
    while let Some(parent) = queue.pop_front() {
        for link in session.children(&parent).await? {
            if !link.read_only && link.status.as_deref() == Some("working") {
                return Ok(true);
            }
            if seen.insert(link.session_id.clone()) {
                queue.push_back(link.session_id);
            }
        }
    }
    Ok(false)
}

/// `text` as the start of a sentence.
fn capitalized(text: &str) -> String {
    let (first, rest) = text.split_at(text.chars().next().map_or(0, char::len_utf8));
    first.to_uppercase() + rest
}

/// `harness::switch` as it is called from outside: the yes in it is the
/// person's to give, so nobody else's counts.
pub async fn handle_call(deps: &Deps, req: SwitchRequest) -> Result<SwitchResponse, HarnessError> {
    let by_person = calling_chat::is_a_persons_app(iii_sdk::current_invocation().as_ref());
    if req.confirmed.is_some() && !by_person {
        return Err(target_error(
            "yes_not_from_person",
            "Only the person can say yes to this, in one of iii's apps or in the browser. Nothing changed.".into(),
            &req.session_id,
            &req.harness,
        ));
    }
    handle(deps, req).await
}

pub async fn handle(deps: &Deps, req: SwitchRequest) -> Result<SwitchResponse, HarnessError> {
    let id = req.session_id.as_str();
    let to = req.harness.as_str();

    // The target is checked before the lock: describe calls can be slow.
    let (snapshot, described) = describe_all(deps).await;
    if to == III {
        return Err(target_error(
            "target_cannot_switch",
            "A chat can't move to iii yet. Start a new chat in iii instead.".into(),
            id,
            to,
        ));
    }
    let Some(target) = own_entry(to, &described) else {
        return Err(target_error(
            "target_unavailable",
            format!(
                "No harness called \"{to}\" is on this engine. Settings › Harnesses lists the ones you can use."
            ),
            id,
            to,
        ));
    };
    let to_name = target.name.as_str();
    if !turn_registered(&snapshot, to) {
        return Err(target_error(
            "target_unavailable",
            format!(
                "{to_name} is not available: the {} worker is not running. Start it, then switch again.",
                target.worker
            ),
            id,
            to,
        ));
    }
    if target.state != HarnessState::Ready {
        return Err(target_error(
            "target_unavailable",
            format!(
                "{to_name} is not ready. {}",
                target
                    .detail
                    .as_deref()
                    .unwrap_or("Set it up in Settings › Harnesses, then switch again.")
            ),
            id,
            to,
        ));
    }
    if !target.capabilities.switch_to {
        return Err(target_error(
            "target_cannot_switch",
            format!(
                "{to_name} can't take over a chat that already started. Start a new chat in {to_name} instead."
            ),
            id,
            to,
        ));
    }

    let _guard = deps.locks.guard(id).await;
    super::delete_session_tree::ensure_live(deps, id).await?;
    let session = deps.session().await;
    let stored = session
        .stored(id)
        .await?
        .ok_or_else(|| HarnessError::InvalidRequest(format!("session `{id}` does not exist")))?;
    let raw = stored.harness.as_deref().filter(|h| !h.is_empty());
    let from = session_harness(raw, Some(&stored.metadata));
    let iii = from == III;
    let source = if iii {
        Some(iii_entry())
    } else {
        own_entry(&from, &described)
    };
    let last_turn = super::ext_turn::get_record(deps, id).await?;
    // An agent nobody describes any more still has the name its last turn ran
    // under, or before its first turn here the one the chat was handed to.
    let handed_to;
    let from_name = match (&source, &last_turn) {
        (Some(source), _) => source.name.as_str(),
        (None, Some(turn)) if turn.harness == from => turn.name.as_str(),
        _ => {
            handed_to = handover::name_of(deps, id, &from).await;
            handed_to.as_deref().unwrap_or(&from)
        }
    };
    let ids = (id, from.as_str(), to);
    let refuse = |reason: &str, message: String| refused(reason, message, None, ids);
    let not_switchable = |why: &str, message: String| not_switchable(why, message, ids);

    if raw == Some(to) {
        return Err(refuse(
            "same_harness",
            format!("This chat already runs in {to_name}."),
        ));
    }
    if raw.is_none() && !iii {
        return Err(not_switchable(
            "old_version",
            format!(
                "This chat was started by an older version of {from_name}, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if super::send::is_read_only(&stored.metadata) {
        return Err(not_switchable(
            "read_only",
            format!(
                "This chat is read-only, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if stored
        .metadata
        .get("archived_at")
        .is_some_and(|at| !at.is_null())
    {
        return Err(not_switchable(
            "archived",
            "This chat is archived, so its harness can't change. Take it out of the archive, then switch.".into(),
        ));
    }
    if stored
        .metadata
        .get("parent_session_id")
        .is_some_and(Value::is_string)
    {
        return Err(not_switchable(
            "sub_agent",
            "This chat belongs to a sub-agent, so its harness can't change. Switch the chat that started it instead.".into(),
        ));
    }
    if source.as_ref().is_some_and(|e| !e.capabilities.switch_from) {
        return Err(refuse(
            "source_cannot_switch",
            format!(
                "{from_name} can't hand a chat over to another harness. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if last_turn
        .as_ref()
        .is_some_and(|record| record.limits.is_some())
    {
        return Err(not_switchable(
            "limited",
            format!(
                "What this chat may do was set where it started, so its harness can't change here. Start a new chat in {to_name} instead."
            ),
        ));
    }
    // Before the running turn: an agent that asked is held up by the person,
    // and "still working" would have them wait for it.
    if let Some(card) = crate::ask_store::open_cards(deps, id).await?.first() {
        let (kind, message) = if card.asks_permission() {
            (
                "permission",
                format!(
                    "{from_name} is waiting for your permission on a card in this chat. Allow or decline it, then switch."
                ),
            )
        } else {
            (
                "question",
                format!(
                    "{from_name} asked you a question in this chat that is still open. Answer or dismiss it, then switch."
                ),
            )
        };
        return Err(refused(
            "open_card",
            message,
            Some(("card", json!(kind))),
            ids,
        ));
    }
    // The claim is held to the end: no compaction of iii's starts in between.
    let (last_iii_turn, _claim) = if iii {
        let (turn, claim) = switch_iii::last_turn(deps, &stored.metadata, to_name, ids).await?;
        (turn, Some(claim))
    } else {
        (None, None)
    };
    let running = last_turn
        .as_ref()
        .is_some_and(|record| record.status == TurnStatus::Running);
    if running || session.status(id).await?.as_deref() == Some("working") {
        return Err(refuse(
            "turn_running",
            format!(
                "{from_name} is still working on this chat. Wait for the turn to end or stop it, then switch."
            ),
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    if !crate::state::list_queued(&deps.iii, id, timeout)
        .await?
        .is_empty()
    {
        return Err(refuse(
            "queued_messages",
            format!(
                "This chat has queued messages for {from_name}. Remove them or let them run, then switch."
            ),
        ));
    }
    let now = AgentMessage::now_ms();
    // A spent observer still stored may be claimed and waiting on this lock to
    // deliver. So may an expired one: its fire was claimed before the
    // deadline, and the delivery marks it in flight until it is retired.
    let (reports, mut observers): (Vec<_>, Vec<_>) = deps
        .bindings()
        .await
        .list_for_owner(id)
        .await?
        .into_iter()
        .filter(|b| {
            b.observer_id.is_some()
                && (deps.deliveries.contains(&b.id)
                    || !matches!(b.lifecycle.expires_at, Some(at) if now >= at))
        })
        .partition(|b| crate::child_report::mode(b).is_some());
    // The harness's own observer of a sub-agent carries its result here:
    // removing it, as the next refusal says to, would lose the result.
    if let Some(report) = reports.first() {
        let name = report
            .source
            .as_ref()
            .and_then(|source| source.args.as_ref()?["name"].as_str())
            .filter(|name| !name.trim().is_empty());
        let who = match name {
            Some(name) => format!("{name}, a sub-agent of this chat,"),
            None => "A sub-agent of this chat".into(),
        };
        return Err(refuse(
            "subagent_working",
            format!(
                "{who} has not reported back yet, and its result comes to this chat. Wait for it or stop it, then switch."
            ),
        ));
    }
    if !observers.is_empty() {
        observers.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let mut labels = observers
            .iter()
            .take(3)
            .map(|b| {
                super::observers_list::binding_label(b)
                    .or(b.source.as_ref().map(|s| s.function_id.as_str()))
                    .unwrap_or(&b.id)
            })
            .collect::<Vec<_>>()
            .join(", ");
        if observers.len() > 3 {
            labels.push_str(&format!(" and {} more", observers.len() - 3));
        }
        return Err(refuse(
            "observing",
            format!(
                "This chat has observers that would notify it: {labels}. Remove them in the chat's observers panel, then switch."
            ),
        ));
    }
    if working_descendant(&session, id).await? {
        return Err(refuse(
            "subagent_working",
            "A sub-agent of this chat is still working. Wait for it to finish or stop it, then switch.".into(),
        ));
    }

    if !registered(&snapshot, SET_HARNESS_FN) {
        return Err(HarnessError::Dependency(
            "session-manager does not register session::set-harness; update it to switch a chat's harness".into(),
        ));
    }
    // A step of iii's loop holds it to its very end, past the turn's last
    // record. Kept until the chat has moved, so no step writes in between.
    let activity = deps.turn_activity.try_guard(id);
    if activity.is_none() {
        return Err(refuse(
            "agent_busy",
            format!("{from_name} is still finishing its last turn. Try again in a moment."),
        ));
    }
    // Asked before anything is let go: a chat whose approvals cannot end stays.
    if let Err(standing) = standing_approvals::check(deps, id).await {
        let (reason, message) = match standing {
            Standing::GateTooOld => (
                "approvals_outdated_gate",
                format!(
                    "What you always allowed in this chat was allowed to {from_name} and ends when the chat goes to {to_name}, but this engine's approval-gate worker is too old to end it. Update approval-gate, or remove these approvals by hand, then switch."
                ),
            ),
            Standing::GateStopped => (
                "approvals_unread",
                format!(
                    "The approval-gate worker isn't running, so what you always allowed in this chat can't end, as it does when the chat goes to {to_name}. Start approval-gate, then switch."
                ),
            ),
            Standing::Unread(detail) => {
                tracing::warn!(session_id = id, %detail, "harness switch: the chat's standing approvals were not read");
                (
                    "approvals_unread",
                    format!(
                        "The approval gate did not say what you always allowed in this chat, which ends when the chat goes to {to_name}. Try again in a moment."
                    ),
                )
            }
        };
        return Err(refuse(reason, message));
    }
    let mode_unread = |detail: String| {
        tracing::warn!(session_id = id, %detail, "harness switch: the chat's permission mode was not read");
        refuse(
            "mode_unread",
            format!(
                "The approval gate did not say which permission mode this chat has, so nobody knows what {to_name} has to ask you. Try again in a moment."
            ),
        )
    };
    let confirmed = req.confirmed.as_deref();
    let mut rights = if iii {
        let read = Rights::read(deps, id, &target).await;
        Some(read.map_err(mode_unread)?)
    } else {
        None
    };
    if let Some(question) = rights.as_ref().and_then(|r| r.unanswered(confirmed)) {
        return Err(needs_yes(&question, ids));
    }
    let mut old_agent = handover::old_agent(deps, from_name, last_turn.as_ref(), &stored.metadata);
    if iii {
        old_agent = switch_iii::old_agent(old_agent, last_iii_turn.as_ref());
    }
    let mut planned = handover::planned(&from, to, old_agent, to_name);
    if iii {
        planned.left_behind = switch_iii::left_behind(deps, id, last_iii_turn.as_ref()).await;
    }
    // The last look before anything is written: the person may have made the
    // chat stricter since.
    if let Some(rights) = &mut rights
        && rights.is_stricter_now(deps).await.map_err(mode_unread)?
        && let Some(question) = rights.unanswered(confirmed)
    {
        return Err(needs_yes(&question, ids));
    }
    switch_iii::settle_side_chats(deps, last_iii_turn.as_ref(), ids).await?;
    let release = format!("{from}{RELEASE_SUFFIX}");
    let worker_gone = || {
        let message = format!(
            "{from_name} can't let go of this chat: its worker is not running. The chat is still in {from_name}. Start it and try again, or hand the chat over anyway: what {from_name} remembers of it is then lost."
        );
        let more = Some(("worker_gone", json!(true)));
        refused("release_failed", message, more, ids)
    };
    let worker = last_turn.as_ref().map(|turn| turn.worker.as_str());
    let old_worker = if iii {
        // This one: the chat's turn was looked at above.
        OldWorker::Left
    } else {
        old_worker(&snapshot, &from, worker)
    };
    let releases = match old_worker {
        OldWorker::Asked => match call_release(deps, &release, id).await {
            Ok(Released::Released) => true,
            Ok(Released::Busy(reason)) if reason == "subagent" => {
                return Err(refuse(
                    "agent_busy",
                    format!(
                        "{from_name} still has a sub-agent working in the background. Wait for it to finish or stop it, then switch."
                    ),
                ));
            }
            Ok(Released::Busy(_)) => {
                return Err(refuse(
                    "agent_busy",
                    format!("{from_name} is still finishing its last turn. Try again in a moment."),
                ));
            }
            Err(detail) if is_gone(&detail) => {
                if !req.anyway {
                    return Err(worker_gone());
                }
                false
            }
            Err(detail) => {
                let why = format!("{from_name} did not let go of this chat ({detail}).");
                handover::not_moved(deps, id, planned, &why, true).await;
                return Err(refuse(
                    "release_failed",
                    format!(
                        "{why} It may already have ended its agent session for this chat; the chat is still in {from_name}. Try the switch again."
                    ),
                ));
            }
        },
        OldWorker::Left => false,
        OldWorker::Gone if req.anyway => false,
        OldWorker::Gone => return Err(worker_gone()),
    };
    // From here a failure leaves the chat on the old harness: say so to the
    // person.
    let tail = if releases {
        format!(
            "{from_name} already ended its agent session for this chat. The chat is still in {from_name}, and its next message starts a new agent session there with the earlier messages as text. Try the switch again."
        )
    } else {
        format!("The chat is still in {from_name}. Try the switch again.")
    };
    // The old harness's key ends here; none is taken until the chat has moved.
    let cleared = async {
        let key = crate::chat_key::end(deps, id).await?;
        super::ext_turn::forget(deps, id).await.map(|()| key)
    };
    let _key = match cleared.await {
        Ok(key) => key,
        Err(error) => {
            tracing::warn!(session_id = id, %error, "harness switch: turn record not cleared");
            let why = "the harness could not clear its record of the chat's last turn";
            handover::not_moved(deps, id, planned, &capitalized(why), true).await;
            return Err(HarnessError::State(format!(
                "The switch to {to_name} did not finish: {why}. {tail}"
            )));
        }
    };
    // Stored before the chat moves, so its line can still be written later.
    if let Err(error) = handover::open(deps, id, planned.clone()).await {
        tracing::warn!(session_id = id, %error, "harness switch: the move was not stored");
        let why = "the harness could not store the move";
        handover::not_moved(deps, id, planned, &capitalized(why), true).await;
        return Err(HarnessError::State(format!(
            "The switch to {to_name} did not finish: {why}. {tail}"
        )));
    }
    // Before the chat moves: a failure leaves it with the agent they were
    // given to.
    let ended = standing_approvals::end(deps, id).await;
    if let Some(detail) = ended.failed {
        handover::undo(deps, id).await;
        let why = if ended.any {
            format!("only a part of what you always allowed in this chat has ended ({detail})")
        } else {
            format!("what you always allowed in this chat could not be ended ({detail})")
        };
        handover::not_moved(deps, id, planned, &capitalized(&why), true).await;
        return Err(HarnessError::Dependency(format!(
            "The switch to {to_name} did not finish: {why}. {tail}"
        )));
    }
    planned.approvals_ended = ended.any;
    if ended.any {
        handover::approvals_ended(deps, id).await;
    }
    // What was said is in the transcript, which the next harness is given.
    crate::said::told(deps, id).await;
    if let Err(error) = session.set_harness(id, to, &CLEARED_META_KEYS).await {
        // The answer may be all that was lost. Without this one either, nobody
        // can say where the chat is.
        let moved = match session.stored(id).await {
            Ok(Some(now)) => Some(now.harness.as_deref() == Some(to)),
            _ => None,
        };
        if moved != Some(true) {
            tracing::warn!(session_id = id, %error, "harness switch: new harness not saved");
            let known = moved.is_some();
            // Else it stays stored: if the chat did move, its line comes with
            // the next turn there.
            if known {
                handover::undo(deps, id).await;
            }
            let detail = match &error {
                HarnessError::Dependency(text) => text.clone(),
                other => other.to_string(),
            };
            let why = format!("the new harness could not be saved ({detail})");
            handover::not_moved(deps, id, planned, &capitalized(&why), known).await;
            let stands = if known {
                tail
            } else {
                format!(
                    "It is not known whether the chat is in {from_name} or {to_name} now: its next message shows it."
                )
            };
            return Err(HarnessError::Dependency(format!(
                "The switch to {to_name} did not finish: {why}. {stands}"
            )));
        }
    }
    switch_iii::forget(deps, id, last_iii_turn.as_ref()).await;
    handover::moved(deps, id, ended.any).await;

    Ok(SwitchResponse {
        session_id: req.session_id.clone(),
        from,
        to: req.harness.clone(),
    })
}

#[cfg(test)]
#[path = "switch_tests.rs"]
pub(crate) mod tests;

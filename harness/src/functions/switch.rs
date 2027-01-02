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

use crate::clients::SessionClient;
use crate::clients::session::SET_HARNESS_FN;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{
    HarnessEntry, HarnessState, III, RELEASE_SUFFIX, describe_all, find_described, namespace_of,
    registered, session_harness, turn_registered,
};
use crate::handoff::SWITCH_ENTRY;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

pub const SWITCH_ID: &str = "harness::switch";
pub const SWITCH_DESC: &str = "Internal control-plane: move a started chat to another harness between turns, { session_id, harness } -> { session_id, from, to }. Only between agent-worker harnesses that advertise switch_from / switch_to. The old agent's worker releases the chat (<namespace>::harness::release, 15 s), its turn record is dropped, session::set-harness stores the new harness and clears model, thinking_level, speed and account_in_use, and a harness_switch entry marks the transcript. Refused with target_unavailable, target_cannot_switch, or switch_refused and a reason; every refusal but release_failed comes before anything changes, and after release_failed the chat is still on the old harness.";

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

fn refused(reason: &str, message: String, session_id: &str, from: &str, to: &str) -> HarnessError {
    HarnessError::rejected(
        "switch_refused",
        message,
        json!({ "reason": reason, "session_id": session_id, "from": from, "to": to }),
    )
}

pub(crate) enum Released {
    Released,
    Busy(String),
}

/// Ask the old harness's worker to give up the chat; `Err` says why it did not.
pub(crate) async fn call_release(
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

/// Why an agent's worker keeps a chat, and what the person can do before they
/// `then` do what they wanted.
pub(crate) fn busy_words(agent: &str, reason: &str, then: &str) -> String {
    match reason {
        "subagent" => format!(
            "{agent} still has a sub-agent working in the background. Wait for it to finish or stop it, then {then}."
        ),
        "background" => format!(
            "{agent} still runs a command in the background. Wait for it to finish or stop it, then {then}."
        ),
        "card" => format!("{agent} waits for your answer. Answer or dismiss it, then {then}."),
        "message" => format!(
            "A message for {agent} still waits in this chat. Let it through or remove it, then {then}."
        ),
        _ => format!("{agent} is still finishing its last turn. Try again in a moment."),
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

/// What can still notify the chat, the first three by name.
pub(crate) async fn observers(deps: &Deps, id: &str) -> Result<Option<String>, HarnessError> {
    let now = AgentMessage::now_ms();
    // A spent observer still stored may be claimed and waiting on this lock to
    // deliver. So may an expired one: its fire was claimed before the
    // deadline, and the delivery marks it in flight until it is retired.
    let mut observers: Vec<_> = deps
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
        .collect();
    if observers.is_empty() {
        return Ok(None);
    }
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
    Ok(Some(labels))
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
    let source = own_entry(&from, &described);
    let from_name = source.as_ref().map_or(from.as_str(), |e| e.name.as_str());
    let refuse = |reason: &str, message: String| refused(reason, message, id, &from, to);

    if raw == Some(to) {
        return Err(refuse(
            "same_harness",
            format!("This chat already runs in {to_name}."),
        ));
    }
    if matches!(raw, None | Some(III)) && from == III {
        return Err(refuse(
            "not_switchable",
            format!(
                "This chat runs in iii, which can't switch harness yet. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if raw.is_none() {
        return Err(refuse(
            "not_switchable",
            format!(
                "This chat was started by an older version of {from_name}, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if super::send::is_read_only(&stored.metadata) {
        return Err(refuse(
            "not_switchable",
            format!(
                "This chat is read-only, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if stored
        .metadata
        .get("parent_session_id")
        .is_some_and(Value::is_string)
    {
        return Err(refuse(
            "not_switchable",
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
    let record = super::ext_turn::get_record(deps, id).await?;
    if record
        .as_ref()
        .is_some_and(|record| record.limits.is_some())
    {
        return Err(refuse(
            "not_switchable",
            format!(
                "What this chat may do was set where it started, so its harness can't change here. Start a new chat in {to_name} instead."
            ),
        ));
    }
    let running = record.is_some_and(|record| record.status == TurnStatus::Running);
    if running || session.status(id).await?.as_deref() == Some("working") {
        return Err(refuse(
            "turn_running",
            format!(
                "{from_name} is still working on this chat. Wait for the turn to end or stop it, then switch."
            ),
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    // A notification that a stop held is not in the way: no client shows it, so nobody
    // could remove it. The person's next message takes it along, in either harness.
    let told_later = |row: &crate::state::QueuedMessage| {
        row.held && row.channel == Some(super::send::DeliveryChannel::Notification)
    };
    if !crate::state::list_queued(&deps.iii, id, timeout)
        .await?
        .iter()
        .all(told_later)
    {
        return Err(refuse(
            "queued_messages",
            format!(
                "This chat has queued messages for {from_name}. Remove them or let them run, then switch."
            ),
        ));
    }
    if crate::ask_store::open_count(deps, id).await? > 0 {
        return Err(refuse(
            "open_card",
            "This chat has a question or permission card waiting for an answer. Answer or dismiss it, then switch.".into(),
        ));
    }
    if let Some(labels) = observers(deps, id).await? {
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
    let release = format!("{from}{RELEASE_SUFFIX}");
    let releases = source.is_some() || registered(&snapshot, &release);
    if releases {
        match call_release(deps, &release, id).await {
            Ok(Released::Released) => {}
            Ok(Released::Busy(reason)) => {
                return Err(refuse(
                    "agent_busy",
                    busy_words(from_name, &reason, "switch"),
                ));
            }
            Err(detail) => {
                return Err(refuse(
                    "release_failed",
                    format!(
                        "{from_name} did not let go of this chat ({detail}). It may already have ended its agent session for this chat; the chat is still in {from_name}. Try the switch again."
                    ),
                ));
            }
        }
    }
    // From here a failure leaves the chat on the old harness: say so to the
    // person.
    let tail = if releases {
        format!(
            "{from_name} already ended its agent session for this chat. The chat is still in {from_name}, and its next message starts a new agent session there with the earlier messages as text. Try the switch again."
        )
    } else {
        format!("The chat is still in {from_name}. Try the switch again.")
    };
    let not_cleared = |error: HarnessError| {
        tracing::warn!(session_id = id, %error, "harness switch: turn record not cleared");
        HarnessError::State(format!(
            "The switch to {to_name} did not finish: the harness could not clear its record of the chat's last turn. {tail}"
        ))
    };
    // The old harness's key ends here; none is taken until the chat has moved.
    let _key = crate::chat_key::end(deps, id).await.map_err(not_cleared)?;
    let waited = crate::child_report::waited_after(deps, id)
        .await
        .map_err(not_cleared)?;
    if let Err(error) = super::ext_turn::forget(deps, id).await {
        if let Some(waited) = &waited {
            match crate::child_report::waited_after(deps, id).await {
                // It waits on, as before.
                Ok(Some(_)) => {}
                // Without its wait or its turn, nothing carries the chat on any more.
                Ok(None) => crate::child_report::say_over(deps, waited).await,
                // Its turn is gone, so nobody could tell of it later.
                Err(_) if matches!(super::ext_turn::get_record(deps, id).await, Ok(None)) => {
                    crate::child_report::say_over(deps, waited).await;
                }
                Err(_) => {
                    let over = Some(waited.turn_id().to_string());
                    crate::child_report::tell_held_end(deps, id, over);
                }
            }
        }
        return Err(not_cleared(error));
    }
    // What was said is in the transcript, which the next harness is given.
    crate::said::told(deps, id).await;
    // It waited for the old agent's usage limit: nobody carries that turn on, also
    // when the switch fails from here.
    if let Some(waited) = &waited {
        crate::child_report::say_over(deps, waited).await;
    }
    if let Err(error) = session.set_harness(id, to, &CLEARED_META_KEYS).await {
        tracing::warn!(session_id = id, %error, "harness switch: new harness not saved");
        let detail = match &error {
            HarnessError::Dependency(text) => text.clone(),
            other => other.to_string(),
        };
        return Err(HarnessError::Dependency(format!(
            "The switch to {to_name} did not finish: the new harness could not be saved ({detail}). {tail}"
        )));
    }
    if let Err(error) = session
        .append_custom(
            id,
            SWITCH_ENTRY,
            json!({ "from": from, "to": to }),
            &crate::ids::switch_entry_id(),
            None,
        )
        .await
    {
        // The chat already moved; a lost divider loses no data.
        tracing::warn!(session_id = id, %error, "harness switch entry not written");
    }

    Ok(SwitchResponse {
        session_id: req.session_id.clone(),
        from,
        to: req.harness.clone(),
    })
}

#[cfg(test)]
#[path = "switch_tests.rs"]
pub(crate) mod tests;

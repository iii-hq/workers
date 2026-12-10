//! `harness::switch`: move a started chat from one agent harness to another
//! between turns. Every check that could make the move lose something (a
//! running turn, a queued message, an open card, an armed wake, a working
//! sub-agent) runs under the session lock, before anything is released or
//! written.

use std::collections::{BTreeSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clients::SessionClient;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{
    HarnessEntry, HarnessState, III, describe_all, find_described, namespace_of, session_harness,
    turn_registered,
};
use crate::types::message::AgentMessage;
use crate::types::turn::TurnStatus;

pub const SWITCH_ID: &str = "harness::switch";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SwitchRequest {
    /// The chat to move.
    pub session_id: String,
    /// The harness to move it to: an id from harness::harnesses::list.
    pub harness: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SwitchResponse {
    /// The chat to move.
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
    let running = super::ext_turn::get_record(deps, id)
        .await?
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
    if crate::ask_store::open_count(deps, id).await? > 0 {
        return Err(refuse(
            "open_card",
            "This chat has a question or permission card waiting for an answer. Answer or dismiss it, then switch.".into(),
        ));
    }
    let now = AgentMessage::now_ms();
    // A spent wake still stored may be claimed and waiting on this lock to deliver.
    let mut wakes: Vec<_> = deps
        .bindings()
        .await
        .list_for_owner(id)
        .await?
        .into_iter()
        .filter(|b| {
            b.observer_id.is_some() && !matches!(b.lifecycle.expires_at, Some(at) if now >= at)
        })
        .collect();
    if !wakes.is_empty() {
        wakes.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let mut labels = wakes
            .iter()
            .take(3)
            .map(|b| {
                super::observers_list::binding_label(b)
                    .or(b.source.as_ref().map(|s| s.function_id.as_str()))
                    .unwrap_or(&b.id)
            })
            .collect::<Vec<_>>()
            .join(", ");
        if wakes.len() > 3 {
            labels.push_str(&format!(" and {} more", wakes.len() - 3));
        }
        return Err(refuse(
            "armed_wake",
            format!(
                "This chat has observers that would wake it: {labels}. Remove them in the chat's observers panel, then switch."
            ),
        ));
    }
    if working_descendant(&session, id).await? {
        return Err(refuse(
            "subagent_working",
            "A sub-agent of this chat is still working. Wait for it to finish or stop it, then switch.".into(),
        ));
    }

    Ok(SwitchResponse {
        session_id: req.session_id.clone(),
        from,
        to: req.harness.clone(),
    })
}

#[cfg(test)]
#[path = "switch_tests.rs"]
mod tests;

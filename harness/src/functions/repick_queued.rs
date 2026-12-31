//! `harness::repick_queued`: the person picked another model, effort or speed for the
//! conversation, and what waits in the queue runs on it too. Only a message whose send said
//! that its model is the conversation's (`options.model_follows`): one that was sent with a
//! model of its own keeps that. Folder, limits, functions and the rest of a send stay.
//!
//! A message that joins the running turn of iii's own loop has no model of its own, so there
//! is nothing to change in it.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::TurnOpts;
use crate::functions::harnesses::{Route, resolve_route};
use crate::functions::resume::Picked;
use crate::functions::send::{MessageInput, SendOptions, SendRequest};
use crate::functions::send_queued::claim;
use crate::stands_alone::Picks;
use crate::state::{QueuedMessage, enqueue_message, list_queued};
use crate::{held_queue, side_chat};

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RepickQueuedRequest {
    pub session_id: String,
    /// The harness the model was picked for, as in `harness::send`: refused with
    /// `harness_mismatch` when the session runs in another one. Absent: the session's own.
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(flatten)]
    pub picked: Picked,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RepickQueuedResponse {
    /// The waiting messages that run on something else now than before.
    pub changed: usize,
}

pub async fn handle(
    deps: &Deps,
    req: RepickQueuedRequest,
) -> Result<RepickQueuedResponse, HarnessError> {
    let session_id = req.session_id.as_str();
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    let (route, stored) = resolve_route(deps, req.harness.as_deref(), Some(session_id)).await?;
    if let Some(stored) = &stored {
        super::send::ensure_writable(&stored.metadata, session_id)?;
    }
    let foreign = matches!(route, Route::Foreign(_));
    if !foreign {
        // The model of a side chat that consults is a setting, which a send changes.
        if side_chat::consult::record(deps, session_id)
            .await?
            .is_some()
        {
            return Ok(RepickQueuedResponse::default());
        }
        if let Some(lock) = side_chat::load_lock(deps, session_id).await? {
            side_chat::check_lock(&lock, &as_a_send(&req))?;
        }
    }
    let mut changed = Vec::new();
    let done = change(deps, session_id, &req.picked, foreign, &mut changed).await;
    // Also those before one that could not be written.
    held_queue::announce(deps, &changed).await;
    done.map(|()| RepickQueuedResponse {
        changed: changed.len(),
    })
}

async fn change(
    deps: &Deps,
    session_id: &str,
    picked: &Picked,
    foreign: bool,
    changed: &mut Vec<QueuedMessage>,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    for row in list_queued(&deps.iii, session_id, timeout).await? {
        if repicked(&row, picked, foreign).is_none() {
            continue;
        }
        // Gone once a turn has taken it. Otherwise as it is by now: held or edited, it still
        // follows.
        let Some((row, _claimed)) = claim(deps, session_id, &row.entry_id, foreign).await? else {
            continue;
        };
        if let Some(next) = repicked(&row, picked, foreign) {
            enqueue_message(&deps.iii, &next, timeout).await?;
            changed.push(next);
        }
    }
    Ok(())
}

/// `row` on what was picked. `None`: it does not follow, or runs on that already.
fn repicked(row: &QueuedMessage, picked: &Picked, foreign: bool) -> Option<QueuedMessage> {
    if !row.model_follows {
        return None;
    }
    let mut next = row.clone();
    match foreign {
        true => into_turn_opts(next.turn_opts.as_mut()?, picked),
        false => {
            // A `/compact` reads no effort.
            let effort = row.alone.is_none();
            into_picks(next.picks.as_mut()?, picked, effort);
        }
    }
    (next != *row).then_some(next)
}

/// As `harness::resume` does for the turn that goes on (`send::next_turn_options`).
fn into_picks(picks: &mut Picks, picked: &Picked, effort: bool) {
    if let Some(model) = &picked.model {
        picks.model = model.clone();
        picks.provider = picked.provider.clone();
    } else if picked.provider.is_some() {
        picks.provider = picked.provider.clone();
    }
    if effort && picked.names_effort() {
        picks.thinking_level = picked.thinking_level;
        // The account is the harness's to resolve, as in a send.
        picks.provider_options = crate::accounts::without_account(picked.provider_options.as_ref());
    }
}

/// As `harness::resume` does in another harness (`ext_turn::go_on`).
fn into_turn_opts(opts: &mut TurnOpts, picked: &Picked) {
    if picked.model.is_some() {
        opts.model = picked.model.clone();
        opts.provider = picked.provider.clone();
    }
    if picked.names_effort() {
        opts.thinking_level = picked.thinking_level;
    }
}

/// What was picked as a send would name it, for the checks a send makes.
fn as_a_send(req: &RepickQueuedRequest) -> SendRequest {
    let picked = req.picked.clone();
    SendRequest {
        session_id: Some(req.session_id.clone()),
        message: MessageInput::Text(String::new()),
        model: picked.model,
        provider: picked.provider,
        idempotency_key: None,
        session: None,
        options: Some(SendOptions {
            thinking_level: picked.thinking_level,
            provider_options: picked.provider_options,
            ..Default::default()
        }),
        harness: req.harness.clone(),
    }
}

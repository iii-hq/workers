//! What a person does about a chat's wait for its usage limit: the functions
//! clients call, Stop, and the Chat setting.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AskedBy, LimitWait, Wait, WaitState, account, decide, store};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;
use crate::types::turn::{TurnFailure, TurnStatus};

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct LimitsListRequest {
    /// Only this chat's.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct LimitsListResponse {
    /// The one that hit its limit first comes first.
    pub waits: Vec<LimitWait>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct CarryOnRequest {
    pub session_id: String,
    /// The failed turn the person saw (`turn_id` of the wait).
    pub turn_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct DontWaitRequest {
    pub session_id: String,
}

/// What `harness::status` says of a chat that carries on by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingForLimit {
    /// When it starts next (epoch ms). A try the limit refuses moves it; in
    /// the past, something else holds the chat.
    pub until_ms: i64,
    /// The provider named that time. False: the chat tries again after 2, 5
    /// and 15 minutes.
    pub provider_named: bool,
}

/// Whether the chat carries on by itself after its failed turn `turn_id`, and
/// when. The turn that tries it is another one, so `None` for that.
pub(crate) async fn waiting(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    status: TurnStatus,
) -> Result<Option<WaitingForLimit>, HarnessError> {
    if status != TurnStatus::Failed || !deps.limit_waits.has(session_id) {
        return Ok(None);
    }
    let wait = store::get(deps, session_id).await?;
    Ok(wait
        .map(|wait| wait.shown)
        .filter(|wait| wait.state == WaitState::Waiting)
        .filter(|wait| wait.turn_id == turn_id)
        .and_then(|wait| {
            Some(WaitingForLimit {
                until_ms: wait.due_at_ms?,
                provider_named: wait.step.is_none(),
            })
        }))
}

/// [`waiting`] for the event of the turn's end. Unreadable, the end is told as the last
/// one, as without a wait.
pub(crate) async fn waiting_after(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    status: TurnStatus,
) -> Option<WaitingForLimit> {
    let mut tries = store::Tries::new();
    loop {
        match waiting(deps, session_id, turn_id, status).await {
            Ok(waits) => return waits,
            Err(error) if tries.again(&error).await => {}
            Err(error) => {
                tracing::warn!(session_id, %error, "could not read whether a chat waits for its usage limit");
                return None;
            }
        }
    }
}

/// Whether what a failed turn left behind can be told already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndNoted {
    Yes,
    /// Now it is: read the turn again, another may have followed.
    Since,
    /// Something still holds the session: it is not over yet.
    NotYet,
}

/// A turn is stored as failed a moment before what the chat does about it is, or
/// before the next message starts, all under the session's lock. Whoever asks in
/// between waits for that here, not for long.
pub(crate) async fn end_noted(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    status: TurnStatus,
    failure: Option<&TurnFailure>,
) -> Result<EndNoted, HarnessError> {
    let known = deps.limit_waits.has(session_id);
    let at_limit = failure.is_some_and(|failure| failure.code == crate::accounts::USAGE_LIMIT_CODE);
    if status != TurnStatus::Failed || !(known || at_limit) {
        return Ok(EndNoted::Yes);
    }
    if known
        && let Some(wait) = store::get(deps, session_id).await?
        && wait.shown.turn_id == turn_id
    {
        return Ok(EndNoted::Yes);
    }
    let lock = deps.locks.guard(session_id);
    Ok(match tokio::time::timeout(END_NOTED_WITHIN, lock).await {
        Ok(_) => EndNoted::Since,
        Err(_) => EndNoted::NotYet,
    })
}

const END_NOTED_WITHIN: Duration = Duration::from_secs(2);

pub async fn list(deps: &Deps, req: LimitsListRequest) -> Result<LimitsListResponse, HarnessError> {
    let waits: Vec<Wait> = match &req.session_id {
        Some(session_id) => store::get(deps, session_id).await?.into_iter().collect(),
        None => store::all(deps).await?,
    };
    Ok(LimitsListResponse {
        waits: waits.into_iter().map(|wait| wait.shown).collect(),
    })
}

pub async fn carry_on(deps: &Deps, req: CarryOnRequest) -> Result<LimitWait, HarnessError> {
    let session_id = req.session_id.as_str();
    let refuse = |code: &str, message: &str| {
        HarnessError::rejected(code, message, json!({ "session_id": session_id }))
    };
    let changed = || {
        refuse(
            "limit_changed",
            "The conversation no longer stands at that usage limit.",
        )
    };
    let last = crate::child_report::read_child(deps, session_id, None).await?;
    let picked = match &last {
        Some(last) => account::next_account(deps, last).await.ok().flatten(),
        None => None,
    };
    let now = AgentMessage::now_ms();
    let wait = store::update(deps, session_id, |wait| {
        let seen = wait.filter(|wait| wait.shown.turn_id == req.turn_id);
        let mut wait = seen.cloned().ok_or_else(changed)?;
        if !wait.shown.can_carry_on {
            return Err(refuse(
                "unsupported_by_harness",
                "This conversation can't carry on by itself.",
            ));
        }
        if !decide::wait_for_reset(&mut wait, AskedBy::Person, now) {
            return Err(refuse(
                "limit_is_back",
                "There is no time left to wait for. Try again now.",
            ));
        }
        // They look at the chat as it is now, and count from here.
        wait.picked = picked.clone().or(wait.picked);
        wait.person_said_no = false;
        wait.asked_meanwhile = wait.shown.trying.is_some();
        wait.refused = 0;
        Ok(Some(wait))
    })
    .await?;
    wait.map(|wait| wait.shown).ok_or_else(changed)
}

pub async fn dont_wait(
    deps: &Deps,
    req: DontWaitRequest,
) -> Result<Option<LimitWait>, HarnessError> {
    let wait = refuse_wait(deps, &req.session_id, None).await?;
    Ok(wait.map(|wait| wait.shown))
}

/// `harness::stop` on the chat, or on one above it, is the same. The caller
/// makes sure that no turn is just ending into a wait this would miss. One that
/// names a turn (`turn_id`) means this wait only when that turn failed into it.
/// An error: the chat still waits, and would start by itself.
pub(crate) async fn stopped(
    deps: &Deps,
    session_id: &str,
    turn_id: Option<&str>,
) -> Result<(), HarnessError> {
    if deps.limit_waits.has(session_id) {
        refuse_wait(deps, session_id, turn_id).await?;
    }
    Ok(())
}

async fn refuse_wait(
    deps: &Deps,
    session_id: &str,
    turn_id: Option<&str>,
) -> Result<Option<Wait>, HarnessError> {
    leave(deps, session_id, WaitState::Off, |wait| {
        let meant = turn_id.is_none_or(|id| id == wait.shown.turn_id);
        wait.person_said_no |= meant;
        meant
    })
    .await
}

/// The Chat setting `limits.carry_on` was switched. Off: those that wait
/// because of it stop. On: those whose limit is still ahead wait from now on,
/// but not where the person said no; one that is back already does not start.
/// An error when one of them could not be changed, after all the others.
pub(crate) async fn setting_changed(deps: &Deps, carry_on: bool) -> Result<(), HarnessError> {
    let mut all = Ok(());
    for wait in store::all(deps).await? {
        let session_id = wait.shown.session_id;
        let changed = if carry_on {
            let now = AgentMessage::now_ms();
            store::update(deps, &session_id, |wait| {
                Ok(wait.cloned().map(|mut wait| {
                    if wait.shown.state == WaitState::Off
                        && wait.shown.can_carry_on
                        && !wait.person_said_no
                    {
                        decide::wait_for_reset(&mut wait, AskedBy::Setting, now);
                    }
                    wait
                }))
            })
            .await
        } else {
            leave(deps, &session_id, WaitState::Off, |wait| {
                wait.shown.state == WaitState::Waiting && wait.shown.by == AskedBy::Setting
            })
            .await
        };
        if let Err(error) = changed {
            tracing::warn!(%session_id, %error, "could not switch a chat's wait for its usage limit");
            all = Err(error);
        }
    }
    all
}

/// Where `applies` says so, the chat no longer starts by itself, and `state`
/// says why. The conversation that started it as a sub-agent waited along, so
/// it is told.
pub(super) async fn leave(
    deps: &Deps,
    session_id: &str,
    state: WaitState,
    applies: impl Fn(&mut Wait) -> bool,
) -> Result<Option<Wait>, HarnessError> {
    let mut waited = false;
    let mut after = String::new();
    let wait = store::update_for_sure(deps, session_id, |wait| {
        let Some(mut wait) = wait.cloned() else {
            return Ok(None);
        };
        after.clone_from(&wait.shown.turn_id);
        let was = wait.shown.state;
        if applies(&mut wait) {
            decide::end_wait(&mut wait, state);
        }
        waited |= was == WaitState::Waiting && wait.shown.state != was;
        Ok(Some(wait))
    })
    .await;
    // Also after a write that failed, which may be there all the same: this looks again,
    // and says nothing while the chat still waits.
    if waited {
        crate::child_report::tell_held_end(deps, session_id, Some(after));
    }
    wait
}

//! What a person does about a chat's wait for its usage limit: the functions
//! clients call, Stop, and the Chat setting.

use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::check::CheckRequest;
use super::{AskedBy, LimitWait, NotReady, Wait, WaitState, account, check, decide, store};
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
    /// The chats a send asked to carry on (`options.carry_on`) whose provider is
    /// away or wants a sign-in (`reason`), the first one first. Absent for none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub provider_waits: Vec<LimitWait>,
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
    /// Only a wait this one asked for; any, when absent.
    #[serde(default)]
    pub by: Option<AskedBy>,
}

/// What `harness::status` says of a chat that carries on by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingForLimit {
    /// When it starts next (epoch ms). A try the limit refuses moves it; in
    /// the past, something else holds the chat.
    pub until_ms: i64,
    /// The provider named that time. False: the chat tries again after 2, 5
    /// and 15 minutes, and one a send asked to carry on after 30 and then every
    /// hour, for a day.
    pub provider_named: bool,
    /// When the chat began to wait (epoch ms).
    pub since_ms: i64,
    /// How often it has tried again in vain.
    pub tries: u32,
}

/// What `harness::status` says of a chat that carries on by itself once its
/// provider answers, or somebody has signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingForProvider {
    /// `provider_away` or `signed_out`.
    pub reason: NotReady,
    /// When it tries next (epoch ms); in the past, something else holds the chat.
    pub until_ms: i64,
    /// When the chat began to wait (epoch ms).
    pub since_ms: i64,
    /// How often it has tried again in vain: 0 after the first failure.
    pub tries: u32,
}

/// What a chat waits for that carries on by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitsFor {
    Limit(WaitingForLimit),
    Provider(WaitingForProvider),
}

impl WaitsFor {
    fn of(wait: &LimitWait) -> Option<Self> {
        let until_ms = wait.due_at_ms?;
        let (since_ms, tries) = (wait.since_ms, wait.tries);
        Some(if wait.reason.is_limit() {
            Self::Limit(WaitingForLimit {
                until_ms,
                provider_named: wait.step.is_none(),
                since_ms,
                tries,
            })
        } else {
            Self::Provider(WaitingForProvider {
                reason: wait.reason,
                until_ms,
                since_ms,
                tries,
            })
        })
    }

    /// As the two fields of a report or an event, of which one is there.
    pub(crate) fn fields(
        waits: Option<Self>,
    ) -> (Option<WaitingForLimit>, Option<WaitingForProvider>) {
        match waits {
            Some(Self::Limit(limit)) => (Some(limit), None),
            Some(Self::Provider(provider)) => (None, Some(provider)),
            None => (None, None),
        }
    }
}

/// Whether the chat carries on by itself after its failed turn `turn_id`, and
/// when. The turn that tries it is another one, so `None` for that.
pub(crate) async fn waiting(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    status: TurnStatus,
) -> Result<Option<WaitsFor>, HarnessError> {
    if status != TurnStatus::Failed || !deps.limit_waits.has(session_id) {
        return Ok(None);
    }
    let wait = store::get(deps, session_id).await?;
    Ok(wait
        .map(|wait| wait.shown)
        .filter(|wait| wait.state == WaitState::Waiting)
        .filter(|wait| wait.turn_id == turn_id)
        .and_then(|wait| WaitsFor::of(&wait)))
}

/// [`waiting`] for the event of the turn's end. Unreadable, the end is told as the last
/// one, as without a wait.
pub(crate) async fn waiting_after(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    status: TurnStatus,
) -> Option<WaitsFor> {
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
    asked_by_send: bool,
) -> Result<EndNoted, HarnessError> {
    let known = deps.limit_waits.has(session_id);
    let at_limit = failure.is_some_and(|failure| failure.code == crate::accounts::USAGE_LIMIT_CODE);
    if status != TurnStatus::Failed || !(known || at_limit || asked_by_send) {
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
    let (waits, provider_waits) = waits
        .into_iter()
        .map(|wait| wait.shown)
        .partition(|wait| wait.reason.is_limit());
    Ok(LimitsListResponse {
        waits,
        provider_waits,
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
        Some(last) => account::next_account(deps, last)
            .await
            .ok()
            .flatten()
            .map(|account| account.id),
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
    let wait = refuse_wait(deps, &req.session_id, |wait| {
        req.by.is_none_or(|by| by == wait.shown.by)
    })
    .await?;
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
        refuse_wait(deps, session_id, |wait| {
            turn_id.is_none_or(|id| id == wait.shown.turn_id)
        })
        .await?;
    }
    Ok(())
}

async fn refuse_wait(
    deps: &Deps,
    session_id: &str,
    is_meant: impl Fn(&Wait) -> bool,
) -> Result<Option<Wait>, HarnessError> {
    leave(deps, session_id, WaitState::Off, |wait| {
        let meant = is_meant(wait);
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

/// Whether the chat waits because a send asked for it: whoever starts the answer
/// meanwhile starts it for that send too.
pub(crate) async fn for_a_send(deps: &Deps, session_id: &str) -> bool {
    if !deps.limit_waits.has(session_id) {
        return false;
    }
    let wait = store::get(deps, session_id).await.ok().flatten();
    wait.is_some_and(|wait| {
        wait.shown.state == WaitState::Waiting && wait.shown.by == AskedBy::Send
    })
}

/// Whether the chat that waits runs on `provider`. A send may name only the model, as a
/// schedule's does: then it is the one llm-router picks for it. Where that can't be told,
/// yes: one try too many is better than an hour of waiting for nothing.
async fn runs_on(deps: &Deps, shown: &LimitWait, provider: &str) -> bool {
    let (mut own, mut model) = (shown.provider.clone(), shown.model.clone());
    check::part(&mut own, &mut model);
    match (own, model) {
        (Some(own), _) => own == provider,
        (None, Some(model)) if shown.harness.is_none() => {
            let picked = deps.router().await.models_get(None, &model).await;
            picked.is_none_or(|picked| picked.provider == provider)
        }
        _ => false,
    }
}

/// llm-router says that `provider` was registered or is there again, or looked for its
/// models (`op`). The chats that wait for a sign-in there look again now. A look that
/// failed is no sign-in: some providers look every few minutes.
pub(crate) async fn sign_in_changed(deps: &Deps, provider: &str, op: &str) {
    if !deps.limit_waits.any() {
        return;
    }
    let waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read the chats that wait for a sign-in");
            return;
        }
    };
    let signed_out = |wait: &Wait| wait.shown.reason == NotReady::SignedOut;
    if !waits.iter().any(signed_out)
        || op == "discovery" && !deps.router().await.discovery_worked(provider).await
    {
        return;
    }
    let now = AgentMessage::now_ms();
    for wait in waits.iter().filter(|wait| signed_out(wait)) {
        let shown = &wait.shown;
        if !runs_on(deps, shown, provider).await {
            continue;
        }
        let looked = store::update(deps, &shown.session_id, |wait| {
            Ok(wait.cloned().map(|mut wait| {
                decide::signed_in(&mut wait, now);
                wait
            }))
        });
        if let Err(error) = looked.await {
            tracing::warn!(session_id = %shown.session_id, %error, "could not wake a chat that waits for a sign-in");
        }
    }
}

/// A default changed: only waits that follow that family's rule become due.
pub(crate) async fn default_changed(deps: &Deps, family: &str) {
    if !deps.limit_waits.any() {
        return;
    }
    let waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read chats waiting for an account rule");
            return;
        }
    };
    for wait in waits {
        if wait.shown.state != WaitState::Waiting
            || !wait.shown.reason.is_limit()
            || !wait.shown.can_carry_on
            || wait.shown.trying.is_some()
        {
            continue;
        }
        let session_id = &wait.shown.session_id;
        let looked = async {
            let Some(last) = crate::child_report::read_child(deps, session_id, None).await? else {
                return Ok::<(), HarnessError>(());
            };
            let next = account::next_account(deps, &last).await?;
            if next
                .as_ref()
                .is_none_or(|account| account.family() != family)
                || !account::follows_rule(deps, &wait, next.as_ref()).await?
            {
                return Ok(());
            }
            let now = AgentMessage::now_ms();
            store::update(deps, session_id, |current| {
                Ok(current.cloned().map(|mut current| {
                    // A turn or a press may have changed the wait while we read.
                    if current == wait {
                        decide::default_changed(&mut current, true, now);
                    }
                    current
                }))
            })
            .await?;
            deps.limit_waits.look_again();
            Ok(())
        }
        .await;
        if let Err(error) = looked {
            tracing::warn!(%session_id, %error, "could not follow a waiting chat's account rule");
        }
    }
}

/// A turn of the chat `session_id`, begun at `began`, got an answer on what `ran` names.
/// The chats that wait for the same limit look again now, if they met it before that.
pub(super) async fn room_again(deps: &Deps, session_id: &str, ran: CheckRequest, began: i64) {
    if !deps.limit_waits.any() {
        return;
    }
    let waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read the chats that wait for a usage limit");
            return;
        }
    };
    let now = AgentMessage::now_ms();
    let told = |wait: &Wait| {
        let mut after = wait.clone();
        decide::room_again(&mut after, began, now);
        wait.shown.session_id != session_id && after != *wait
    };
    let waits = waits.into_iter().filter(told).collect();
    for wait in check::on_the_same(deps, waits, ran).await {
        let shown = &wait.shown;
        let looked = store::update(deps, &shown.session_id, |wait| {
            Ok(wait.cloned().map(|mut wait| {
                decide::room_again(&mut wait, began, now);
                wait
            }))
        });
        if let Err(error) = looked.await {
            tracing::warn!(session_id = %shown.session_id, %error, "could not tell a chat at its usage limit that there is room again");
        }
    }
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

//! Whether an answer would run into a usage limit the harness knows of, for
//! those who start chats by the clock.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{LimitWait, Wait, WaitState, store};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CheckRequest {
    /// The chat that would get the message; absent for a new one. Its own last
    /// answer decides, unless the message would run on something else than that
    /// answer did.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The harness it would run in; absent for iii's own.
    #[serde(default)]
    pub harness: Option<String>,
    /// With `model`: what the message would run on.
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// The account it would run on, where its harness or provider has several.
    #[serde(default)]
    pub account: Option<String>,
    /// When an answer last got through there (epoch ms), as the caller knows: a
    /// limit met before that is lifted.
    #[serde(default)]
    pub answered_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResponse {
    /// False: a message sent now would meet what `reason` says. True also when
    /// the harness knows of nothing, which is no promise.
    pub ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<NotReady>,
    /// When to ask again (epoch ms), always ahead. Absent: nobody knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
    /// The provider named `until_ms`; else it is the harness's own next try.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub provider_named: bool,
    /// When the limit was last met (epoch ms). With `ready`: nobody said when
    /// it is back, so it may still hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub met_at_ms: Option<i64>,
    /// What stands at the limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// Why a message would not get an answer now. More reasons may follow: treat one
/// you don't know as not ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotReady {
    /// The provider's usage limit.
    Limit,
}

const READY: CheckResponse = CheckResponse {
    ready: true,
    reason: None,
    until_ms: None,
    provider_named: false,
    met_at_ms: None,
    provider: None,
    account: None,
};

fn at_limit(wait: &Wait, until_ms: Option<i64>, provider_named: bool) -> CheckResponse {
    CheckResponse {
        ready: false,
        reason: Some(NotReady::Limit),
        until_ms,
        provider_named: provider_named && until_ms.is_some(),
        met_at_ms: Some(wait.met_at_ms()),
        provider: wait.shown.provider.clone(),
        account: wait.shown.account.clone(),
    }
}

/// A chat that waits is not ready also when its time has passed: something else
/// holds it, and a message would not find it free.
fn of_waiting(wait: &Wait, now: i64) -> CheckResponse {
    let due = wait.shown.due_at_ms.filter(|at| *at > now);
    at_limit(wait, due, wait.shown.step.is_none())
}

/// What the limits met with the same model on the same account say. The latest
/// time ahead counts: a week can be used up behind the five hours. Without one
/// nobody knows whether the limit still holds: only a message tells.
fn of_met<'a>(
    waits: impl Iterator<Item = &'a Wait>,
    answered_at_ms: Option<i64>,
    now: i64,
) -> CheckResponse {
    let lifted = |wait: &&Wait| answered_at_ms.is_some_and(|at| wait.met_at_ms() <= at);
    let (timed, untimed): (Vec<_>, Vec<_>) = waits
        .filter(|wait| !lifted(wait))
        .partition(|wait| wait.shown.resets_at_ms.is_some());
    let last = timed.into_iter().max_by_key(|wait| wait.shown.resets_at_ms);
    match last.filter(|wait| wait.shown.resets_at_ms > Some(now)) {
        Some(wait) => at_limit(wait, wait.shown.resets_at_ms, true),
        None => CheckResponse {
            met_at_ms: untimed.into_iter().map(Wait::met_at_ms).max(),
            ..READY
        },
    }
}

/// Whether the message would surely run on something else than the chat's last
/// answer. A name missing on either side is not certain.
fn elsewhere(shown: &LimitWait, req: &CheckRequest) -> bool {
    let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
    differ(&shown.provider, &req.provider)
        || differ(&shown.model, &req.model)
        || differ(&shown.account, &req.account)
}

/// Whether the limit is certainly the one the message would meet. An account
/// unknown on either side is not certain.
fn same(shown: &LimitWait, req: &CheckRequest) -> bool {
    req.provider.is_some()
        && req.model.is_some()
        && shown.provider == req.provider
        && shown.model == req.model
        && shown.harness == req.harness
        && shown.account == req.account
}

fn answer(waits: &[Wait], mut req: CheckRequest, now: i64) -> CheckResponse {
    let of_chat = |wait: &&Wait| Some(&wait.shown.session_id) == req.session_id.as_ref();
    if let Some(wait) = waits.iter().find(of_chat) {
        if wait.shown.state == WaitState::Waiting {
            return of_waiting(wait, now);
        }
        if !elsewhere(&wait.shown, &req) {
            return of_met(std::iter::once(wait), req.answered_at_ms, now);
        }
        req.harness = req.harness.or_else(|| wait.shown.harness.clone());
    }
    let met = waits.iter().filter(|wait| same(&wait.shown, &req));
    of_met(met, req.answered_at_ms, now)
}

pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let waits = store::all(deps).await?;
    Ok(answer(&waits, req, AgentMessage::now_ms()))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

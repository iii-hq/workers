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
    /// The chat that would get the message. Its own last answer decides, and
    /// the other fields are not read.
    #[serde(default)]
    pub session_id: Option<String>,
    /// For a new chat: the harness it would run in; absent for iii's own.
    #[serde(default)]
    pub harness: Option<String>,
    /// For a new chat, with `model`: what it would run on.
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// For a new chat: the account it would run on, where its harness or
    /// provider has several.
    #[serde(default)]
    pub account: Option<String>,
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
    provider: None,
    account: None,
};

fn at_limit(wait: &LimitWait, until_ms: Option<i64>, provider_named: bool) -> CheckResponse {
    CheckResponse {
        ready: false,
        reason: Some(NotReady::Limit),
        until_ms,
        provider_named: provider_named && until_ms.is_some(),
        provider: wait.provider.clone(),
        account: wait.account.clone(),
    }
}

/// A chat with a wait of its own. One that waits is not ready also when its time
/// has passed: something else holds it, and a message would not find it free.
fn of_chat(wait: &Wait, now: i64) -> CheckResponse {
    let shown = &wait.shown;
    let ahead = |at: Option<i64>| at.filter(|at| *at > now);
    if shown.state == WaitState::Waiting {
        return at_limit(shown, ahead(shown.due_at_ms), shown.step.is_none());
    }
    match ahead(shown.resets_at_ms) {
        Some(at) => at_limit(shown, Some(at), true),
        // Nobody knows whether the limit still holds: only a message tells.
        None => READY,
    }
}

/// A new chat: another one hit the limit with the same model on the same
/// account, and the provider's time is still ahead. The latest of them counts:
/// a week can be used up behind the five hours. One whose account is unknown on
/// either side is not certain, and says nothing.
fn of_new_chat(waits: &[Wait], req: &CheckRequest, now: i64) -> CheckResponse {
    let (Some(provider), Some(model)) = (&req.provider, &req.model) else {
        return READY;
    };
    let same = |wait: &&LimitWait| {
        wait.harness == req.harness
            && wait.provider.as_ref() == Some(provider)
            && wait.model.as_ref() == Some(model)
            && wait.account == req.account
            && wait.resets_at_ms.is_some_and(|at| at > now)
    };
    let shown = waits.iter().map(|wait| &wait.shown);
    let last = shown.filter(same).max_by_key(|wait| wait.resets_at_ms);
    last.map_or(READY, |wait| at_limit(wait, wait.resets_at_ms, true))
}

pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let now = AgentMessage::now_ms();
    if let Some(session_id) = &req.session_id {
        let wait = store::get(deps, session_id).await?;
        return Ok(wait.map_or(READY, |wait| of_chat(&wait, now)));
    }
    Ok(of_new_chat(&store::all(deps).await?, &req, now))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

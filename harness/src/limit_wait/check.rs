//! Whether an answer would run into a usage limit the harness knows of, for
//! those who start chats by the clock.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{LimitWait, Trier, Wait, WaitState, store};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::III;
use crate::types::message::{AgentMessage, ErrorDetails};

/// The limit of five hours, which is one for the whole account but for [`PER_GROUP`].
const FIVE_HOUR: &str = "five_hour";

/// Antigravity, as a provider and as a harness: an account has a limit of five hours for
/// each of its two groups of models, and an error doesn't say of which one it is.
const PER_GROUP: [&str; 2] = ["antigravity", "acp-antigravity"];

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct CheckRequest {
    /// The chat that would get the message; absent for a new one. One that
    /// failed at a limit is taken to run on what it ran on then, where the other
    /// fields don't say.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The harness it would run in; absent or `iii` for iii's own.
    #[serde(default)]
    pub harness: Option<String>,
    /// With `model`: what the message would run on. `model` may name both, as in a
    /// send: `provider::model`.
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    /// The account it would run on, where its harness or provider has several.
    #[serde(default)]
    pub account: Option<String>,
    /// When an answer last got through there (epoch ms), as far as the caller
    /// knows: a limit met by then is lifted.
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
    /// Another one than asked for: the chat waits, and its own wait goes first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// Why a message would not get an answer now. More reasons may follow: treat one
/// you don't know as not ready.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotReady {
    /// The provider's usage limit.
    #[default]
    Limit,
    /// The provider gave no answer: it is down, busy or can't be reached.
    ProviderAway,
    /// It wants a new sign-in, or a key that works.
    SignedOut,
}

impl NotReady {
    pub(super) fn is_limit(&self) -> bool {
        *self == Self::Limit
    }
}

const READY: CheckResponse = CheckResponse {
    ready: true,
    reason: None,
    until_ms: None,
    provider_named: false,
    met_at_ms: None,
    provider: None,
    model: None,
    account: None,
};

fn not_ready(wait: &Wait, until_ms: Option<i64>, provider_named: bool) -> CheckResponse {
    CheckResponse {
        ready: false,
        reason: Some(wait.shown.reason),
        until_ms,
        provider_named: provider_named && until_ms.is_some(),
        met_at_ms: Some(wait.met_at_ms()),
        provider: wait.shown.provider.clone(),
        model: wait.shown.model.clone(),
        account: wait.shown.account.clone(),
    }
}

/// A chat that waits is not ready also when its time has passed: something else
/// holds it, and a message would not find it free.
fn of_waiting(wait: &Wait, now: i64) -> CheckResponse {
    let due = wait.shown.due_at_ms.filter(|at| *at > now);
    not_ready(wait, due, wait.shown.step.is_none())
}

/// What the limits met with the same model on the same account say. The latest
/// time ahead counts: a week can be used up behind the five hours. Without one
/// nobody knows whether the limit still holds: only a message tells. A provider that
/// was away for another chat, or wanted a sign-in, says nothing of a limit, nor does a limit
/// met so long ago that none lasts until now.
fn of_met<'a>(
    waits: impl Iterator<Item = &'a Wait>,
    answered_at_ms: Option<i64>,
    now: i64,
) -> CheckResponse {
    let lifted =
        |wait: &&Wait| wait.has_room() || answered_at_ms.is_some_and(|at| wait.met_at_ms() <= at);
    let (timed, untimed): (Vec<_>, Vec<_>) = waits
        .filter(|wait| wait.shown.reason.is_limit() && !lifted(wait))
        .filter(|wait| wait.holds_until() > now)
        .partition(|wait| wait.shown.resets_at_ms.is_some());
    let last = timed.into_iter().max_by_key(|wait| wait.shown.resets_at_ms);
    match last {
        Some(wait) => not_ready(wait, wait.shown.resets_at_ms, true),
        None => CheckResponse {
            met_at_ms: untimed.into_iter().map(Wait::met_at_ms).max(),
            ..READY
        },
    }
}

/// A send may name a model as `provider::model`, and its record keeps that. Here the two
/// stand apart, or the same model would look like another one.
pub(super) fn part(provider: &mut Option<String>, model: &mut Option<String>) {
    let parts = model.as_deref().and_then(|name| name.split_once("::"));
    let Some((named, rest)) = parts.filter(|(named, _)| {
        !named.is_empty()
            && provider
                .as_deref()
                .is_none_or(|provider| provider == *named)
    }) else {
        return;
    };
    let parted = (Some(named.to_string()), Some(rest.to_string()));
    (*provider, *model) = parted;
}

/// Whether the limit `shown` met holds for `model` too: it is that model's own, or one of
/// the whole account. Only a five-hour limit surely is: a weekly one can be of a single
/// model, and the others then still have room. So they may at a provider that counts five
/// hours for a group of models.
fn holds_for(shown: &LimitWait, model: &str) -> bool {
    let own = shown.model.as_deref();
    let per_group = [&shown.provider, &shown.harness]
        .into_iter()
        .flatten()
        .any(|name| PER_GROUP.contains(&name.as_str()));
    let of_account = shown.window.as_deref() == Some(FIVE_HOUR) && !per_group;
    own == Some(model) || (own.is_some() && of_account)
}

/// Whether the message would surely run on something else than the chat's last
/// answer. A name missing on either side is not certain.
fn elsewhere(shown: &LimitWait, req: &CheckRequest) -> bool {
    let differ = |a: &Option<String>, b: &Option<String>| a.is_some() && b.is_some() && a != b;
    let model = req.model.as_deref();
    differ(&shown.provider, &req.provider)
        || (shown.model.is_some() && model.is_some_and(|model| !holds_for(shown, model)))
        || differ(&shown.account, &req.account)
}

/// Whether the limit is certainly the one the message would meet. An account
/// that only one side names is not certain.
fn same(shown: &LimitWait, req: &CheckRequest) -> bool {
    let model = req.model.as_deref();
    req.provider.is_some()
        && shown.provider == req.provider
        && model.is_some_and(|model| holds_for(shown, model))
        && shown.harness == req.harness
        && shown.account == req.account
}

/// What is compared, each in its own field.
fn apart(shown: &mut LimitWait) {
    part(&mut shown.provider, &mut shown.model);
}

/// Those of `waits` that are certainly about what `ran` names. A send may name only
/// the model, in iii's own loop: then its provider is the one llm-router picks.
pub(super) async fn on_the_same(deps: &Deps, waits: Vec<Wait>, mut ran: CheckRequest) -> Vec<Wait> {
    part(&mut ran.provider, &mut ran.model);
    let mut picked = None;
    let mut found = Vec::new();
    for wait in waits {
        let mut shown = wait.shown.clone();
        apart(&mut shown);
        if shown.harness != ran.harness {
            continue;
        }
        // The router says it of one model, so only where both ran on the same.
        if shown.model == ran.model
            && shown.harness.is_none()
            && (shown.provider.is_none() || ran.provider.is_none())
        {
            if picked.is_none() {
                let model = ran.model.as_deref().unwrap_or_default();
                let model = deps.router().await.models_get(None, model).await;
                picked = Some(model.map(|model| model.provider));
            }
            let picked = picked.clone().flatten();
            shown.provider = shown.provider.or_else(|| picked.clone());
            ran.provider = ran.provider.or(picked);
        }
        if same(&shown, &ran) {
            found.push(wait);
        }
    }
    found
}

/// The limit that a turn of the chat `session_id`, about to start on what `ran` names,
/// would surely meet: this chat or another one met it, the provider named when it is
/// back, and nobody has got an answer there since. The one that ends last. `None` too
/// for the chat's own try, whose time has come.
pub(crate) async fn known_limit(
    deps: &Deps,
    session_id: &str,
    ran: CheckRequest,
) -> Option<ErrorDetails> {
    let met = known(deps, session_id, ran).await?.shown;
    Some(ErrorDetails {
        usage_limit: true,
        window: met.window,
        resets_at_ms: met.resets_at_ms.and_then(|at| u64::try_from(at).ok()),
    })
}

/// The chat that met the limit of [`known_limit`].
pub(super) async fn known(deps: &Deps, session_id: &str, ran: CheckRequest) -> Option<Wait> {
    if !deps.limit_waits.any() {
        return None;
    }
    // Unreadable, the provider says it.
    let waits = store::all(deps).await.ok()?;
    let own = waits
        .iter()
        .find(|wait| wait.shown.session_id == session_id);
    if own.is_some_and(|wait| wait.shown.trying == Some(Trier::Harness)) {
        return None;
    }
    let now = AgentMessage::now_ms();
    let holds = |wait: &Wait| {
        let ahead = wait.shown.resets_at_ms.is_some_and(|at| at > now);
        wait.shown.reason.is_limit() && ahead && !wait.has_room()
    };
    let waits = waits.into_iter().filter(holds).collect();
    let met = on_the_same(deps, waits, ran).await;
    met.into_iter().max_by_key(|wait| wait.shown.resets_at_ms)
}

fn answer(waits: &[Wait], mut req: CheckRequest, now: i64) -> CheckResponse {
    let mut waits = waits.to_vec();
    for wait in &mut waits {
        apart(&mut wait.shown);
    }
    part(&mut req.provider, &mut req.model);
    let named = req.harness.take().filter(|id| !id.trim().is_empty());
    let foreign = named.clone().filter(|id| id != III);
    let id = req.session_id.clone();
    let of_chat = |wait: &&Wait| Some(&wait.shown.session_id) == id.as_ref();
    // The chat's own limit, unless the message would not meet that one.
    let mut own = waits.iter().find(of_chat);
    let own_harness = own.map(|wait| wait.shown.harness.clone());
    if let Some(wait) = own {
        let shown = &wait.shown;
        if shown.state == WaitState::Waiting {
            return of_waiting(wait, now);
        }
        // Named, `iii` is iii's own loop, not the harness the chat ran in last.
        let moves = named.is_some() && foreign != shown.harness;
        if moves || elsewhere(shown, &req) {
            own = None;
        } else {
            req.provider = req.provider.or_else(|| shown.provider.clone());
            req.model = req.model.or_else(|| shown.model.clone());
            req.account = req.account.or_else(|| shown.account.clone());
        }
    }
    req.harness = match (named, own_harness) {
        (None, Some(harness)) => harness,
        _ => foreign,
    };
    let others = waits.iter().filter(|wait| !of_chat(wait));
    let met = others.filter(|wait| same(&wait.shown, &req)).chain(own);
    of_met(met, req.answered_at_ms, now)
}

pub async fn check(deps: &Deps, req: CheckRequest) -> Result<CheckResponse, HarnessError> {
    let waits = store::all(deps).await?;
    Ok(answer(&waits, req, AgentMessage::now_ms()))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;

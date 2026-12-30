//! The account a chat at its usage limit would go on with.

use serde_json::json;

use super::{AskedBy, Trier, Wait, WaitState, store};
use crate::accounts::{
    AccountSource, Resolved, TurnAccount, TurnResolution, resolve_foreign, resolve_turn,
};
use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::family_of;
use crate::types::message::AgentMessage;
use crate::types::turn::TurnRecord;

pub(crate) const ACCOUNT_CHANGED: &str = "account_changed";
pub(crate) const GONE: &str = "the account of the conversation is not there";

/// The account a turn after `last` would run on if it started now, decided as
/// that turn decides it: the conversation's own, its project's, the default.
/// `None` for none, an error when nobody can say.
pub(super) async fn next_account(
    deps: &Deps,
    last: &ChildTurn,
) -> Result<Option<TurnAccount>, HarnessError> {
    match last {
        ChildTurn::Iii(record) => {
            let mut next = record.clone();
            next.account = None;
            let session = deps.session().await;
            match resolve_turn(deps, &session, &mut next).await? {
                TurnResolution::Unavailable(detail) => Err(HarnessError::Dependency(detail)),
                _ => Ok(next.account),
            }
        }
        ChildTurn::Foreign(record) => {
            let target = record.target();
            let Some(family) = family_of(&target) else {
                return Ok(None);
            };
            match resolve_foreign(deps, &record.session_id, family).await {
                Resolved::None => Ok(None),
                // Its owner is away, likely for a moment: nobody picked this
                // one. Unless the turn ran on it already.
                Resolved::Account(account)
                    if account.source == AccountSource::Fallback
                        && record
                            .account
                            .as_ref()
                            .is_none_or(|ran| ran.id != account.id) =>
                {
                    let away = account.why.unwrap_or_default();
                    Err(HarnessError::Dependency(away))
                }
                Resolved::Account(account) | Resolved::Unknown(account) => Ok(Some(account)),
                Resolved::Unavailable(detail) => Err(HarnessError::Dependency(detail)),
            }
        }
    }
}

/// The account a try is about to run on, next to the one the chat waited with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TryAccount {
    Same,
    /// None, or its family's own sign-in: whoever holds the accounts is away.
    Gone,
    /// The person picked another one.
    Another,
}

/// Whether the person's automatic rule moved the default from the account the chat waits
/// with to `account`, which its next turn would use. Only the latest switch counts.
pub(super) async fn follows_rule(
    deps: &Deps,
    wait: &Wait,
    account: Option<&TurnAccount>,
) -> Result<bool, HarnessError> {
    let Some(account) = account.filter(|account| {
        wait.shown.state == WaitState::Waiting
            && wait.shown.reason.is_limit()
            && wait.shown.can_carry_on
            && account.source == AccountSource::Global
            && wait.picked.as_deref().is_some_and(|id| id != account.id)
    }) else {
        return Ok(false);
    };
    let last = crate::child_report::read_child(deps, &wait.shown.session_id, None).await?;
    let same_family = match &last {
        Some(ChildTurn::Iii(last)) => {
            crate::accounts::runs_on_claude_code(&last.options)
                && account.family() == crate::accounts::PROVIDER
        }
        Some(ChildTurn::Foreign(last)) => family_of(&last.target()) == Some(account.family()),
        None => false,
    };
    if !same_family {
        return Ok(false);
    }
    if let Some(ChildTurn::Iii(last)) = last
        && let Some(parent) = &last.parent
    {
        // A child follows its parent's turn, never the default on its own.
        let timeout = deps.cfg().await.session_timeout_ms;
        let parent =
            crate::state::get_turn_unhydrated(&deps.iii, &parent.session_id, timeout).await?;
        if parent.and_then(|parent| parent.account).as_ref() != Some(account) {
            return Ok(false);
        }
    }
    let (default, last) = if account.family() == crate::accounts::PROVIDER {
        let timeout = deps.cfg().await.session_timeout_ms;
        let listed = crate::accounts_facade::ask(
            deps,
            crate::accounts_facade::tmux::LIST_ID,
            json!({}),
            timeout,
        )
        .await?;
        (
            listed["global"].as_str().map(str::to_string),
            listed["last_switch"].clone(),
        )
    } else {
        let listed = crate::accounts_facade::owner_family(deps, account.family())
            .await
            .map_err(HarnessError::Dependency)?;
        let Some(listed) = listed else {
            return Ok(false);
        };
        (
            listed.default,
            listed
                .switch
                .and_then(|switch| switch.last)
                .unwrap_or_default(),
        )
    };
    Ok(default.as_deref() == Some(account.id.as_str())
        && last["auto"] == true
        && last["from"].as_str() == wait.picked.as_deref()
        && last["to"].as_str() == Some(account.id.as_str()))
}

async fn compare(
    deps: &Deps,
    wait: &Wait,
    account: Option<&TurnAccount>,
) -> Result<TryAccount, HarnessError> {
    if !on_another(wait, account) {
        // It looks early only because the rule had moved it away from this one.
        let too_early = wait
            .rule_early
            .is_some_and(|early| early.due_at_ms > AgentMessage::now_ms());
        return Ok(match too_early {
            true => TryAccount::Another,
            false => TryAccount::Same,
        });
    }
    if account.is_none_or(|account| account.source == AccountSource::Fallback) {
        return Ok(TryAccount::Gone);
    }
    // What a send asked for goes on without the person: they picked this account for
    // that, too.
    let goes_on = wait.shown.by == AskedBy::Send || follows_rule(deps, wait, account).await?;
    Ok(match goes_on {
        true => TryAccount::Same,
        false => TryAccount::Another,
    })
}

/// Whether `account` is not the one the chat waits with.
pub(super) fn on_another(wait: &Wait, account: Option<&TurnAccount>) -> bool {
    account.map(|account| account.id.as_str()) != wait.picked.as_deref()
}

/// Written only for a turn that starts, with a fixed id so a repeated step says it once.
pub(super) async fn switched_notice(
    deps: &Deps,
    wait: &Wait,
    account: &TurnAccount,
    turn_id: &str,
) -> Result<(), HarnessError> {
    let Some(from) = wait.picked.as_deref() else {
        return Ok(());
    };
    let (from, to) = if account.family() == crate::accounts::PROVIDER {
        (
            crate::accounts::account_name(deps, from).await,
            crate::accounts::account_name(deps, &account.id).await,
        )
    } else {
        let listed = crate::accounts_facade::owner_family(deps, account.family())
            .await
            .map_err(HarnessError::Dependency)?;
        let name = listed
            .and_then(|family| {
                family
                    .accounts
                    .into_iter()
                    .find(|account| account.id == from)
            })
            .map(|account| account.name)
            .unwrap_or_else(|| from.to_string());
        (
            name,
            account.name.clone().unwrap_or_else(|| account.id.clone()),
        )
    };
    let message = format!("{from} is at its limit. Carried on with {to}.");
    deps.session()
        .await
        .append_custom(
            &wait.shown.session_id,
            "notice",
            json!({ "reason": "account_switched", "message": message }),
            &format!("e_{turn_id}_account_switched"),
            Some(&json!({ "turn_id": turn_id })),
        )
        .await?;
    Ok(())
}

/// A turn is about to go to another harness as the chat's own try. An error when
/// it would run on another account than [`next_account`] said a moment ago.
pub(crate) async fn may_start_on(
    deps: &Deps,
    session_id: &str,
    account: Option<&TurnAccount>,
) -> Result<(), HarnessError> {
    let Some(wait) = store::get(deps, session_id).await? else {
        return Ok(());
    };
    match compare(deps, &wait, account).await? {
        TryAccount::Same => Ok(()),
        TryAccount::Gone => Err(HarnessError::Dependency(GONE.into())),
        TryAccount::Another => Err(HarnessError::rejected(
            ACCOUNT_CHANGED,
            "The conversation would go on with another account.",
            json!({ "session_id": session_id }),
        )),
    }
}

/// The same for a turn of iii's own loop, which gets its account at its first
/// step. [`TryAccount::Same`] for every turn that is no try of the chat's own.
pub(crate) async fn try_account(
    deps: &Deps,
    record: &TurnRecord,
) -> Result<TryAccount, HarnessError> {
    if !deps.limit_waits.has(&record.session_id) {
        return Ok(TryAccount::Same);
    }
    let wait = store::get(deps, &record.session_id).await?;
    let own = wait.filter(|wait| wait.shown.trying == Some(Trier::Harness));
    let Some(wait) = own else {
        return Ok(TryAccount::Same);
    };
    let account = record.account.as_ref();
    let checked = compare(deps, &wait, account).await?;
    if checked == TryAccount::Same
        && on_another(&wait, account)
        && let Some(account) = account
    {
        switched_notice(deps, &wait, account, &record.turn_id).await?;
    }
    Ok(checked)
}

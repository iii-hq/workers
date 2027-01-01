//! The account a chat at its usage limit would go on with.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::{AskedBy, Trier, Wait, decide, store};
use crate::accounts::{
    AccountSource, PROVIDER, Resolved, TurnAccount, TurnResolution, resolve_foreign, resolve_turn,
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
    /// None, or its family's own sign-in: whoever holds the accounts is away. Or the one
    /// the rule had moved the chat from.
    Gone,
    /// The person picked another one.
    Another,
}

fn compare(wait: &Wait, account: Option<&TurnAccount>) -> TryAccount {
    let id = account.map(|account| account.id.as_str());
    let from = wait.moved.as_ref().map(|moved| moved.from.as_str());
    if id == wait.picked.as_deref() {
        TryAccount::Same
    } else if account.is_none_or(|account| account.source == AccountSource::Fallback)
        // The rule's switch was undone just now: its next look puts the wait right.
        || (from.is_some() && id == from)
    {
        TryAccount::Gone
    } else if wait.shown.by == AskedBy::Send {
        // The person picked it for what the chat does without them, too.
        TryAccount::Same
    } else {
        TryAccount::Another
    }
}

/// [`compare`], where the rule may have switched since the chat was looked at: then it goes
/// along here. Its new turn already names the new account, so no later look could tell that
/// it came from the old one.
async fn compare_now(
    deps: &Deps,
    wait: &Wait,
    account: Option<&TurnAccount>,
) -> Result<TryAccount, HarnessError> {
    let compared = compare(wait, account);
    if compared == TryAccount::Another
        && wait.shown.reason.is_limit()
        && let Some(account) = account.filter(|account| account.source == AccountSource::Global)
        && switched_by_rule(deps)
            .await
            .iter()
            .any(|family| family == account.family())
    {
        move_to(deps, wait, &account.id).await?;
        return Ok(TryAccount::Same);
    }
    Ok(compared)
}

/// The families whose default account the person's automatic rule switched last, to the one
/// it still is.
async fn switched_by_rule(deps: &Deps) -> Vec<String> {
    use crate::accounts_facade::{ask, owned_families, owner_family, tmux};
    let stands = |default: Option<&str>, last: &Value| {
        last["auto"] == true && default.is_some() && last["to"].as_str() == default
    };
    let of_tmux = async {
        if deps.function_known_absent(tmux::LIST_ID).await {
            return false;
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        match ask(deps, tmux::LIST_ID, json!({}), timeout).await {
            Ok(listed) => stands(listed["global"].as_str(), &listed["last_switch"]),
            Err(error) => {
                tracing::debug!(%error, "could not read the last switch of accounts");
                false
            }
        }
    };
    let mut owned = owned_families(deps).await;
    owned.retain(|family| family != PROVIDER);
    let others = futures_util::future::join_all(owned.iter().map(|family| async move {
        match owner_family(deps, family).await {
            Ok(Some(listed)) => {
                let last = listed.switch.and_then(|switch| switch.last);
                stands(listed.default.as_deref(), &last.unwrap_or_default())
            }
            Ok(None) => false,
            Err(error) => {
                tracing::debug!(%family, %error, "could not read the last switch of accounts");
                false
            }
        }
    }));
    let (of_tmux, others) = tokio::join!(of_tmux, others);
    let others = owned.into_iter().zip(others).filter(|(_, stands)| *stands);
    of_tmux
        .then(|| PROVIDER.to_string())
        .into_iter()
        .chain(others.map(|(family, _)| family))
        .collect()
}

/// The default account the chat's `last` turn ran on: none for a pin.
fn ran_on_default(last: &ChildTurn) -> Option<&TurnAccount> {
    let account = match last {
        ChildTurn::Iii(turn) => turn.account.as_ref(),
        ChildTurn::Foreign(turn) => turn.account.as_ref(),
    };
    account.filter(|account| account.source == AccountSource::Global)
}

/// Whether `next` is another default of the same family than the one `last` ran on.
fn is_new_default(last: &ChildTurn, next: &TurnAccount) -> bool {
    next.source == AccountSource::Global
        && ran_on_default(last)
            .is_some_and(|ran| ran.family() == next.family() && ran.id != next.id)
}

/// Whether the person's automatic rule takes the chat from the account of its `last` turn
/// to `next`, the one of its next turn. Of several switches in a row only the last says
/// whose it was.
pub(super) async fn by_rule(deps: &Deps, last: &ChildTurn, next: &TurnAccount) -> bool {
    is_new_default(last, next)
        && switched_by_rule(deps)
            .await
            .iter()
            .any(|family| family == next.family())
}

/// The account a chat waits with when it is asked to wait now: the one of its next turn. Or
/// that of its last one, when the rule took it on from there: then it goes along at once
/// ([`follow_rule`]), and doesn't wait on the new one for the old one's time.
pub(super) async fn to_wait_with(deps: &Deps, last: &ChildTurn) -> Option<String> {
    let next = next_account(deps, last).await.ok().flatten()?;
    match ran_on_default(last) {
        Some(ran) if by_rule(deps, last, &next).await => Some(ran.id.clone()),
        _ => Some(next.id),
    }
}

/// Take the waiting chats along with the person's automatic rule: one that waits with an
/// account it switched away from goes on with the one its next turn would use now. True
/// while a chat waits that a later switch could move: then the loop looks again in a minute.
/// Not by `tmux::on-changed`: while somebody observes that, tmux reads its accounts every
/// second, for all the hours a chat waits. And no event tells that a parent's next turn runs
/// on the new account, which is when its sub-agent follows. With a client open the events
/// come anyway, and the look is at once.
pub(super) async fn follow_rule(deps: &Deps) -> bool {
    if !deps.limit_waits.any() {
        return false;
    }
    let mut waits = match store::all(deps).await {
        Ok(waits) => waits,
        Err(error) => {
            tracing::warn!(%error, "could not read the chats an account rule may move");
            return true;
        }
    };
    waits.retain(decide::can_move);
    if waits.is_empty() {
        return false;
    }
    let families = switched_by_rule(deps).await;
    if !families.is_empty() {
        for wait in &waits {
            if let Err(error) = go_along(deps, wait, &families).await {
                let session_id = &wait.shown.session_id;
                tracing::warn!(session_id, %error, "could not move a waiting chat to its next account; trying again in a minute");
            }
        }
    }
    true
}

/// A pin, or a sub-agent's parent that has not moved, keeps the chat where it is.
async fn go_along(deps: &Deps, wait: &Wait, families: &[String]) -> Result<(), HarnessError> {
    let session_id = &wait.shown.session_id;
    let last = crate::child_report::read_child(deps, session_id, None).await?;
    let Some(last) = last.filter(|last| {
        ran_on_default(last).is_some_and(|ran| families.iter().any(|of| of == ran.family()))
    }) else {
        return Ok(());
    };
    let next = next_account(deps, &last).await?;
    let Some(next) = next.filter(|next| is_new_default(&last, next)) else {
        return Ok(());
    };
    if wait.picked.as_deref() != Some(next.id.as_str()) {
        move_to(deps, wait, &next.id).await?;
    }
    Ok(())
}

/// The chat goes on with the account `to`, unless a turn or a press came first.
pub(super) async fn move_to(deps: &Deps, wait: &Wait, to: &str) -> Result<(), HarnessError> {
    let now = AgentMessage::now_ms();
    store::update(deps, &wait.shown.session_id, |current| {
        Ok(current.cloned().map(|mut current| {
            if current == *wait {
                decide::move_to(&mut current, to, now);
            }
            current
        }))
    })
    .await?;
    Ok(())
}

/// The chat's own try runs on `account` as the turn `turn_id`: say so once, if the rule
/// brought it there.
pub(crate) async fn tell_moved(
    deps: &Deps,
    session_id: &str,
    account: Option<&TurnAccount>,
    turn_id: &str,
) {
    if !deps.limit_waits.has(session_id) {
        return;
    }
    if let Err(error) = said_moved(deps, session_id, account, turn_id).await {
        tracing::warn!(session_id, %error, "could not note the account a chat carried on with");
    }
}

async fn said_moved(
    deps: &Deps,
    session_id: &str,
    account: Option<&TurnAccount>,
    turn_id: &str,
) -> Result<(), HarnessError> {
    let wait = store::get(deps, session_id).await?;
    let (Some(moved), Some(account)) = (
        wait.filter(|wait| wait.shown.trying == Some(Trier::Harness))
            .and_then(|wait| wait.moved)
            .filter(|moved| !moved.told),
        account.filter(|account| account.source == AccountSource::Global),
    ) else {
        return Ok(());
    };
    let names = account_names(deps, account.family()).await;
    let name = |id: &str| names.get(id).cloned().unwrap_or_else(|| id.to_string());
    let (from, to) = (name(&moved.from), name(&account.id));
    let message = format!("{from} is at its limit. Carried on with {to}.");
    let data = json!({ "reason": "account_switched", "message": message });
    let entry_id = format!("e_{turn_id}_account_switched");
    let origin = json!({ "turn_id": turn_id });
    let session = deps.session().await;
    session
        .append_custom(session_id, "notice", data, &entry_id, Some(&origin))
        .await?;
    store::update(deps, session_id, |wait| {
        Ok(wait.cloned().map(|mut wait| {
            // Kept for a switch that is undone while this try comes to nothing.
            if let Some(moved) = &mut wait.moved {
                moved.told = true;
            }
            wait
        }))
    })
    .await?;
    Ok(())
}

/// The names of the family's accounts by their ids; none where they can't be read.
async fn account_names(deps: &Deps, family: &str) -> HashMap<String, String> {
    use crate::accounts_facade::{ask, owner_family, tmux};
    if family == PROVIDER {
        let timeout = deps.cfg().await.session_timeout_ms;
        let listed = ask(deps, tmux::LIST_ID, json!({}), timeout).await;
        let listed = listed.unwrap_or_default();
        let accounts = listed["accounts"].as_array().cloned().unwrap_or_default();
        let named = accounts.iter().filter_map(|account| {
            let (id, name) = (account["id"].as_str()?, account["name"].as_str()?);
            Some((id.to_string(), name.to_string()))
        });
        return named.filter(|(_, name)| !name.trim().is_empty()).collect();
    }
    let listed = owner_family(deps, family).await.ok().flatten();
    let accounts = listed.map(|listed| listed.accounts).unwrap_or_default();
    let named = accounts
        .into_iter()
        .map(|account| (account.id, account.name));
    named.collect()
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
    match compare_now(deps, &wait, account).await? {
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
    match own {
        Some(wait) => compare_now(deps, &wait, record.account.as_ref()).await,
        None => Ok(TryAccount::Same),
    }
}

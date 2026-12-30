//! The account a chat at its usage limit would go on with.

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

/// A switch of a family's default account by the person's automatic rule that still stands.
struct Switch {
    family: String,
    from: String,
    to: String,
}

impl Switch {
    fn read(family: &str, default: Option<&str>, last: &Value) -> Option<Switch> {
        let (from, to) = (last["from"].as_str()?, last["to"].as_str()?);
        (last["auto"] == true && default == Some(to)).then(|| Switch {
            family: family.into(),
            from: from.into(),
            to: to.into(),
        })
    }
}

/// The switches of all families whose accounts can be read now.
async fn switches(deps: &Deps) -> Vec<Switch> {
    use crate::accounts_facade::{ask, owned_families, owner_family, tmux};
    let mut found = Vec::new();
    if !deps.function_known_absent(tmux::LIST_ID).await {
        let timeout = deps.cfg().await.session_timeout_ms;
        match ask(deps, tmux::LIST_ID, json!({}), timeout).await {
            Ok(listed) => found.extend(Switch::read(
                PROVIDER,
                listed["global"].as_str(),
                &listed["last_switch"],
            )),
            Err(error) => tracing::debug!(%error, "could not read the last switch of accounts"),
        }
    }
    for family in owned_families(deps).await {
        if family == PROVIDER {
            continue;
        }
        match owner_family(deps, &family).await {
            Ok(Some(listed)) => {
                let last = listed.switch.and_then(|switch| switch.last);
                let last = last.unwrap_or_default();
                found.extend(Switch::read(&family, listed.default.as_deref(), &last));
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(%family, %error, "could not read the last switch of accounts");
            }
        }
    }
    found
}

/// Take the waiting chats along with the person's automatic rule: one whose account it
/// switched away from goes on with the account its next turn would use now. True while a
/// chat waits that a later switch could move: without an open client, nobody tells of one.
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
    for switch in switches(deps).await {
        let from = Some(switch.from.as_str());
        for wait in waits.iter().filter(|wait| wait.picked.as_deref() == from) {
            if let Err(error) = go_along(deps, wait, &switch).await {
                let session_id = &wait.shown.session_id;
                tracing::warn!(session_id, %error, "could not move a waiting chat to its next account; trying again in a minute");
            }
        }
    }
    true
}

/// A pin, or a sub-agent's parent that has not moved, keeps the chat where it is.
async fn go_along(deps: &Deps, wait: &Wait, switch: &Switch) -> Result<(), HarnessError> {
    let session_id = &wait.shown.session_id;
    let Some(last) = crate::child_report::read_child(deps, session_id, None).await? else {
        return Ok(());
    };
    let moves = next_account(deps, &last).await?.is_some_and(|next| {
        next.source == AccountSource::Global
            && next.family() == switch.family
            && next.id == switch.to
    });
    if moves {
        let now = AgentMessage::now_ms();
        store::update(deps, session_id, |current| {
            Ok(current.cloned().map(|mut current| {
                // Else a turn or a press came first.
                if current == *wait {
                    decide::move_to(&mut current, &switch.to, now);
                }
                current
            }))
        })
        .await?;
    }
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
            .and_then(|wait| wait.moved),
        account.filter(|account| account.source == AccountSource::Global),
    ) else {
        return Ok(());
    };
    let from = account_name(deps, account.family(), &moved.from).await;
    let to = account_name(deps, account.family(), &account.id).await;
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
            wait.moved = None;
            wait
        }))
    })
    .await?;
    Ok(())
}

/// The name of the family's account `id`, or the id where it can't be read.
async fn account_name(deps: &Deps, family: &str, id: &str) -> String {
    if family == PROVIDER {
        return crate::accounts::account_name(deps, id).await;
    }
    let listed = crate::accounts_facade::owner_family(deps, family).await;
    let accounts = listed.ok().flatten().map(|family| family.accounts);
    let named = accounts.into_iter().flatten().find(|account| account.id == id);
    named.map_or_else(|| id.to_string(), |account| account.name)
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
    match compare(&wait, account) {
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
    Ok(own.map_or(TryAccount::Same, |wait| {
        compare(&wait, record.account.as_ref())
    }))
}

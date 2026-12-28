//! The account a chat at its usage limit would go on with.

use serde_json::json;

use super::{AskedBy, Trier, Wait, store};
use crate::accounts::{
    AccountSource, Resolved, TurnAccount, TurnResolution, resolve_foreign, resolve_turn,
};
use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::family_of;
use crate::types::turn::TurnRecord;

pub(crate) const ACCOUNT_CHANGED: &str = "account_changed";
pub(crate) const GONE: &str = "the account of the conversation is not there";

/// The account a turn after `last` would run on if it started now, decided as
/// that turn decides it: the conversation's own, its project's, the default.
/// `None` for none, an error when nobody can say.
pub(super) async fn next_account(
    deps: &Deps,
    last: &ChildTurn,
) -> Result<Option<String>, HarnessError> {
    match last {
        ChildTurn::Iii(record) => {
            let mut next = record.clone();
            next.account = None;
            let session = deps.session().await;
            match resolve_turn(deps, &session, &mut next).await? {
                TurnResolution::Unavailable(detail) => Err(HarnessError::Dependency(detail)),
                _ => Ok(next.account.map(|account| account.id)),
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
                Resolved::Account(account) | Resolved::Unknown(account) => Ok(Some(account.id)),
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

fn compare(wait: &Wait, account: Option<&TurnAccount>) -> TryAccount {
    let id = account.map(|account| account.id.as_str());
    if id == wait.picked.as_deref() {
        TryAccount::Same
    } else if account.is_none_or(|account| account.source == AccountSource::Fallback) {
        TryAccount::Gone
    } else if wait.shown.by == AskedBy::Send {
        // The person picked it for what the chat does without them, too.
        TryAccount::Same
    } else {
        TryAccount::Another
    }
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

//! The account a chat at its usage limit would go on with.

use crate::accounts::{AccountSource, Resolved, TurnResolution, resolve_foreign, resolve_turn};
use crate::child_report::ChildTurn;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::family_of;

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

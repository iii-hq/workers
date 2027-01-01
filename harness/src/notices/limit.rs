//! The one place that knows a usage limit. A conversation that stands at one
//! and carries on by itself needs nobody; one that doesn't is a notice.

use crate::types::turn::TurnFailure;

/// Whether a failed turn stands at its provider's usage limit.
pub(super) fn stands_at_one(failure: Option<&TurnFailure>) -> bool {
    failure.is_some_and(|failure| failure.code == crate::accounts::USAGE_LIMIT_CODE)
}

/// Whether the conversation waits for its limit and carries on by itself after
/// the failed turn `turn_id`.
///
/// This harness has no such wait yet. The one that gets it (`limit_wait`) reads
/// it here: `limit_wait::waiting(deps, session_id, turn_id)` is `Some` while
/// the conversation will start by itself. When it gives that up later, that is
/// an [`super::decide::Event::Ended`] of [`super::Kind::Limit`] to be told.
pub(super) async fn carries_on(
    _deps: &crate::deps::Deps,
    _session_id: &str,
    _turn_id: &str,
) -> bool {
    false
}

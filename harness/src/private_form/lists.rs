//! Lists of guesses. An agent that has a worker repeat a list reads from what
//! is cut out of it which guess was right, so a list with a value in it is held
//! back whole. That is an answer too, while the same list without the value
//! goes through: half by half, fourteen lists say a number of four digits. So
//! the first list that is held back closes a conversation to all of them, with
//! a value or without. Before it they go through as ever: a table of prices is
//! no list of guesses because somebody has a number for a password.
//!
//! What a conversation learned it knows for good, so it stays closed: over a
//! restart of this worker, and when the person fills another form. A
//! conversation counts with its sub-agents, as one.

use serde_json::json;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// State: the conversations that are closed to lists, by the id of the one a
/// person is in.
pub const SCOPE: &str = "harness_private_lists";

/// Whether lists are held back in this conversation. When that cannot be
/// read, yes.
pub(super) async fn closed(deps: &Deps, root: &str) -> bool {
    if let Some(closed) = deps
        .private_forms
        .with(|inner| inner.lists.get(root).copied())
    {
        return closed;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    match crate::state::state_get(&deps.iii, SCOPE, root, timeout).await {
        Ok(kept) => deps.private_forms.with(|inner| {
            // One that was closed meanwhile stays so.
            *inner
                .lists
                .entry(root.to_owned())
                .or_insert(!kept.is_null())
        }),
        Err(error) => {
            tracing::warn!(session_id = root, %error, "whether lists are held back in this conversation cannot be read, so they are");
            true
        }
    }
}

/// Hold back every list in this conversation from now on. `true` the first
/// time.
pub(super) async fn close(deps: &Deps, root: &str) -> bool {
    let known = deps
        .private_forms
        .with(|inner| inner.lists.insert(root.to_owned(), true));
    if known == Some(true) {
        return false;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let since = json!({ "since": AgentMessage::now_ms() });
    for _ in 0..2 {
        match crate::state::state_set(&deps.iii, SCOPE, root, since.clone(), timeout).await {
            Ok(()) => break,
            Err(error) => {
                tracing::warn!(session_id = root, %error, "that lists are held back in this conversation is not kept over a restart");
            }
        }
    }
    true
}

pub(super) async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    deps.private_forms
        .with(|inner| inner.lists.remove(session_id));
    let timeout = deps.cfg().await.session_timeout_ms;
    let kept = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    if kept.is_null() {
        return Ok(());
    }
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await
}

//! The records in iii state, one per chat, keyed by its session id. Every
//! write is a compare-and-set, tells the clients and wakes the loop.

use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{LimitsChangedEvent, ON_CHANGED_FN, Wait};
use crate::deps::Deps;
use crate::error::HarnessError;

pub const SCOPE: &str = "harness_limit_wait";

/// Writers of one record are few: a turn's end, a press or two.
const ATTEMPTS: usize = 8;

/// `None` for no record, and for one a later harness wrote that does not
/// parse here: nothing starts by it.
fn parse(raw: &Value) -> Option<Wait> {
    if raw.is_null() {
        return None;
    }
    match Wait::deserialize(raw) {
        Ok(wait) => Some(wait),
        Err(error) => {
            tracing::warn!(%error, "skipping an unparseable {SCOPE} row");
            None
        }
    }
}

async fn read(deps: &Deps, session_id: &str) -> Result<Value, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await
}

pub(super) async fn get(deps: &Deps, session_id: &str) -> Result<Option<Wait>, HarnessError> {
    Ok(parse(&read(deps, session_id).await?))
}

/// Every record, the chat that hit its limit first coming first.
pub(super) async fn all(deps: &Deps) -> Result<Vec<Wait>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    let mut waits: Vec<Wait> = rows.iter().filter_map(parse).collect();
    waits.sort_by(|a, b| {
        let (a, b) = (&a.shown, &b.shown);
        (a.since_ms, &a.session_id).cmp(&(b.since_ms, &b.session_id))
    });
    for wait in &waits {
        deps.limit_waits.note(&wait.shown.session_id, true);
    }
    deps.limit_waits.unread.store(false, Ordering::SeqCst);
    Ok(waits)
}

/// Make the chat's record what `next` says of the current one (`None`: no
/// record), and answer it. `next` runs again when someone else wrote first;
/// its error leaves the record as it is.
pub(super) async fn update(
    deps: &Deps,
    session_id: &str,
    mut next: impl FnMut(Option<&Wait>) -> Result<Option<Wait>, HarnessError>,
) -> Result<Option<Wait>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut raw = read(deps, session_id).await?;
    for _ in 0..ATTEMPTS {
        let before = parse(&raw);
        let after = next(before.as_ref())?;
        if after == before {
            return Ok(after);
        }
        let value = match &after {
            Some(wait) => serde_json::to_value(wait)
                .map_err(|e| HarnessError::State(format!("{SCOPE} serialize: {e}")))?,
            None => Value::Null,
        };
        // As stored, not as parsed: a later harness's extra keys must not
        // make every swap fail.
        let expected = (!raw.is_null()).then_some(raw);
        let swapped =
            crate::state::cas_value(&deps.iii, SCOPE, session_id, expected, value, timeout).await;
        if swapped.is_err() {
            // It may be written all the same: the loop reads what is there.
            deps.limit_waits.note(session_id, true);
            deps.limit_waits.changed.notify_one();
        }
        match swapped? {
            None => {
                written(deps, session_id, after.as_ref()).await;
                return Ok(after);
            }
            Some(current) => raw = current,
        }
    }
    Err(HarnessError::State(format!(
        "concurrent writes of {SCOPE}/{session_id}"
    )))
}

/// How long to wait before each new try of what a turn's end needs from the store.
const AGAIN_AFTER_MS: [u64; 2] = [100, 1_000];

/// `what`, tried again when the store is away for a moment: a turn's end comes once.
pub(super) async fn persistently<T, F>(mut what: impl FnMut() -> F) -> Result<T, HarnessError>
where
    F: Future<Output = Result<T, HarnessError>>,
{
    for pause in AGAIN_AFTER_MS {
        match what().await {
            Ok(done) => return Ok(done),
            Err(error) => {
                tracing::warn!(%error, "a chat's wait for its usage limit; trying again");
                tokio::time::sleep(Duration::from_millis(pause)).await;
            }
        }
    }
    what().await
}

async fn written(deps: &Deps, session_id: &str, wait: Option<&Wait>) {
    deps.limit_waits.note(session_id, wait.is_some());
    deps.limit_waits.changed.notify_one();
    let shown = wait.map(|wait| wait.shown.clone());
    let (wait, provider_wait) = match shown {
        Some(shown) if !shown.reason.is_limit() => (None, Some(shown)),
        shown => (shown, None),
    };
    let event = LimitsChangedEvent {
        session_id: session_id.to_string(),
        wait,
        provider_wait,
    };
    crate::events::emit_void(&deps.iii, ON_CHANGED_FN, json!(event)).await;
}

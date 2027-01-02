//! The records in iii state, one per chat, keyed by its session id. Every
//! write is a compare-and-set, tells the clients and wakes the loop.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{LimitsChangedEvent, ON_CHANGED_FN, Wait};
use crate::deps::Deps;
use crate::error::HarnessError;

pub const SCOPE: &str = "harness_limit_wait";

/// Writers of one record are few: a turn's end, a press or two.
const ATTEMPTS: usize = 8;

/// How long the loop rests after a write that failed.
const FAILED_REST: Duration = Duration::from_secs(1);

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
    let writes = deps.limit_waits.writes();
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    let mut waits: Vec<Wait> = rows.iter().filter_map(parse).collect();
    waits.sort_by(|a, b| {
        let (a, b) = (&a.shown, &b.shown);
        (a.since_ms, &a.session_id).cmp(&(b.since_ms, &b.session_id))
    });
    deps.limit_waits.note_read(&waits, writes);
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
    write(deps, session_id, &mut None, &mut next).await
}

/// One try of [`update`]. `unanswered`: what a write should have made whose answer
/// never came.
async fn write(
    deps: &Deps,
    session_id: &str,
    unanswered: &mut Option<Option<Wait>>,
    next: &mut impl FnMut(Option<&Wait>) -> Result<Option<Wait>, HarnessError>,
) -> Result<Option<Wait>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut raw = read(deps, session_id).await?;
    for _ in 0..ATTEMPTS {
        let before = parse(&raw);
        if unanswered.as_ref() == Some(&before) {
            written(deps, session_id, before.as_ref()).await;
            return Ok(before);
        }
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
            deps.limit_waits.note_unsure(session_id);
            look_in_a_moment(deps);
            *unanswered = Some(after.clone());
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

/// Wake the loop, but not at once: the write that failed may be its own, and it would go
/// round without a rest for as long as the store is away.
fn look_in_a_moment(deps: &Deps) {
    let changed = deps.limit_waits.changed.clone();
    tokio::spawn(async move {
        tokio::time::sleep(FAILED_REST).await;
        changed.notify_one();
    });
}

/// The new tries of what a turn's end, or a Stop, needs from the store: they come once.
/// The chat's lock is held meanwhile, so not for long.
pub(super) struct Tries {
    began: Instant,
    pauses: std::slice::Iter<'static, u64>,
}

impl Tries {
    pub(super) fn new() -> Self {
        Self {
            began: Instant::now(),
            pauses: [100, 1_000].iter(),
        }
    }

    /// After a pause, whether to try again what failed with `error`.
    pub(super) async fn again(&mut self, error: &HarnessError) -> bool {
        // One call that got no answer in time takes long by itself: once more all the same.
        let first = self.pauses.len() == 2;
        let Some(pause) = self.pauses.next() else {
            return false;
        };
        if !first && self.began.elapsed() > Duration::from_secs(10) {
            return false;
        }
        tracing::warn!(%error, "a chat's wait for its usage limit; trying again");
        tokio::time::sleep(Duration::from_millis(*pause)).await;
        true
    }
}

/// [`update`], tried again when the store is away for a moment. A write whose answer
/// got lost counts as written: `next` doesn't run on what it made itself.
pub(super) async fn update_for_sure(
    deps: &Deps,
    session_id: &str,
    mut next: impl FnMut(Option<&Wait>) -> Result<Option<Wait>, HarnessError>,
) -> Result<Option<Wait>, HarnessError> {
    let mut tries = Tries::new();
    let mut unanswered = None;
    loop {
        match write(deps, session_id, &mut unanswered, &mut next).await {
            Err(error) if tries.again(&error).await => {}
            done => return done,
        }
    }
}

async fn written(deps: &Deps, session_id: &str, wait: Option<&Wait>) {
    deps.limit_waits.note(session_id, wait);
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
    // A wait that is over without a turn is the chat's end.
    crate::finished::look(deps, session_id);
}

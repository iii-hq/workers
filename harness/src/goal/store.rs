//! The record in the harness's private state, and its copy for clients.

use serde_json::{Value, json};

use super::record::Goal;
use super::{METADATA_KEY, SCOPE};
use crate::clients::session::MetaPatch;
use crate::deps::Deps;
use crate::error::HarnessError;

/// Writers of one goal at the same time: more than ever meet.
const SWAP_ATTEMPTS: u32 = 8;

/// What a change makes of the record it is shown.
pub(super) enum Step {
    Keep,
    Put(Box<Goal>),
    Remove,
}

impl Step {
    pub fn put(goal: Goal) -> Self {
        Self::Put(Box::new(goal))
    }
}

/// The record before a change, and after it.
pub(super) struct Done {
    pub before: Option<Goal>,
    /// As before when nothing changed.
    pub after: Option<Goal>,
    pub changed: bool,
}

impl Done {
    /// The goal as this change wrote it, `None` when it wrote none.
    pub fn written(self) -> Option<Goal> {
        self.after.filter(|_| self.changed)
    }
}

fn parse(stored: &Value) -> Result<Option<Goal>, HarnessError> {
    if stored.is_null() {
        return Ok(None);
    }
    serde_json::from_value(stored.clone())
        .map(Some)
        .map_err(|error| HarnessError::State(format!("unreadable goal: {error}")))
}

pub(super) async fn read(deps: &Deps, session_id: &str) -> Result<Option<Goal>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    parse(&crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?)
}

/// Every goal there is. One that can't be read is left out: it doesn't run.
pub(super) async fn all(deps: &Deps) -> Result<Vec<Goal>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let listed = crate::state::state_list(&deps.iii, SCOPE, timeout).await?;
    Ok(crate::state::parse_list(&listed))
}

/// Change the chat's goal in one step: `change` sees what is stored, and its
/// answer is written only while that is still so. When somebody else was
/// first, it is asked again with what they wrote.
pub(super) async fn update(
    deps: &Deps,
    session_id: &str,
    change: impl Fn(Option<&Goal>) -> Step + Send,
) -> Result<Done, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut stored = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    for _ in 0..SWAP_ATTEMPTS {
        let before = parse(&stored)?;
        let after = match change(before.as_ref()) {
            Step::Keep => {
                return Ok(Done {
                    after: before.clone(),
                    before,
                    changed: false,
                });
            }
            Step::Remove => None,
            Step::Put(goal) => {
                let revision = before.as_ref().map_or(0, |goal| goal.revision) + 1;
                Some(Goal { revision, ..*goal })
            }
        };
        let value = serde_json::to_value(&after)
            .map_err(|error| HarnessError::State(format!("goal serialize: {error}")))?;
        // A key nobody wrote yet is absent, not null.
        let expected = (!stored.is_null()).then(|| stored.clone());
        let swapped =
            crate::state::cas_value(&deps.iii, SCOPE, session_id, expected, value, timeout).await?;
        match swapped {
            None => {
                return Ok(Done {
                    before,
                    after,
                    changed: true,
                });
            }
            Some(current) => stored = current,
        }
    }
    Err(HarnessError::State(format!(
        "the goal of session {session_id} kept changing"
    )))
}

/// Bring the chat's metadata in line with its goal. Read again after each
/// write: whoever writes last has seen the last change, so two at the same
/// time never leave an old copy. Best effort: the next change repairs it.
pub(super) async fn mirror(deps: &Deps, session_id: &str) {
    let _one_at_a_time = deps.locks.guard(&format!("goal:{session_id}")).await;
    let mut shown: Option<Option<(String, u64)>> = None;
    for _ in 0..SWAP_ATTEMPTS {
        let goal = match read(deps, session_id).await {
            Ok(goal) => goal,
            Err(error) => {
                tracing::warn!(session_id, %error, "could not read a goal to show it");
                return;
            }
        };
        let version = goal.as_ref().map(|goal| (goal.id.clone(), goal.revision));
        if shown.as_ref() == Some(&version) {
            return;
        }
        let patch = match &goal {
            Some(goal) => MetaPatch::set(METADATA_KEY, json!(goal.view())),
            None => MetaPatch::unset(METADATA_KEY),
        };
        let session = deps.session().await;
        if let Err(error) = session.patch_meta(session_id, &patch.quiet()).await {
            tracing::warn!(session_id, %error, "clients still see an old state of a goal");
            return;
        }
        shown = Some(version);
    }
}

/// Forget a deleted chat's goal, also one this version can't read. Nothing is
/// written when it has none.
pub(crate) async fn purge(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let stored = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    if stored.is_null() {
        return Ok(());
    }
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await
}

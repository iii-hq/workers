//! Lists of guesses. An agent that has a worker repeat a list reads from what
//! is cut out of it which guess was right, so a list with a value in it is held
//! back whole. That is an answer too, while the same list without the value
//! goes through: half by half, a few lists say the number. So the first list
//! that is held back closes a conversation to all of them, with a value or
//! without. Before it they go through as ever: a table of prices is no list of
//! guesses because somebody has a number for a password.
//!
//! This is for an agent that comes upon a list. One that sets out to find a
//! short number has other ways, and nothing here promises that it does not.
//!
//! What a conversation learned it knows for good, so it stays closed: over a
//! restart of this worker, and when the person fills another form. A
//! conversation counts with its sub-agents, and with those that its agent
//! opens ([`opened`]), as one ([`place`]). So do all that a schedule or a script
//! sends or opens, where nobody can say for which conversation: any of them can
//! be the same agent's ([`NOBODY`]). One that the person opens counts for itself.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

/// State: what is known of a conversation a person can be in, by its id.
pub const SCOPE: &str = "harness_private_lists";

/// Where everything counts that no known conversation sends or opens. Not the
/// id of a conversation: there is nobody in it to tell.
pub(crate) const NOBODY: &str = "harness::nobody";

/// Conversations that open one another. The first of them are kept with each,
/// so that more in a row are records that cannot be right.
const IN_A_ROW: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Known {
    /// Whose this is: the state lists values without their keys.
    #[serde(default)]
    session_id: String,
    /// Since when lists are held back here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<i64>,
    /// The conversation whose agent opened this one, or the first of them, and
    /// [`NOBODY`] where a schedule or a script did.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    opened_by: BTreeSet<String>,
    /// It was deleted, and this stays for those that count in it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    gone: bool,
}

/// Where a conversation counts.
#[derive(Default)]
pub(super) struct Place {
    /// The one a person is in, and those whose agents opened it: never empty.
    pub path: Vec<String>,
    /// Those of them that no other conversation opened: where all count.
    pub firsts: Vec<String>,
    /// Not everything of it could be read.
    pub failed: bool,
}

impl Known {
    pub fn opened_by(&self) -> &BTreeSet<String> {
        &self.opened_by
    }

    fn says_nothing(&self) -> bool {
        *self
            == Self {
                session_id: self.session_id.clone(),
                ..Self::default()
            }
    }
}

impl Place {
    fn add(&mut self, id: String, first: bool) {
        if self.path.contains(&id) {
            return;
        }
        if first {
            self.firsts.push(id.clone());
        }
        self.path.push(id);
    }

    /// Both of them: what is learned here is learned in either.
    pub fn and(mut self, other: Self) -> Self {
        for id in other.path {
            let first = other.firsts.contains(&id);
            self.add(id, first);
        }
        self.failed |= other.failed;
        self
    }
}

async fn known(deps: &Deps, session_id: &str) -> Result<Known, HarnessError> {
    if let Some(known) = deps
        .private_forms
        .with(|inner| inner.lists.get(session_id).cloned())
    {
        return Ok(known);
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let kept = crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await?;
    let kept = serde_json::from_value::<Option<Known>>(kept)
        .map_err(|error| HarnessError::State(format!("{SCOPE}/{session_id}: {error}")))?
        .unwrap_or_default();
    Ok(deps.private_forms.with(|inner| {
        // What was learned meanwhile stays.
        inner
            .lists
            .entry(session_id.to_owned())
            .or_insert(kept)
            .clone()
    }))
}

/// Change what is known of a conversation, here and in the state.
async fn learn(
    deps: &Deps,
    session_id: &str,
    change: impl Fn(&mut Known),
) -> Result<(), HarnessError> {
    // What was there stays: a record that cannot be read is not written over.
    let read = known(deps, session_id).await;
    let now = deps.private_forms.with(|inner| {
        let known = inner.lists.entry(session_id.to_owned()).or_default();
        known.session_id = session_id.to_owned();
        change(known);
        known.clone()
    });
    read?;
    let timeout = deps.cfg().await.session_timeout_ms;
    let now = serde_json::to_value(now).map_err(|e| HarnessError::State(e.to_string()))?;
    crate::state::state_set(&deps.iii, SCOPE, session_id, now, timeout).await
}

pub(super) async fn place(deps: &Deps, session_id: &str) -> Place {
    let mut place = Place::default();
    let mut seen = BTreeSet::new();
    let mut next = vec![session_id.to_owned()];
    while let Some(id) = next.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        if id == NOBODY {
            place.add(id, true);
            continue;
        }
        if seen.len() > IN_A_ROW {
            place.failed = true;
            break;
        }
        let tree = crate::needs_you::tree(deps, &id).await;
        place.failed |= tree.failed;
        let root = tree.root_session_id;
        let by = opened_by(deps, &root, &mut place).await;
        if id != root {
            // A script starts one under a conversation that it names.
            next.extend(opened_by(deps, &id, &mut place).await);
        }
        place.add(root, by.iter().all(|by| by == NOBODY));
        next.extend(by);
    }
    // Records that cannot be right again: each was opened by another.
    place.failed |= place.firsts.is_empty();
    place
}

async fn opened_by(deps: &Deps, session_id: &str, place: &mut Place) -> BTreeSet<String> {
    match known(deps, session_id).await {
        Ok(known) => known.opened_by,
        Err(error) => {
            tracing::warn!(%session_id, %error, "which conversation opened this one cannot be read");
            place.failed = true;
            BTreeSet::new()
        }
    }
}

/// The agent of `by` opened this conversation, or nobody knows who did
/// ([`NOBODY`]). It counts there from now on: what one of them learned the other
/// can tell it.
pub(super) async fn opened(deps: &Deps, session_id: &str, by: &str) -> Result<(), HarnessError> {
    let by = place(deps, by).await;
    if by.path.iter().any(|id| id == session_id) {
        return Ok(());
    }
    learn(deps, session_id, |known| {
        if known.opened_by.is_empty() {
            known.opened_by.extend(by.firsts.iter().cloned());
        }
    })
    .await
}

/// Whether lists are held back in this conversation. When that cannot be
/// read, yes.
pub(super) async fn closed(deps: &Deps, place: &Place) -> bool {
    if place.failed {
        return true;
    }
    for id in &place.path {
        match known(deps, id).await {
            Ok(known) if known.since.is_none() => {}
            Ok(_) => return true,
            Err(error) => {
                tracing::warn!(session_id = %id, %error, "whether lists are held back in this conversation cannot be read, so they are");
                return true;
            }
        }
    }
    false
}

/// Hold back every list in this conversation from now on, and in the one
/// whose agent opened it. Those where that is new.
pub(super) async fn close(deps: &Deps, place: &Place) -> Vec<String> {
    let mut new = Vec::new();
    for id in &place.path {
        let was = deps.private_forms.with(|inner| {
            inner
                .lists
                .get(id)
                .is_some_and(|known| known.since.is_some())
        });
        if was {
            continue;
        }
        let since = AgentMessage::now_ms();
        for _ in 0..2 {
            let kept = learn(deps, id, |known| {
                known.since.get_or_insert(since);
            });
            match kept.await {
                Ok(()) => break,
                Err(error) => {
                    tracing::warn!(session_id = %id, %error, "that lists are held back in this conversation is not kept over a restart");
                }
            }
        }
        new.push(id.clone());
    }
    new
}

/// A conversation was deleted. Those that its agent opened go on counting in
/// it, or the agent would start from nothing by deleting the first, so what is
/// known of it goes with the last of them. Where nothing counts any more.
pub(super) async fn forget(deps: &Deps, session_id: &str) -> Result<Vec<String>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let mut over = Vec::new();
    let mut next = vec![session_id.to_owned()];
    while let Some(id) = next.pop() {
        if id == NOBODY {
            continue;
        }
        let known_here = known(deps, &id).await?;
        let all = crate::state::state_list(&deps.iii, SCOPE, timeout).await?;
        let mut all = crate::state::parse_list::<Known>(&all).into_iter();
        if all.any(|one| one.opened_by.contains(&id)) {
            if !known_here.gone && id == session_id {
                learn(deps, &id, |known| known.gone = true).await?;
            }
            continue;
        }
        if !known_here.says_nothing() {
            crate::state::state_delete(&deps.iii, SCOPE, &id, timeout).await?;
        }
        deps.private_forms.with(|inner| inner.lists.remove(&id));
        over.push(id);
        // The one it counted in may have waited for it.
        for by in known_here.opened_by {
            if known(deps, &by).await?.gone {
                next.push(by);
            }
        }
    }
    Ok(over)
}

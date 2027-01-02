//! Giving back what nobody wants any more: a source that can't take it now is
//! asked again until it did, or its lease must have run out.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::future::join_all;

use super::restart::source_in;
use super::{Leases, Stage};
use crate::source::{Failure, Source};

/// For so long the source is asked to take something back. By then its lease has
/// run out anyway.
pub(super) const OWED_FOR: Duration = Duration::from_secs(60 * 60);
/// Where it costs money that nobody uses, for a day. The source itself says
/// sooner when there is nothing left to look for.
const COSTLY_OWED_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// A source that says for so long that it knows no such lease is believed. A
/// gateway hears of its computers' leases within a minute after it started.
pub(super) const UNKNOWN_FOR: Duration = Duration::from_secs(2 * 60);
/// A wish the source lost sight of can still become a lease in this time.
pub(super) const MAY_COME_FOR: Duration = Duration::from_secs(15 * 60);

/// How long this source is asked to take something back.
pub(super) fn owed_for(source: &Source) -> Duration {
    if source.costs() {
        COSTLY_OWED_FOR
    } else {
        OWED_FOR
    }
}

/// A lease to give back that the source didn't take yet.
#[derive(Clone)]
pub(super) struct Owed {
    /// The source's id in the settings.
    pub(super) source: String,
    client: Arc<Source>,
    pub(super) lease: String,
    since: Instant,
    /// How long "no such lease" isn't believed.
    unknown_for: Duration,
}

impl Owed {
    pub(super) fn new(
        source: &str,
        client: &Arc<Source>,
        lease: &str,
        unknown_for: Duration,
    ) -> Self {
        Self {
            source: source.to_string(),
            client: client.clone(),
            lease: lease.to_string(),
            since: Instant::now(),
            unknown_for: if client.costs() {
                COSTLY_OWED_FOR
            } else {
                unknown_for
            },
        }
    }
}

impl Leases {
    pub(super) fn owe(&self, id: &str, lease: &str, client: &Arc<Source>, unknown_for: Duration) {
        let mut state = self.state();
        if state.owed.iter().any(|o| o.lease == lease) {
            return;
        }
        let owed = Owed::new(source_in(id), client, lease, unknown_for);
        state.owed.push(owed);
        self.write_down(&state);
    }

    /// Give back what is owed. What the source doesn't take now, it is asked to
    /// take at the next look.
    pub(super) async fn settle(&self) {
        let mut by_source: HashMap<String, Vec<Owed>> = HashMap::new();
        for one in self.state().owed.clone() {
            by_source.entry(one.source.clone()).or_default().push(one);
        }
        // One that doesn't answer keeps nobody else waiting.
        join_all(
            by_source
                .into_values()
                .map(|owed| self.settle_with_one(owed)),
        )
        .await;
    }

    async fn settle_with_one(&self, owed: Vec<Owed>) {
        for one in owed {
            let back = one.client.release(&one.lease).await;
            let away = matches!(back, Err(Failure::Unreachable(_)));
            let done = match back {
                Ok(()) | Err(Failure::LeaseEnded | Failure::NoToken(_)) => true,
                Err(Failure::Unknown) => one.since.elapsed() >= one.unknown_for,
                Err(error) => {
                    tracing::warn!(%error, "a device nobody wants was not given back yet");
                    one.since.elapsed() >= owed_for(&one.client)
                }
            };
            if done {
                let mut state = self.state();
                state.owed.retain(|o| o.lease != one.lease);
                self.write_down(&state);
            } else if away {
                // The others would wait as long for nothing. Next time they come
                // before this one.
                let mut state = self.state();
                if let Some(at) = state.owed.iter().position(|o| o.lease == one.lease) {
                    let last = state.owed.remove(at);
                    state.owed.push(last);
                }
                return;
            }
        }
    }

    /// What runs at a source by its own notes, and nobody here knows of any
    /// more, goes back: a start that failed on the way, or one whose note was
    /// lost.
    pub fn give_back_strays(&self, source_id: &str, client: &Arc<Source>, noted: Vec<String>) {
        // Puts away what failed long enough ago.
        self.coming();
        for lease in noted {
            let id = format!("{source_id}/{lease}");
            let wanted = {
                let state = self.state();
                let comes = state.coming.get(&id);
                state.held.contains_key(&id)
                    || state.before.contains_key(&id)
                    || comes.is_some_and(|c| c.unwanted || !matches!(c.stage, Stage::Failed(_)))
            };
            if !wanted {
                self.owe(&id, &lease, client, UNKNOWN_FOR);
            }
        }
    }

    /// Every device of the sources `gone` names goes back, and nobody waits for
    /// one of theirs any more.
    pub(super) fn leave(&self, gone: impl Fn(&str) -> bool) {
        let mut state = self.state();
        let mut changed = Vec::new();
        for (id, coming) in &mut state.coming {
            let waits = !coming.unwanted && !matches!(coming.stage, Stage::Failed(_));
            if waits && gone(&coming.source) {
                coming.unwanted = true;
                changed.push(id.clone());
            }
        }
        let before = state.before.len();
        state.before.retain(|_, note| !gone(&note.source));
        let forgotten = before != state.before.len();
        let left: Vec<String> = state
            .held
            .iter()
            .filter(|(_, h)| gone(&h.source))
            .map(|(id, _)| id.clone())
            .collect();
        for id in &left {
            if let Some(held) = state.held.remove(id) {
                let owed = Owed::new(&held.source, &held.client, &held.lease.id, UNKNOWN_FOR);
                state.owed.push(owed);
            }
            let why = "its source or that source's token was taken out of the settings";
            state
                .gone
                .insert(id.clone(), (why.to_string(), Instant::now()));
        }
        changed.extend(left);
        if changed.is_empty() && !forgotten {
            return;
        }
        self.write_down(&state);
        drop(state);
        for id in changed {
            (self.tell)(&id);
        }
    }
}
